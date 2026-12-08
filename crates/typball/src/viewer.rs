//! プレビュー専用ウィンドウ (`Typball.exe --view ファイル`、ファイル → プレビューウィンドウで開く)
//!
//! ```text
//! frame (Frame)
//! ├ bar (Panel): ファイル名 ............ [編集]
//! ├ body: Typst はページ画像 (preview.rs) / Markdown は WebView (webpreview.rs) / テキストは読み取り専用
//! └ ステータスバー (Typst の診断)
//! ```
//!
//! エディタを持たないので、ファイルは読むだけ。2 秒ごとに更新時刻を見て、外部で書き換わったら
//! 読み直して描き直す (別のエディタで編集しながら眺める使い方)。「編集」を押すと同じプロセスの
//! エディタウィンドウでそのファイルを開き (無ければ作り)、このウィンドウは閉じる。
//! Windows の関連付けでは `installer/typball.iss` が「Typball でプレビュー」の動詞 (`--view`) を登録する。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use wxdragon::id::{ID_ABOUT, ID_EXIT, ID_HIGHEST};
use wxdragon::prelude::*;

use crate::document::Document;
use crate::filetype::FileType;
use crate::i18n::{tr, tr_args};
use crate::preview::TypstView;
use crate::settings;
use crate::webpreview::{self, WebPreview};
use crate::window;

/// メニュー (macOS): エディタで開く / ウィンドウを閉じる
const ID_MENU_EDIT: i32 = ID_HIGHEST + 1;
const ID_MENU_CLOSE: i32 = ID_HIGHEST + 2;

/// 外部変更を確認する間隔 (ms)
const EXTERNAL_CHECK_MS: i32 = 2000;
/// wxSTB_SIZEGRIP | wxSTB_SHOW_TIPS | wxSTB_ELLIPSIZE_END | wxFULL_REPAINT_ON_RESIZE
const STATUS_BAR_STYLE: i64 = 0x0010 | 0x0020 | 0x0100 | 0x0001_0000;

enum Content {
    Typst(Rc<TypstView>),
    Web(Rc<WebPreview>),
    Text(TextCtrl),
}

pub struct Viewer {
    pub frame: Frame,
    doc: RefCell<Document>,
    text: RefCell<String>,
    content: Content,
    /// 中身の置き場 (Mermaid を描く見えない WebView もここに置く)
    body: Panel,
    /// 外部変更の監視
    _watch: Timer<Frame>,
}

thread_local! {
    static VIEWERS: RefCell<Vec<Rc<Viewer>>> = const { RefCell::new(Vec::new()) };
}

/// 各ファイルをプレビューウィンドウで開く。開けた数を返す (読めなかったファイルはダイアログで知らせる)
pub fn open(paths: &[PathBuf]) -> usize {
    paths.iter().filter(|p| open_one(p).is_some()).count()
}

/// 1 つのファイルをプレビューウィンドウで開く。すでに開いていればそのウィンドウを前に出す
pub fn open_one(path: &Path) -> Option<Rc<Viewer>> {
    let existing = VIEWERS.with(|v| {
        v.borrow()
            .iter()
            .find(|viewer| viewer.doc.borrow().path.as_deref() == Some(path))
            .cloned()
    });
    if let Some(viewer) = existing {
        viewer.frame.raise();
        return Some(viewer);
    }
    // プレビューだけなので読み込みは同期。大きすぎるファイルだけ断る (Document::open が確かめる)
    match Document::open(path, &settings::get()) {
        Ok((doc, text)) => Some(Viewer::new(doc, text)),
        Err(e) => {
            // エラーの親にするだけの見えないフレーム。出し終えたら必ず壊す: 残すと、ほかのウィンドウを
            // 全部閉じても wx が「まだウィンドウがある」と見て、プロセスが終わらない
            let parent = Frame::builder().build();
            crate::dialogs::error(
                &parent,
                &tr_args(
                    "dialog.open_error",
                    &[
                        ("path", &path.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                ),
            );
            parent.destroy();
            None
        }
    }
}

impl Viewer {
    fn new(doc: Document, text: String) -> Rc<Viewer> {
        // テキストの表示は同梱フォントを名前で使う (Windows は別スレッドの登録が終わるのをここで待つ)
        crate::fonts::ensure_registered();
        let settings = settings::get();
        let frame = Frame::builder().with_title(&window_title(&doc)).build();
        // メインウィンドウと同じ大きさ (DIP) で、画面の中央に出す
        crate::winplace::restore(&frame, &settings.window, None);
        crate::appicon::apply(&frame);
        crate::window::watch_system_theme(&frame);
        frame.create_status_bar(1, STATUS_BAR_STYLE, -1, "status");
        build_menu_bar(&frame);

        // 上のバー: ファイル名と「編集」
        let bar = Panel::builder(&frame).build();
        let name = StaticText::builder(&bar)
            .with_label(
                &doc.path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            )
            .build();
        let edit = Button::builder(&bar).with_label(&tr("viewer.edit")).build();
        edit.set_tooltip(&tr("viewer.edit_tip"));
        let hbox = BoxSizer::builder(Orientation::Horizontal).build();
        let center_all = SizerFlag::AlignCenterVertical | SizerFlag::All;
        hbox.add(&name, 1, center_all, frame.from_dip_int(6));
        hbox.add(&edit, 0, center_all, frame.from_dip_int(4));
        bar.set_sizer(hbox, true);

        let body = Panel::builder(&frame).build();
        let content = match doc.filetype {
            // 図は、図を 1 ページに置いた Typst の文書として描く (render)
            FileType::Typ | FileType::Tbdg => {
                let view = TypstView::new(&body, frame);
                fill(&body, &view.container);
                Content::Typst(view)
            }
            FileType::Md => {
                let web = WebPreview::new(&body, frame, doc.path.as_deref(), None);
                fill(&body, &web.container);
                Content::Web(web)
            }
            FileType::Txt => {
                // 普通の EDIT (Rich2 にしない理由は tab.rs のコンソールと同じ: 拡大率の違うモニターが
                // 混ざった環境で RichEdit の字が二重に拡大される)
                let ctrl = TextCtrl::builder(&body)
                    .with_style(
                        TextCtrlStyle::MultiLine
                            | TextCtrlStyle::ReadOnly
                            | TextCtrlStyle::DontWrap,
                    )
                    .build();
                if let Some(font) = preview_font(&settings) {
                    ctrl.set_font(&font);
                }
                // タブ幅はプレビューの設定に合わせる (EDIT の既定は 8 文字)
                crate::textctrl::keep_tab_width(
                    &ctrl,
                    &settings,
                    crate::textctrl::preview_tab_width,
                );
                fill(&body, &ctrl);
                Content::Text(ctrl)
            }
        };

        let root = BoxSizer::builder(Orientation::Vertical).build();
        root.add(&bar, 0, SizerFlag::Expand, 0);
        root.add(&body, 1, SizerFlag::Expand, 0);
        frame.set_sizer(root, true);

        let viewer = Rc::new(Viewer {
            frame,
            doc: RefCell::new(doc),
            text: RefCell::new(text),
            content,
            body,
            _watch: Timer::new(&frame),
        });
        VIEWERS.with(|v| v.borrow_mut().push(viewer.clone()));
        viewer.bind(&edit);
        frame.layout();
        frame.show(true);
        viewer.render();
        viewer
    }

    fn bind(self: &Rc<Self>, edit: &Button) {
        let weak = Rc::downgrade(self);
        edit.on_click({
            let weak = weak.clone();
            move |_| {
                if let Some(v) = weak.upgrade() {
                    v.open_in_editor();
                }
            }
        });
        // メニュー (macOS だけにある。build_menu_bar)
        self.frame.on_menu({
            let weak = weak.clone();
            move |event| {
                let Some(v) = weak.upgrade() else {
                    return;
                };
                match event.get_id() {
                    ID_MENU_EDIT => v.open_in_editor(),
                    ID_MENU_CLOSE => {
                        v.frame.close(true);
                    }
                    ID_ABOUT => window::show_about(&v.frame),
                    window::ID_PREFERENCES => window::open_settings_from_viewer(&v.frame),
                    ID_EXIT => window::quit_app(),
                    _ => {}
                }
            }
        });
        // Esc で閉じる
        self.frame.on_char_hook({
            let weak = weak.clone();
            move |event| {
                if let (Some(v), WindowEventData::Keyboard(key)) = (weak.upgrade(), &event) {
                    if key.get_key_code() == Some(WXK_ESCAPE) {
                        v.frame.close(true);
                        return;
                    }
                }
                event.skip(true);
            }
        });
        self.frame.on_close({
            let weak = weak.clone();
            move |event| {
                if let Some(v) = weak.upgrade() {
                    crate::mermaid::release(&v.body);
                    // サイトモードのタイマーを止め、開発サーバーをほかで使っていなければ止める
                    if let Content::Web(web) = &v.content {
                        web.close();
                    }
                    VIEWERS.with(|list| list.borrow_mut().retain(|x| !Rc::ptr_eq(x, &v)));
                }
                event.skip(true);
            }
        });
        // 外部変更: 書き換わったら読み直す
        self._watch.on_tick({
            let weak = weak.clone();
            move |_| {
                if let Some(v) = weak.upgrade() {
                    v.check_external();
                }
            }
        });
        self._watch.start(EXTERNAL_CHECK_MS, false);
        match &self.content {
            // 大きさの変化 (合わせるモードの並べ直し) は TypstView が自分で扱う
            Content::Typst(_) => {}
            Content::Web(web) => {
                // 外部リンクはブラウザで、相対パスの .md などは別のプレビューウィンドウで
                let weak = weak.clone();
                web.on_message(move |msg| {
                    if let Some(url) = msg.strip_prefix("open:") {
                        webpreview::open_external(url);
                    } else if let Some(rel) = msg.strip_prefix("file:") {
                        let rel = crate::mdhtml::percent_decode(
                            rel.split(['?', '#']).next().unwrap_or(rel),
                        );
                        let base = weak.upgrade().and_then(|v| v.doc.borrow().path.clone());
                        let target = match base.as_ref().and_then(|p| p.parent()) {
                            Some(dir) => dir.join(&rel),
                            None => PathBuf::from(&rel),
                        };
                        if target.is_file() {
                            open_one(&target);
                        }
                    }
                });
            }
            Content::Text(_) => {}
        }
    }

    /// 今のテキストを描く
    fn render(&self) {
        // Typst (図も Typst で描く): フォントの一覧がまだできていなければ見送る
        // (できたら rerender_all_typst で組み直しに来る)
        if matches!(self.content, Content::Typst(_)) && crate::preview::engine_pending(&self.frame)
        {
            return;
        }
        let text = self.text.borrow().clone();
        match &self.content {
            Content::Typst(view) if self.doc.borrow().filetype.is_diagram() => {
                view.render(&crate::diagram::typst_source(&text), None);
            }
            Content::Typst(view) => {
                let path = self.doc.borrow().path.clone();
                view.render(&text, path.as_deref());
                // 文書の中の Mermaid を描かせる (描けたら rerender_typst で組み直す)
                crate::mermaid::render_pending(&self.body);
            }
            Content::Web(web) => {
                let path = self.doc.borrow().path.clone();
                web.set_markdown(&text, path.as_deref());
            }
            Content::Text(ctrl) => ctrl.set_value(&text),
        }
    }

    fn check_external(&self) {
        if !self.doc.borrow().changed_externally() {
            return;
        }
        let name = self.doc.borrow().title();
        let reloaded = self.doc.borrow_mut().reload(&settings::get());
        match reloaded {
            Ok(text) => {
                *self.text.borrow_mut() = text;
                self.render();
                self.frame
                    .set_status_text(&tr_args("status.reloaded", &[("name", &name)]), 0);
            }
            Err(e) => {
                self.doc.borrow_mut().acknowledge_external();
                // 消された (動かされた) のか、あるのに読めない (大きくなりすぎた・開けない) のか
                let message = if e.kind() == std::io::ErrorKind::NotFound {
                    tr_args("status.external_deleted", &[("name", &name)])
                } else {
                    tr_args(
                        "status.reload_failed",
                        &[("name", &name), ("error", &e.to_string())],
                    )
                };
                self.frame.set_status_text(&message, 0);
            }
        }
    }

    /// エディタで開いてこのウィンドウを閉じる
    fn open_in_editor(&self) {
        let Some(path) = self.doc.borrow().path.clone() else {
            return;
        };
        match window::all_windows().into_iter().next() {
            Some(win) => {
                window::open_file(&win, &path);
                win.borrow().frame.raise();
            }
            None => {
                // 開けず、設定でエディタのウィンドウも閉じたとき: このウィンドウまで閉じると何も残らず
                // 終了してしまうので、プレビューは開いたままにする
                if window::create_with_files(std::slice::from_ref(&path)).is_none() {
                    return;
                }
            }
        }
        self.frame.close(true);
    }
}

/// プレビューのフォント設定 (テキストファイルの表示用)
fn preview_font(settings: &settings::Settings) -> Option<Font> {
    Font::builder()
        .with_face_name(&settings.preview.font_face)
        .with_point_size(settings.preview.font_pt())
        .build()
}

/// 設定が変わった: プレビューのフォントが変わっていれば開いているプレビューウィンドウを描き直す。
/// テキストの表示と Markdown のコードはタブ幅 (`[preview] tab_width`) にも合わせる
pub fn apply_settings(before: &settings::Settings, after: &settings::Settings) {
    let font_changed = before.preview.font_face != after.preview.font_face
        || before.preview.font_size != after.preview.font_size;
    let tab_changed = before.preview.tab_width != after.preview.tab_width;
    let viewers: Vec<Rc<Viewer>> = VIEWERS.with(|v| v.borrow().clone());
    // 表示言語が変わった: メニューを作り直す (言語は呼び出し側が先に切り替えている)
    if before.general.language != after.general.language {
        for viewer in &viewers {
            build_menu_bar(&viewer.frame);
        }
    }
    if !font_changed && !tab_changed {
        return;
    }
    for viewer in viewers {
        match &viewer.content {
            Content::Typst(_) if font_changed => viewer.render(),
            Content::Web(web) => web.reload_page(),
            Content::Text(ctrl) => {
                if font_changed {
                    if let Some(font) = preview_font(after) {
                        ctrl.set_font(&font);
                    }
                }
                // タブ位置はフォントごとに決まるので、フォントを替えた後にも設定し直す
                crate::textctrl::apply_tab_width(ctrl, after, crate::textctrl::preview_tab_width);
            }
            _ => {}
        }
    }
}

/// Typst の文書を開いているプレビューウィンドウを組み直す (文書の中の Mermaid が描けたとき)
pub fn rerender_typst() {
    let viewers: Vec<Rc<Viewer>> = VIEWERS.with(|v| v.borrow().clone());
    for viewer in viewers {
        if viewer.doc.borrow().filetype == FileType::Typ {
            viewer.render();
        }
    }
}

/// Typst で描くプレビューウィンドウ (Typst の文書と図) をすべて組み直す
/// (フォントの一覧ができて、見送っていたプレビューを組むとき)
pub fn rerender_all_typst() {
    let viewers: Vec<Rc<Viewer>> = VIEWERS.with(|v| v.borrow().clone());
    for viewer in viewers {
        if matches!(viewer.content, Content::Typst(_)) {
            viewer.render();
        }
    }
}

/// 開いているプレビューウィンドウ
pub fn frames() -> Vec<Frame> {
    VIEWERS.with(|v| v.borrow().iter().map(|x| x.frame).collect())
}

/// 配色の明暗が変わった: プレビューウィンドウを描き直す
pub fn apply_theme(changed: crate::theme::Changed) {
    if !changed.preview && !changed.ui {
        return;
    }
    let viewers: Vec<Rc<Viewer>> = VIEWERS.with(|v| v.borrow().clone());
    for viewer in viewers {
        if changed.preview {
            match &viewer.content {
                Content::Typst(view) => {
                    view.apply_theme();
                    viewer.render();
                }
                Content::Web(web) => {
                    viewer.render();
                    web.reload_page();
                }
                Content::Text(_) => {}
            }
        }
        if changed.ui {
            viewer.frame.refresh(true, None);
        }
    }
}

/// "report.typ (プレビュー) - Typball"。末尾はメインウィンドウと同じ " - Typball"
/// macOS のメニューバー。macOS のメニューバーはアプリのもので、手前のウィンドウのものが出る。
/// ウィンドウにメニューバーが無いと、アプリメニューから「終了」(⌘Q) も「設定」も消えてしまう。
/// ID_ABOUT / ID_PREFERENCES / ID_EXIT の項目は、wx がアプリメニューへ移す (ファイルには出ない)。
/// ほかの OS ではメニューバーを付けない (ウィンドウの中に場所を取る)
fn build_menu_bar(frame: &Frame) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let file = Menu::builder()
        .append_item(ID_MENU_EDIT, &tr("viewer.menu_edit"), "")
        .append_item(ID_MENU_CLOSE, &tr("viewer.menu_close"), "")
        .append_item(ID_ABOUT, &tr("menu.about"), "")
        .append_item(window::ID_PREFERENCES, &tr("menu.preferences"), "")
        .append_item(ID_EXIT, &tr("menu.exit"), "")
        .build();
    let bar = MenuBar::builder().append(file, &tr("menu.file")).build();
    frame.set_menu_bar(bar);
}

fn window_title(doc: &Document) -> String {
    format!("{} ({}) - Typball", doc.title(), tr("viewer.title"))
}

/// `content` を `parent` いっぱいに置く
fn fill<W: WxWidget>(parent: &Panel, content: &W) {
    let sizer = BoxSizer::builder(Orientation::Vertical).build();
    sizer.add(content, 1, SizerFlag::Expand, 0);
    parent.set_sizer(sizer, true);
}
