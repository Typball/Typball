//! メインウィンドウ: フレーム・メニュー・タブの管理・ファイル操作・外部変更の監視
//!
//! ウィンドウは複数開ける (ファイル > 新しいウィンドウ / タブを新しいウィンドウへ移動 /
//! タブをバーの外へドラッグ)。すべてのウィンドウは同じプロセスにあり、[`all_windows`] で
//! 列挙できる。タブを別のウィンドウのタブバーへドロップするとそのウィンドウへ移る。
//! 「アクション」メニューは選択中のタブのファイル種別で中身が変わる。
//! タブの右クリックで、そのタブに対する操作 (閉じる・保存・読み直し・場所を開くなど) を出す。
//!
//! タブの帯は `tabbar.rs` の自前描画。ページ本体は置き場のパネル (`TabHost::pages`) の子で、
//! 選択中のページだけを置き場いっぱいに広げて見せ、他は隠す (wxSimplebook は使わない:
//! 選択中のページの前に挿入したり選択中のページを抜いたりすると隣のページを表示・フォーカス
//! してしまい、見えている内容と入力先がずれる)。`tabs` はタブバーと同じ並び。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::mpsc::TryRecvError;

use wxdragon::id::{ID_ABOUT, ID_EXIT, ID_HIGHEST, ID_NO, ID_OK, ID_SAVE, ID_YES};
use wxdragon::prelude::*;

use crate::actions::Action;
use crate::background::{self, Outcome};
use crate::backup;
use crate::dialogs;
#[cfg(windows)]
use crate::dnd_win;
use crate::document::{self, Document, SaveTarget};
use crate::editmenu::{self, EditItem};
use crate::editor;
use crate::fileio::{self, DecodeOptions, Encoding, LineEnding};
use crate::filetype::FileType;
use crate::i18n::{self, tr, tr_args};
use crate::scintilla;
use crate::session::{self, Session, TabState, WindowState};
use crate::session_dialog;
use crate::settings::{self, ExternalChange, LastTab, LineNumbers, SessionRestore, Settings, Wrap};
use crate::settings_dialog;
use crate::tab::{status_widths, EolField, PendingSave, Tab, TabHost, STATUS_FIELD_WIDTHS};
use crate::tabbar::{DragTarget, TabBar};
use crate::theme::{self, contains, inflate};
use crate::toolbar::{ToolBar, ToolItem};
use crate::update_dialog;

/// wxID_PREFERENCES。macOS ではこの ID のメニュー項目がアプリメニューの「設定…」に移される。
pub(crate) const ID_PREFERENCES: i32 = 5022;
const ID_NEW: i32 = ID_HIGHEST + 1;
/// 形式を選んで新規: ID_NEW_TYPE_BASE + FileType::ALL の添字
const ID_NEW_TYPE_BASE: i32 = ID_HIGHEST + 2;
const ID_OPEN: i32 = ID_HIGHEST + 10;
const ID_SAVE_AS: i32 = ID_HIGHEST + 11;
const ID_CLOSE_TAB: i32 = ID_HIGHEST + 12;
const ID_NEW_WINDOW: i32 = ID_HIGHEST + 13;
const ID_MOVE_TAB: i32 = ID_HIGHEST + 14;
const ID_CLOSE_OTHERS: i32 = ID_HIGHEST + 15;
const ID_CLOSE_ALL: i32 = ID_HIGHEST + 16;
const ID_RELOAD: i32 = ID_HIGHEST + 17;
const ID_OPEN_FOLDER: i32 = ID_HIGHEST + 18;
const ID_COPY_PATH: i32 = ID_HIGHEST + 19;
const ID_VIEW_OUTLINE: i32 = ID_HIGHEST + 20;
const ID_VIEW_PREVIEW: i32 = ID_HIGHEST + 21;
/// 折り返し: ID_WRAP_BASE + Wrap::ALL の添字
const ID_WRAP_BASE: i32 = ID_HIGHEST + 22;
/// 行番号の位置: ID_LINE_NUMBERS_BASE + LineNumbers::ALL の添字
const ID_LINE_NUMBERS_BASE: i32 = ID_HIGHEST + 25;
const ID_VIEW_RULER: i32 = ID_HIGHEST + 29;
const ID_VIEW_CHANGES: i32 = ID_HIGHEST + 30;
const ID_NO_ACTIONS: i32 = ID_HIGHEST + 31;
const ID_CLEAR_CHANGES: i32 = ID_HIGHEST + 32;
const ID_CLEAR_SAVED: i32 = ID_HIGHEST + 33;
const ID_CHECK_UPDATE: i32 = ID_HIGHEST + 34;
const ID_FIND: i32 = ID_HIGHEST + 35;
const ID_FIND_NEXT: i32 = ID_HIGHEST + 36;
const ID_FIND_PREV: i32 = ID_HIGHEST + 37;
const ID_REPLACE: i32 = ID_HIGHEST + 38;
const ID_GOTO_LINE: i32 = ID_HIGHEST + 39;
const ID_VIEW_CONSOLE: i32 = ID_HIGHEST + 40;
const ID_OPEN_VIEWER: i32 = ID_HIGHEST + 41;
const ID_VIEW_TOOLBAR: i32 = ID_HIGHEST + 42;
/// 編集 > 改行コード: ID_EOL_BASE + `LineEnding::ALL` の添字 (+43 .. +45)
const ID_EOL_BASE: i32 = ID_HIGHEST + 43;
/// 表示 > 記号を表示: 改行 / EOF / 空白とタブ
const ID_VIEW_EOL: i32 = ID_HIGHEST + 46;
const ID_VIEW_EOF: i32 = ID_HIGHEST + 47;
const ID_VIEW_WHITESPACE: i32 = ID_HIGHEST + 48;
/// 編集 > タブをスペースに変換 / スペースをタブに変換 (文書全体)
const ID_TABS_TO_SPACES: i32 = ID_HIGHEST + 49;
const ID_SPACES_TO_TABS: i32 = ID_HIGHEST + 50;
/// ファイル > セッション: 前回のセッションを復元 / セッションの一覧 / 名前を付けて保存
const ID_SESSION_RESTORE: i32 = ID_HIGHEST + 51;
const ID_SESSION_LIST: i32 = ID_HIGHEST + 52;
const ID_SESSION_SAVE: i32 = ID_HIGHEST + 53;
/// 文字コードを指定して開き直す (`Encoding::all` の添字)。
/// +400 .. はメニューの他の ID (+60 編集 / +100 アクション / +200 ペイン) と重ならない (末尾のテストで確かめる)。
/// 更新ダイアログの +300 と設定ダイアログの +400 はダイアログの戻り値で、メニューの ID ではない
const ID_ENC_REOPEN_BASE: i32 = ID_HIGHEST + 400;
/// 文字コードの一覧の上限 (ID の範囲)
const ENC_MAX: i32 = 40;
/// 未保存の文書のスナップショットは外部変更の監視のタイマー (EXTERNAL_CHECK_MS) の何回に 1 回か。
/// 別のタイマーにはしない: wxDragon の Timer は ID が wxID_ANY のままなので、同じフレームに 2 つ付けると
/// 後から束縛したハンドラだけが両方のタイマーのイベントを受け取り、先のものが呼ばれなくなる
const BACKUP_EVERY_TICKS: u32 = 3;
const MB: u64 = 1024 * 1024;
// 編集項目は editmenu.rs (ID_HIGHEST + 60 ..)、アクションは actions.rs (+100 ..)

/// 表示メニューの折り返しの並び (EmEditor と同じ順)
const WRAP_MENU_ORDER: [Wrap; 3] = [Wrap::None, Wrap::Column, Wrap::Window];

/// メニューバー内の位置 (置き換え・チェック更新に使う)
const MENU_EDIT: usize = 1;
const MENU_VIEW: usize = 3;
const MENU_ACTIONS: usize = 4;

/// 外部変更を確認する間隔 (ms)
const EXTERNAL_CHECK_MS: i32 = 2000;

/// ステータスバーのスタイル: wxSTB_SIZEGRIP | wxSTB_SHOW_TIPS | wxSTB_ELLIPSIZE_END
/// | wxFULL_REPAINT_ON_RESIZE (= wxSTB_DEFAULT_STYLE)。右下にサイズ変更のつまみが出る
const STATUS_BAR_STYLE: i64 = 0x0010 | 0x0020 | 0x0100 | 0x0001_0000;

/// タブバーの外にドロップしたとき、このぶんだけ外れていても「そのバーへ」とみなす (DIP)
const DROP_MARGIN: i32 = 24;

pub struct MainWindow {
    pub frame: Frame,
    /// メニューバーの下のツールバー (設定 `[general] show_toolbar` で出し入れする)
    toolbar: ToolBar,
    host: TabHost,
    /// タブバーと同じ並び
    tabs: Vec<Tab>,
    /// Drop されるとタイマーが止まるので保持する
    _timer: Option<Timer<Frame>>,
    /// 外部変更のダイアログを出している間は再入しない
    checking: bool,
    /// セッションに記録する位置と大きさ。最大化・最小化している間は、その前の値を持ち続ける
    /// (`winplace::save` が、元に戻したときの位置と大きさを残す)
    place: RefCell<settings::Window>,
}

pub type WindowRef = Rc<RefCell<MainWindow>>;

thread_local! {
    /// 開いているウィンドウ。閉じたら外す
    static WINDOWS: RefCell<Vec<WindowRef>> = const { RefCell::new(Vec::new()) };
    /// 最後にアクティブになったウィンドウ (別プロセスから渡されたファイルを開く先)
    static ACTIVE: RefCell<Weak<RefCell<MainWindow>>> = const { RefCell::new(Weak::new()) };
}

pub fn all_windows() -> Vec<WindowRef> {
    WINDOWS.with(|w| w.borrow().clone())
}

/// 最後にアクティブになったウィンドウ。無ければ (閉じていれば) 残っているウィンドウの先頭
pub fn active_window() -> Option<WindowRef> {
    ACTIVE
        .with(|a| a.borrow().upgrade())
        .or_else(|| all_windows().into_iter().next())
}

fn set_active(win: &WindowRef) {
    ACTIVE.with(|a| *a.borrow_mut() = Rc::downgrade(win));
}

/// ウィンドウを前面に出す (最小化していれば戻す)。別プロセスから渡されたファイルを開いたときに使う。
/// Windows では送った側が AllowSetForegroundWindow を呼んでいるので、wx の Raise (SetForegroundWindow) が効く
pub fn bring_to_front(frame: &Frame) {
    if frame.is_iconized() {
        frame.iconize(false);
    }
    frame.raise();
}

fn unregister(win: &WindowRef) {
    ACTIVE.with(|a| {
        let mut a = a.borrow_mut();
        if a.upgrade().is_some_and(|x| Rc::ptr_eq(&x, win)) {
            *a = Weak::new();
        }
    });
    let last = WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|x| !Rc::ptr_eq(x, win));
        w.is_empty()
    });
    // 最後のウィンドウが閉じたら、サイトモードで起動した開発サーバーを止める
    // (wx のメインループから戻らずにプロセスが終わることがあるので main.rs の後始末だけには頼らない)
    if last {
        crate::site::stop_all();
    }
}

impl MainWindow {
    /// 選択中のタブ
    pub fn current_tab(&self) -> Option<Tab> {
        self.host
            .tabbar
            .selected()
            .and_then(|i| self.tabs.get(i))
            .cloned()
    }

    fn tab_for_path(&self, path: &Path) -> Option<Tab> {
        self.tabs
            .iter()
            .find(|t| t.doc.borrow().path.as_deref() == Some(path))
            .cloned()
    }

    fn tab_at(&self, index: usize) -> Option<Tab> {
        self.tabs.get(index).cloned()
    }

    fn index_of(&self, tab: &Tab) -> Option<usize> {
        self.tabs.iter().position(|t| t.key() == tab.key())
    }

    /// `tab` のページだけを見せる: 他のページを隠し、このページを置き場いっぱいに広げて表示する。
    /// 隠す → 広げる → 出す の順にしておくと、途中で別のページが見えることがない
    fn show_tab_page(&self, tab: &Tab) {
        for other in &self.tabs {
            if other.key() != tab.key() && other.page.is_shown() {
                other.page.show(false);
            }
        }
        self.fit_page(tab);
        if !tab.page.is_shown() {
            tab.page.show(true);
            // 隠れている間に同じ形式の他のタブでペインの大きさが変わっていれば合わせる
            tab.apply_pane_sizes();
        }
    }

    /// タブバーの `index` 番目のタブのページを表示する
    fn show_page(&self, index: usize) {
        if let Some(tab) = self.tabs.get(index) {
            self.show_tab_page(tab);
        }
    }

    /// ページを置き場いっぱいに広げる
    fn fit_page(&self, tab: &Tab) {
        let size = self.host.pages.get_client_size();
        tab.page
            .set_size_with_pos(0, 0, size.width.max(0), size.height.max(0));
    }

    /// 置き場の大きさが変わった: 表示中のページを合わせる (隠れているページは表示するときに合わせる)
    fn fit_current_page(&self) {
        if let Some(tab) = self.current_tab() {
            self.fit_page(&tab);
        }
    }
}

// ---------------------------------------------------------------------------
// 生成
// ---------------------------------------------------------------------------

/// 既定の形式の新規タブ (形式ごとの雛形) を 1 つ開いたウィンドウを作って表示する
pub fn create() -> WindowRef {
    let win = build_window(None, None);
    new_tab(&win, default_filetype(&settings::get()), None);
    reveal(&win);
    win
}

/// ウィンドウを作って `files` を開く (空なら [`create`] と同じ)。
///
/// 1 つも開けなかった (存在しない、読めない、確認で取りやめた) ときは、最後のタブを閉じたときと同じに
/// 設定 `[general] last_tab` に従う: 空のタブを 1 つ開くか、ウィンドウを閉じて None を返す
/// (ほかにウィンドウが無ければ、そのまま終了になる)
pub fn create_with_files(files: &[PathBuf]) -> Option<WindowRef> {
    if files.is_empty() {
        return Some(create());
    }
    let win = build_window(None, None);
    for path in files {
        open_file(&win, path);
    }
    show_or_settle(win)
}

/// 開くはずだったファイルが 1 つも開けなかったときのウィンドウ ([`create_with_files`] で全部が
/// 開けなかったときと同じ。プレビューウィンドウで開くはずのファイルが開けなかったときに使う)
pub fn create_after_failure() -> Option<WindowRef> {
    show_or_settle(build_window(None, None))
}

/// 作ったウィンドウを表示する。タブが 1 つも入っていなければ [`settle_without_tabs`] に任せ、
/// ウィンドウを閉じたら None
fn show_or_settle(win: WindowRef) -> Option<WindowRef> {
    if win.borrow().tabs.is_empty() && !settle_without_tabs(&win) {
        return None;
    }
    reveal(&win);
    Some(win)
}

/// タブが 1 つも無いウィンドウを、設定 `[general] last_tab` に従って始末する: 空のタブを 1 つ開くか、
/// ウィンドウを閉じる (最後のウィンドウなら終了になる)。ウィンドウが残るなら true
fn settle_without_tabs(win: &WindowRef) -> bool {
    let settings = settings::get();
    match settings.general.last_tab {
        LastTab::KeepEmpty => {
            new_tab(win, default_filetype(&settings), None);
            true
        }
        LastTab::CloseWindow => {
            // on_close はタブが無いので確認無しで通る。破棄は wx がアイドル時に行う
            let frame = win.borrow().frame;
            frame.close(false);
            false
        }
    }
}

/// タブ無しのウィンドウ (タブの移動用)。`position` を指定しなければ設定の位置。
/// タブを入れた側が [`reveal`] で表示する
fn create_empty(position: Option<Point>) -> WindowRef {
    build_window(position, None)
}

/// 作ったウィンドウを表示する (もう出ていれば何もしない)。
///
/// Windows では [`build_window`] はウィンドウを表示しない。先に表示すると、枠と空の中身がすぐ画面に出て、
/// タブ (エディタやペイン) ができるまでの間 (0.1 秒あまり) 空のウィンドウが見える。子ウィンドウを見えている
/// ウィンドウの中に作るのも、隠れているうちに作るより遅い。タブを入れ終えてから表示すれば、中身ごと一度に出る。
/// ウィンドウを作った側は、タブを入れた後に必ずこれを呼ぶ (ほかの OS では `build_window` がもう表示している)
fn reveal(win: &WindowRef) {
    let frame = win.borrow().frame;
    if frame.is_shown() {
        return;
    }
    crate::startlog::mark("window: showing");
    frame.show(true);
    crate::startlog::mark("window: shown");
    // 隠れている間に当てたフォーカスは、表示したときに他の部品へ移ることがあるので当て直す
    let tab = win.borrow().current_tab();
    if let Some(tab) = tab {
        tab.focus_editor();
    }
}

/// まだ表示していないウィンドウをすべて表示する。ウィンドウを親にしたダイアログを出す前に呼ぶ
/// (ファイルを開く途中の確認やエラーが、何も無い画面にダイアログだけ出ることのないように)
pub fn reveal_all() {
    for win in all_windows() {
        // タブを入れている最中 (borrow_mut) に呼ばれることはないが、念のため借りられないときは飛ばす
        if win.try_borrow().is_ok() {
            reveal(&win);
        }
    }
}

/// フレーム・メニュー・タブバー・ステータスバーを作る (タブは入れない。Windows では表示もしない: [`reveal`])。
/// `place` はセッションから開き直すウィンドウの位置と大きさ (無ければ設定のもの)
fn build_window(position: Option<Point>, place: Option<&settings::Window>) -> WindowRef {
    let settings = settings::get();
    // 設定の位置に出すときは、先にあるウィンドウと重ならないよう少しずつずらす。
    // セッションから開き直すときは、記録した位置そのまま
    let offset = match place {
        Some(_) => 0,
        None => all_windows().len() as i32 * 30,
    };
    let saved = match place {
        // 大きさの記録が無い (最大化したままだった) なら、設定の大きさを使う
        Some(place) => settings::Window {
            width: place.width.or(settings.window.width),
            height: place.height.or(settings.window.height),
            ..place.clone()
        },
        None => settings.window.clone(),
    };
    // 最大化は、位置の指定が無い (切り離したタブのウィンドウではない) 最初のウィンドウと、
    // セッションから開き直すウィンドウで戻す
    let maximize = saved.maximized && offset == 0 && position.is_none();

    // ウィンドウは位置・サイズ・中身をすべて決めてから表示する (起動時のちらつき防止。Windows ではタブも
    // 入れてから: reveal)。
    // サイズは作ったあと、置き先のモニターの拡大率で DIP から換算して当てる (winplace::restore)
    let mut builder = Frame::builder().with_title("Typball");
    let saved_position = match (saved.x, saved.y) {
        (Some(x), Some(y)) => Some(Point::new(x + offset, y + offset)),
        _ => None,
    };
    let position = position.or(saved_position);
    if let Some(p) = position {
        builder = builder.with_position(p);
    }
    crate::startlog::mark("window: start");
    let frame = builder.build();
    crate::winplace::restore(&frame, &saved, position);
    crate::startlog::mark("window: frame");
    crate::appicon::apply(&frame);
    let status = frame.create_status_bar(
        STATUS_FIELD_WIDTHS.len() as i32,
        STATUS_BAR_STYLE,
        -1,
        "status",
    );
    status.set_status_widths(&status_widths(&frame));
    let eol = EolField::new(&status);
    crate::startlog::mark("window: status bar");
    // 拡大率の違うモニターへ移ったら欄の幅を測り直す (wx は欄の幅を拡大率に合わせて直さない。
    // WM_DPICHANGED を処理したあとにウィンドウの大きさを変えるので、サイズイベントで拡大率の変化を見る)
    frame.on_size({
        let scale = Cell::new(frame.from_dip_int(9600));
        let eol = eol.clone();
        move |_| {
            let now = frame.from_dip_int(9600);
            if now != scale.get() {
                scale.set(now);
                status.set_status_widths(&status_widths(&frame));
                eol.rescale();
            }
        }
    });

    // 配色 (ライト / ダーク) が変わったら塗り直す (OS の切り替え・設定の変更)
    watch_system_theme(&frame);

    let panel = Panel::builder(&frame).build();
    let toolbar = ToolBar::new(&panel);
    toolbar.window().show(settings.general.show_toolbar);
    let tabbar = TabBar::new(&panel);
    let pages = Panel::builder(&panel).build();
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(toolbar.window(), 0, SizerFlag::Expand, 0);
    root.add(tabbar.window(), 0, SizerFlag::Expand, 0);
    root.add(&pages, 1, SizerFlag::Expand, 0);
    panel.set_sizer(root, true);

    let win: WindowRef = Rc::new(RefCell::new(MainWindow {
        frame,
        toolbar: toolbar.clone(),
        host: TabHost {
            pages,
            tabbar: tabbar.clone(),
            frame,
            status,
            eol,
            on_panes_changed: Rc::new(|| {}),
            on_layout_changed: Rc::new(|| {}),
            on_action: Rc::new(|_| {}),
            on_drop_files: Rc::new(|_| false),
            on_key: Rc::new(|_| {}),
        },
        tabs: Vec::new(),
        _timer: None,
        checking: false,
        place: RefCell::new(saved),
    }));
    WINDOWS.with(|w| w.borrow_mut().push(win.clone()));
    set_active(&win);
    let weak = Rc::downgrade(&win);
    pages.on_size({
        let weak = weak.clone();
        move |_| {
            if let Some(win) = weak.upgrade() {
                if let Ok(w) = win.try_borrow() {
                    w.fit_current_page();
                }
            }
        }
    });
    win.borrow_mut().host.on_drop_files = Rc::new({
        let weak = weak.clone();
        move |files| match weak.upgrade() {
            Some(win) => drop_files(&win, files),
            None => false,
        }
    });
    win.borrow_mut().host.on_panes_changed = Rc::new({
        let weak = weak.clone();
        move || {
            if let Some(win) = weak.upgrade() {
                update_dynamic_menus(&win);
            }
        }
    });
    win.borrow_mut().host.on_key = Rc::new({
        let weak = weak.clone();
        move |key| {
            if let Some(win) = weak.upgrade() {
                handle_key(&win, key);
            }
        }
    });
    win.borrow_mut().host.on_layout_changed = Rc::new(relayout_all_panes);
    win.borrow_mut().host.on_action = Rc::new({
        let weak = weak.clone();
        move |action| {
            if let Some(win) = weak.upgrade() {
                handle_menu(&win, action.id());
            }
        }
    });
    crate::startlog::mark("window: tool bar and tab bar");
    build_menu_bar(&win);
    crate::startlog::mark("window: menu bar");

    frame.on_menu({
        let weak = weak.clone();
        move |event| {
            if let Some(win) = weak.upgrade() {
                handle_menu(&win, event.get_id());
            }
        }
    });
    // メニューを開くたびに編集項目の有効 / 無効をフォーカスのあるコントロールに合わせる
    frame.on_menu_opened({
        let weak = weak.clone();
        move |_| {
            if let Some(win) = weak.upgrade() {
                update_edit_menu(&win);
            }
        }
    });
    bind_tabbar(&win, &tabbar);
    bind_toolbar(&win, &toolbar);
    frame.on_activate({
        let weak = weak.clone();
        move |event| {
            if let Some(win) = weak.upgrade() {
                if let WindowEventData::Activate(a) = &event {
                    if a.is_active() {
                        set_active(&win);
                    }
                }
                check_external_changes(&win);
            }
        }
    });
    frame.on_close({
        let weak = weak.clone();
        move |event| {
            let Some(win) = weak.upgrade() else {
                event.skip(true);
                return;
            };
            // 更新の再起動では確認済みなので聞き直さない
            if !RESTARTING.with(|r| r.get()) && !confirm_close_all(&win) {
                if let WindowEventData::General(e) = &event {
                    e.veto();
                }
                return;
            }
            save_window_geometry(&win.borrow().frame);
            // セッションに残す、閉じる直前の状態 (未保存の確認で保存した文書は、もう保存先を持っている)
            let state = window_state(&win.borrow()).unwrap_or_default();
            // Mermaid を描く見えない WebView がこのウィンドウにあれば手放す (次に使うときに作り直される)
            crate::mermaid::release(&win.borrow().host.pages);
            // 閉じるタブのスナップショットは要らない (未保存の確認は済んでいる)
            let tabs = win.borrow().tabs.clone();
            for tab in &tabs {
                tab.pending_save().borrow_mut().take();
                backup::remove(tab.backup_id());
            }
            unregister(&win);
            let now = session::now();
            if all_windows().is_empty() {
                backup::discard_own();
                // 最後のウィンドウ: セッションを締める (このウィンドウが「開いていたウィンドウ」になる)
                session::finish(state, &now);
            } else {
                // 他のウィンドウは残る: 閉じたウィンドウとして覚えておく (セッションの一覧から開き直せる)
                session::window_closed(state, &now);
                record_session();
            }
            event.skip(true);
        }
    });
    // エクスプローラーなどからのファイルのドロップ。フレームに付けると、自分のドロップ先を
    // 持たない子ウィンドウ (タブバー・ペイン・ステータスバーなど) の上もまとめて受けられる。
    // エディタ (Scintilla) は自分のドロップ先を持つので tab.rs で別に付ける
    let on_drop = {
        let weak = weak.clone();
        move |files: Vec<String>| match weak.upgrade() {
            Some(win) => drop_files(&win, files),
            None => false,
        }
    };
    #[cfg(windows)]
    dnd_win::install(&frame, Rc::new(on_drop));
    #[cfg(not(windows))]
    FileDropTarget::builder(&frame)
        .with_on_enter(|_, _, _| DragResult::Copy)
        .with_on_drag_over(|_, _, _| DragResult::Copy)
        .with_on_drop_files(move |files, _x, _y| on_drop(files))
        .build();
    // 外部変更の監視 (裏で続いている保存の結果もここで拾う) と、未保存の文書のスナップショット
    let timer = Timer::new(&frame);
    timer.on_tick({
        let weak = weak.clone();
        let ticks = Cell::new(0u32);
        move |_| {
            if let Some(win) = weak.upgrade() {
                fileio::debug_log(|| format!("tick {}", ticks.get() + 1));
                check_external_changes(&win);
                flush_tab_changes(&win);
                let n = ticks.get() + 1;
                ticks.set(n);
                if n % BACKUP_EVERY_TICKS == 0 {
                    backup_tick(&win);
                    record_session();
                }
            }
        }
    });
    timer.start(EXTERNAL_CHECK_MS, false);
    win.borrow_mut()._timer = Some(timer);

    if maximize {
        frame.maximize(true);
    }
    #[cfg(windows)]
    end_session::watch(&frame);
    if cfg!(windows) {
        // 表示する前にタブを入れるので、ここで中身 (ツールバー・タブバー・ページの置き場) を今の大きさに
        // 並べておく。並べないと置き場の大きさが決まらず、タブのペインの幅を間違った大きさから計算する
        // ことになる (最大化で出すときは、wx が最大化後の大きさを返すので、その大きさで並ぶ)
        frame.layout();
    } else {
        // macOS と GTK は今までどおり先に表示する (reveal は何もしない)。どちらも表示した瞬間に空の
        // ウィンドウが見えるわけではなく起動は十分速い。表示前に中身を作る順は Windows でしか確かめていない
        frame.show(true);
    }
    crate::startlog::mark("window: built");
    win
}

/// タブバーの操作をウィンドウの処理につなぐ
fn bind_tabbar(win: &WindowRef, tabbar: &TabBar) {
    let weak = Rc::downgrade(win);
    tabbar.on_select({
        let weak = weak.clone();
        move |index| {
            if let Some(win) = weak.upgrade() {
                win.borrow().show_page(index);
                on_tab_changed(&win);
            }
        }
    });
    tabbar.on_close({
        let weak = weak.clone();
        move |index| {
            if let Some(win) = weak.upgrade() {
                let tab = win.borrow().tab_at(index);
                if let Some(tab) = tab {
                    close_tab(&win, &tab);
                }
            }
        }
    });
    tabbar.on_context({
        let weak = weak.clone();
        move |_| {
            if let Some(win) = weak.upgrade() {
                show_tab_context_menu(&win);
            }
        }
    });
    tabbar.on_reorder({
        let weak = weak.clone();
        move |from, to| {
            if let Some(win) = weak.upgrade() {
                reorder_tab(&win, from, to);
            }
        }
    });
    tabbar.on_drag_end({
        let weak = weak.clone();
        move |index, screen| {
            if let Some(win) = weak.upgrade() {
                let tab = win.borrow().tab_at(index);
                if let Some(tab) = tab {
                    drop_tab(&win, &tab, screen);
                }
            }
        }
    });
    tabbar.on_new_tab({
        let weak = weak.clone();
        move |_| {
            if let Some(win) = weak.upgrade() {
                new_tab(&win, default_filetype(&settings::get()), None);
            }
        }
    });
    tabbar.on_drag_target({
        let weak = weak.clone();
        move |_, screen| match weak.upgrade() {
            Some(win) => drag_target(&win, screen),
            None => DragTarget::Nothing,
        }
    });
}

/// ツールバーのボタンをメニューと同じ処理につなぎ、有効 / 無効をアイドル時に合わせる
fn bind_toolbar(win: &WindowRef, toolbar: &ToolBar) {
    let weak = Rc::downgrade(win);
    toolbar.on_click({
        let weak = weak.clone();
        move |item| {
            if let Some(win) = weak.upgrade() {
                handle_menu(&win, toolbar_id(item));
            }
        }
    });
    toolbar.on_dropdown({
        let toolbar = toolbar.clone();
        move |item, screen| {
            if item != ToolItem::New {
                return;
            }
            // 形式を選んで新規 (ファイルメニューの「形式を選んで新規」と同じ ID)。
            // 選ばれた項目はツールバー → フレームへ伝わり frame.on_menu に届く
            let mut menu = Menu::builder().build();
            for (i, ft) in FileType::ALL.iter().enumerate() {
                menu.append(
                    ID_NEW_TYPE_BASE + i as i32,
                    &tr(ft.name_key()),
                    "",
                    ItemKind::Normal,
                );
            }
            toolbar.window().popup_menu(&mut menu, Some(screen));
        }
    });
    // 編集の項目はフォーカス先や選択で変わるので、イベントを処理し終えるたびに合わせる
    // (wxToolBar の UpdateUI と同じやり方)。変わったときだけ描き直す
    let frame = win.borrow().frame;
    frame.on_idle(move |_| {
        crate::startlog::mark_once(&crate::startlog::FIRST_IDLE, "first idle");
        let Some(win) = weak.upgrade() else {
            return;
        };
        let Ok(w) = win.try_borrow() else {
            return;
        };
        let tab = w.current_tab();
        let target = tab.as_ref().map(|t| t.edit_target());
        w.toolbar.set_enabled(|item| match item {
            ToolItem::New | ToolItem::Open => true,
            ToolItem::Save => tab.is_some(),
            // 検索と置換はテキストのエディタのもの (図のタブでは使えない)
            ToolItem::Find | ToolItem::Replace => tab.as_ref().is_some_and(|t| !t.is_diagram()),
            _ => match (toolbar_edit_item(item), &target) {
                (Some(edit), Some(target)) => edit.enabled(target),
                _ => false,
            },
        });
    });
}

/// ツールバーのボタンに対応するメニューの ID
fn toolbar_id(item: ToolItem) -> i32 {
    match item {
        ToolItem::New => ID_NEW,
        ToolItem::Open => ID_OPEN,
        ToolItem::Save => ID_SAVE,
        ToolItem::Find => ID_FIND,
        ToolItem::Replace => ID_REPLACE,
        _ => toolbar_edit_item(item).map(|e| e.id()).unwrap_or(0),
    }
}

/// ツールバーの編集ボタンに対応する編集項目
fn toolbar_edit_item(item: ToolItem) -> Option<EditItem> {
    match item {
        ToolItem::Undo => Some(EditItem::Undo),
        ToolItem::Redo => Some(EditItem::Redo),
        ToolItem::Cut => Some(EditItem::Cut),
        ToolItem::Copy => Some(EditItem::Copy),
        ToolItem::Paste => Some(EditItem::Paste),
        _ => None,
    }
}

/// 全ウィンドウのツールバーを設定に合わせて出し入れする
fn apply_toolbar_visibility(show: bool) {
    for win in all_windows() {
        let w = win.borrow();
        let bar = w.toolbar.window();
        if bar.is_shown() != show {
            bar.show(show);
            if let Some(parent) = bar.get_parent() {
                parent.layout();
            }
        }
    }
}

/// 全ウィンドウの Typst のタブのプレビューを組み直す (文書の中の Mermaid が描けたとき)
pub fn rerender_typst() {
    for win in all_windows() {
        let tabs = win.borrow().tabs.clone();
        for tab in &tabs {
            tab.rerender_typst();
        }
    }
}

/// 全ウィンドウの全タブのペインを設定の置き場に合わせて並べ直す
fn relayout_all_panes() {
    for win in all_windows() {
        let tabs = win.borrow().tabs.clone();
        for tab in &tabs {
            tab.relayout_panes();
        }
    }
}

/// 設定の既定の形式 (不正な値なら txt)
fn default_filetype(settings: &Settings) -> FileType {
    FileType::from_extension(&settings.files.default_filetype)
}

/// 無題の番号: 開いている無題の文書が使っていない最小の番号 (閉じた番号は再利用する)
fn next_untitled_number() -> usize {
    let mut used: Vec<usize> = all_windows()
        .iter()
        .flat_map(|w| {
            w.borrow()
                .tabs
                .iter()
                .filter_map(|t| {
                    let doc = t.doc.borrow();
                    doc.path.is_none().then_some(doc.untitled)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    used.sort_unstable();
    used.dedup();
    (1..).find(|n| !used.contains(n)).unwrap_or(1)
}

// ---------------------------------------------------------------------------
// メニュー
// ---------------------------------------------------------------------------

/// 現在の言語でメニューバーを作り直す
pub fn build_menu_bar(win: &WindowRef) {
    let frame = win.borrow().frame;

    let file = Menu::builder()
        .append_item(ID_NEW, &tr("menu.new"), &tr("menu.help_text.new"))
        .build();
    let new_as = Menu::builder().build();
    for (i, ft) in FileType::ALL.iter().enumerate() {
        new_as.append(
            ID_NEW_TYPE_BASE + i as i32,
            &tr(ft.name_key()),
            "",
            ItemKind::Normal,
        );
    }
    file.append_submenu(new_as, &tr("menu.new_as"), "");
    file.append(
        ID_OPEN,
        &tr("menu.open"),
        &tr("menu.help_text.open"),
        ItemKind::Normal,
    );
    file.append_separator();
    file.append(
        ID_SAVE,
        &tr("menu.save"),
        &tr("menu.help_text.save"),
        ItemKind::Normal,
    );
    file.append(
        ID_SAVE_AS,
        &tr("menu.save_as"),
        &tr("menu.help_text.save_as"),
        ItemKind::Normal,
    );
    // 文字コードを指定して開き直す (読み間違えたとき)。保存時の文字コードは「名前を付けて保存」の
    // ダイアログで選ぶ
    let reopen = Menu::builder().build();
    for (i, e) in Encoding::all().iter().enumerate().take(ENC_MAX as usize) {
        reopen.append(
            ID_ENC_REOPEN_BASE + i as i32,
            &e.label(),
            &tr("menu.help_text.encoding_reopen"),
            ItemKind::Normal,
        );
    }
    file.append_submenu(reopen, &tr("menu.encoding_reopen"), "");
    file.append(
        ID_CLOSE_TAB,
        &tr("menu.close_tab"),
        &tr("menu.help_text.close_tab"),
        ItemKind::Normal,
    );
    file.append_separator();
    file.append(
        ID_OPEN_VIEWER,
        &tr("menu.open_viewer"),
        &tr("menu.help_text.open_viewer"),
        ItemKind::Normal,
    );
    file.append_separator();
    file.append(
        ID_NEW_WINDOW,
        &tr("menu.new_window"),
        &tr("menu.help_text.new_window"),
        ItemKind::Normal,
    );
    file.append(
        ID_MOVE_TAB,
        &tr("menu.move_tab"),
        &tr("menu.help_text.move_tab"),
        ItemKind::Normal,
    );
    file.append_separator();
    // セッション (ウィンドウごとのタブの状態)。記録は自動なので、ここにあるのは開き直す操作と、名前を付けた保存
    let sessions = Menu::builder()
        .append_item(
            ID_SESSION_RESTORE,
            &tr("menu.session_restore"),
            &tr("menu.help_text.session_restore"),
        )
        .append_item(
            ID_SESSION_LIST,
            &tr("menu.session_list"),
            &tr("menu.help_text.session_list"),
        )
        .append_separator()
        .append_item(
            ID_SESSION_SAVE,
            &tr("menu.session_save"),
            &tr("menu.help_text.session_save"),
        )
        .build();
    file.append_submenu(sessions, &tr("menu.session"), "");
    file.append_separator();
    file.append(
        ID_EXIT,
        &tr("menu.exit"),
        &tr("menu.help_text.exit"),
        ItemKind::Normal,
    );

    let edit = editmenu::edit_menu();
    // 改行コード: 文書のすべての改行を選んだものに変換する (印は今の改行コード)。ラジオ項目にしない:
    // wx は印の付いたラジオ項目を選んでもイベントを送らないので、改行が混ざった文書を今の改行コードに
    // そろえ直せなくなる
    let eol_menu = Menu::builder().build();
    for (i, eol) in LineEnding::ALL.iter().enumerate() {
        eol_menu.append(
            ID_EOL_BASE + i as i32,
            &tr(eol.label_key()),
            &tr("menu.help_text.line_ending"),
            ItemKind::Check,
        );
    }
    edit.append_separator();
    edit.append_submenu(eol_menu, &tr("menu.line_ending"), "");
    // タブとスペースの一括変換 (文書全体)
    edit.append(
        ID_TABS_TO_SPACES,
        &tr("menu.tabs_to_spaces"),
        &tr("menu.help_text.tabs_to_spaces"),
        ItemKind::Normal,
    );
    edit.append(
        ID_SPACES_TO_TABS,
        &tr("menu.spaces_to_tabs"),
        &tr("menu.help_text.spaces_to_tabs"),
        ItemKind::Normal,
    );

    let search = Menu::builder()
        .append_item(ID_FIND, &tr("menu.find"), &tr("menu.help_text.find"))
        .append_item(ID_FIND_NEXT, &tr("menu.find_next"), "")
        .append_item(ID_FIND_PREV, &tr("menu.find_prev"), "")
        .append_item(
            ID_REPLACE,
            &tr("menu.replace"),
            &tr("menu.help_text.replace"),
        )
        .append_separator()
        .append_item(
            ID_GOTO_LINE,
            &tr("menu.goto_line"),
            &tr("menu.help_text.goto_line"),
        )
        .build();

    let view = Menu::builder().build();
    for wrap in WRAP_MENU_ORDER {
        view.append(wrap_id(wrap), &tr(wrap_menu_key(wrap)), "", ItemKind::Radio);
    }
    view.append_separator();
    let line_numbers = Menu::builder().build();
    for (i, v) in LineNumbers::ALL.iter().enumerate() {
        line_numbers.append(
            ID_LINE_NUMBERS_BASE + i as i32,
            &tr(line_numbers_menu_key(*v)),
            "",
            ItemKind::Radio,
        );
    }
    view.append_submenu(line_numbers, &tr("menu.line_numbers"), "");
    view.append(ID_VIEW_RULER, &tr("menu.view_ruler"), "", ItemKind::Check);
    // 不可視文字の記号 (改行・EOF・空白とタブ)
    let marks = Menu::builder().build();
    for (id, key) in [
        (ID_VIEW_EOL, "eol"),
        (ID_VIEW_EOF, "eof"),
        (ID_VIEW_WHITESPACE, "whitespace"),
    ] {
        marks.append(
            id,
            &tr(&format!("menu.marks_{key}")),
            &tr(&format!("menu.help_text.marks_{key}")),
            ItemKind::Check,
        );
    }
    view.append_submenu(marks, &tr("menu.marks"), "");
    view.append(
        ID_VIEW_CHANGES,
        &tr("menu.view_changes"),
        "",
        ItemKind::Check,
    );
    view.append(
        ID_CLEAR_CHANGES,
        &tr("menu.clear_changes"),
        &tr("menu.help_text.clear_changes"),
        ItemKind::Normal,
    );
    view.append(
        ID_CLEAR_SAVED,
        &tr("menu.clear_saved"),
        &tr("menu.help_text.clear_saved"),
        ItemKind::Normal,
    );
    view.append_separator();
    view.append(
        ID_VIEW_TOOLBAR,
        &tr("menu.view_toolbar"),
        &tr("menu.help_text.view_toolbar"),
        ItemKind::Check,
    );
    view.append_separator();
    view.append(
        ID_VIEW_OUTLINE,
        &tr("menu.view_outline"),
        "",
        ItemKind::Check,
    );
    view.append(
        ID_VIEW_PREVIEW,
        &tr("menu.view_preview"),
        "",
        ItemKind::Check,
    );
    view.append(
        ID_VIEW_CONSOLE,
        &tr("menu.view_console"),
        &tr("menu.help_text.view_console"),
        ItemKind::Check,
    );
    let actions = actions_menu(None);
    let help = Menu::builder()
        .append_item(
            ID_CHECK_UPDATE,
            &tr("menu.check_update"),
            &tr("menu.help_text.check_update"),
        )
        .append_separator()
        .append_item(ID_ABOUT, &tr("menu.about"), &tr("menu.help_text.about"))
        .build();
    let mut bar = MenuBar::builder()
        .append(file, &tr("menu.file"))
        .append(edit, &tr("menu.edit"))
        .append(search, &tr("menu.search"))
        .append(view, &tr("menu.view"))
        .append(actions, &tr("menu.actions"));
    // 「設定」は macOS ではアプリメニューへ移される (ID_PREFERENCES)。それしか無い「ツール」は空のまま
    // 残ってしまうので作らず、項目は移される元としてヘルプに置いておく (ヘルプには表示されない)
    if cfg!(target_os = "macos") {
        help.append(
            ID_PREFERENCES,
            &tr("menu.preferences"),
            &tr("menu.help_text.preferences"),
            ItemKind::Normal,
        );
    } else {
        let tools = Menu::builder()
            .append_item(
                ID_PREFERENCES,
                &tr("menu.preferences"),
                &tr("menu.help_text.preferences"),
            )
            .build();
        bar = bar.append(tools, &tr("menu.tools"));
    }
    let bar = bar.append(help, &tr("menu.help")).build();
    frame.set_menu_bar(bar);
    update_dynamic_menus(win);
}

fn wrap_id(wrap: Wrap) -> i32 {
    ID_WRAP_BASE + Wrap::ALL.iter().position(|w| *w == wrap).unwrap_or(0) as i32
}

fn wrap_menu_key(wrap: Wrap) -> &'static str {
    match wrap {
        Wrap::None => "menu.wrap_none",
        Wrap::Window => "menu.wrap_window",
        Wrap::Column => "menu.wrap_column",
    }
}

fn line_numbers_menu_key(value: LineNumbers) -> &'static str {
    match value {
        LineNumbers::None => "menu.line_numbers_none",
        LineNumbers::Left => "menu.line_numbers_left",
        LineNumbers::Right => "menu.line_numbers_right",
        LineNumbers::Both => "menu.line_numbers_both",
    }
}

/// 「アクション」メニューの中身 (選択中のタブの種別で変わる)。一覧は `actions.rs`
fn actions_menu(filetype: Option<FileType>) -> Menu {
    let menu = Menu::builder().build();
    let actions = filetype.map(Action::for_filetype).unwrap_or(&[]);
    if actions.is_empty() {
        menu.append(ID_NO_ACTIONS, &tr("menu.no_actions"), "", ItemKind::Normal);
        menu.enable_item(ID_NO_ACTIONS, false);
        return menu;
    }
    for action in actions {
        if action.separator_before() {
            menu.append_separator();
        }
        menu.append(
            action.id(),
            &tr(&action.menu_key()),
            &tr(&action.tip_key()),
            ItemKind::Normal,
        );
    }
    menu
}

/// 表示メニューのチェック状態とアクションメニューを選択中のタブと設定に合わせる
fn update_dynamic_menus(win: &WindowRef) {
    let Ok(w) = win.try_borrow() else {
        return;
    };
    let Some(bar) = w.frame.get_menu_bar() else {
        return;
    };
    let tab = w.current_tab();
    let filetype = tab.as_ref().map(|t| t.filetype());
    // タブが 1 つだけのウィンドウで「新しいウィンドウへ移動」しても同じ状態のウィンドウができるだけ
    bar.enable_item(ID_MOVE_TAB, w.tabs.len() > 1);
    // プレビューウィンドウは保存済みのファイルを読むので、無題のタブでは使えない
    let has_path = tab
        .as_ref()
        .map(|t| t.doc.borrow().path.is_some())
        .unwrap_or(false);
    bar.enable_item(ID_OPEN_VIEWER, has_path);
    // 図のタブ (.tbdg) では、テキストのエディタ用の項目は使えないので選べなくする: 検索・置換・行の移動、
    // 折り返し・行番号・ルーラー・記号の表示・編集行の強調、文字コードを指定した開き直し
    let text_editor = !tab.as_ref().is_some_and(|t| t.is_diagram());
    for id in [
        ID_FIND,
        ID_FIND_NEXT,
        ID_FIND_PREV,
        ID_REPLACE,
        ID_GOTO_LINE,
        ID_VIEW_RULER,
        ID_VIEW_EOL,
        ID_VIEW_EOF,
        ID_VIEW_WHITESPACE,
        ID_VIEW_CHANGES,
    ] {
        bar.enable_item(id, text_editor);
    }
    for i in 0..Wrap::ALL.len() {
        bar.enable_item(ID_WRAP_BASE + i as i32, text_editor);
    }
    for i in 0..LineNumbers::ALL.len() {
        bar.enable_item(ID_LINE_NUMBERS_BASE + i as i32, text_editor);
    }
    // 「文字コードを指定して開き直す」は保存済みのテキストのファイルだけ (図は常に UTF-8)
    for i in 0..Encoding::all().len().min(ENC_MAX as usize) {
        bar.enable_item(ID_ENC_REOPEN_BASE + i as i32, has_path && text_editor);
    }
    if let Some(view) = bar.get_menu(MENU_VIEW) {
        // エディタの項目は、今のタブの種別で有効な値 (全体の設定 + 種別ごとの上書き) を見せる
        let s = match &tab {
            Some(tab) => settings::get().for_filetype(tab.filetype()),
            None => settings::get(),
        };
        view.check_item(wrap_id(s.editor.wrap), true);
        if let Some(i) = LineNumbers::ALL
            .iter()
            .position(|v| *v == s.editor.line_numbers)
        {
            view.check_item(ID_LINE_NUMBERS_BASE + i as i32, true);
        }
        view.check_item(ID_VIEW_RULER, s.editor.show_ruler);
        view.check_item(ID_VIEW_EOL, s.editor.show_eol);
        view.check_item(ID_VIEW_EOF, s.editor.show_eof);
        view.check_item(ID_VIEW_WHITESPACE, s.editor.show_whitespace);
        view.check_item(ID_VIEW_TOOLBAR, s.general.show_toolbar);
        view.check_item(ID_VIEW_CHANGES, s.editor.highlight_changes);
        let can_clear = tab.is_some() && text_editor && s.editor.highlight_changes;
        view.enable_item(ID_CLEAR_CHANGES, can_clear);
        view.enable_item(ID_CLEAR_SAVED, can_clear);
        let (outline, preview, console) = tab
            .as_ref()
            .map(|t| (t.outline_shown(), t.preview_shown(), t.console_shown()))
            .unwrap_or((false, false, false));
        view.check_item(ID_VIEW_OUTLINE, outline);
        view.check_item(ID_VIEW_PREVIEW, preview);
        view.check_item(ID_VIEW_CONSOLE, console);
        view.enable_item(
            ID_VIEW_CONSOLE,
            filetype.map(|f| f.has_console()).unwrap_or(false),
        );
        view.enable_item(
            ID_VIEW_OUTLINE,
            filetype.map(|f| f.has_outline()).unwrap_or(false),
        );
        view.enable_item(
            ID_VIEW_PREVIEW,
            filetype.map(|f| f.has_preview()).unwrap_or(false),
        );
    }
    bar.replace(MENU_ACTIONS, actions_menu(filetype), &tr("menu.actions"));
}

/// 編集メニューの有効 / 無効を選択中のタブのフォーカスに合わせる
fn update_edit_menu(win: &WindowRef) {
    let Ok(w) = win.try_borrow() else {
        return;
    };
    let Some(bar) = w.frame.get_menu_bar() else {
        return;
    };
    if let Some(edit) = bar.get_menu(MENU_EDIT) {
        let tab = w.current_tab();
        let target = tab.as_ref().map(|t| t.edit_target());
        editmenu::update_enabled(&edit, target.as_ref());
        // 改行コードの印を今の文書に合わせる (開き直し・Undo・保存ダイアログでも変わるので、開くたびに見る)
        // 改行コードとタブの変換はテキストの文書だけ (図には無い)
        let text_tab = tab.as_ref().filter(|t| !t.is_diagram());
        let current = text_tab.map(|t| t.line_ending());
        for (i, eol) in LineEnding::ALL.iter().enumerate() {
            let id = ID_EOL_BASE + i as i32;
            bar.enable_item(id, text_tab.is_some());
            bar.check_item(id, current == Some(*eol));
        }
        bar.enable_item(ID_TABS_TO_SPACES, text_tab.is_some());
        bar.enable_item(ID_SPACES_TO_TABS, text_tab.is_some());
    }
}

/// 図エディタ (WebView) にフォーカスがあるときに押されたショートカット。WebView の中のキーはフレームの
/// アクセラレータに届かないので、ページが知らせてきた組み合わせをメニューの処理へ回す
fn handle_key(win: &WindowRef, key: &str) {
    let id = match key {
        "ctrl+s" => ID_SAVE,
        "ctrl+shift+s" => ID_SAVE_AS,
        "ctrl+n" => ID_NEW,
        "ctrl+shift+n" => ID_NEW_WINDOW,
        "ctrl+o" => ID_OPEN,
        "ctrl+w" => ID_CLOSE_TAB,
        "ctrl+tab" | "ctrl+shift+tab" => {
            // 次 / 前のタブへ (端では反対の端へ回る)
            let (count, selected) = {
                let w = win.borrow();
                (w.tabs.len(), w.host.tabbar.selected())
            };
            if let (true, Some(i)) = (count > 1, selected) {
                let next = if key == "ctrl+tab" {
                    (i + 1) % count
                } else {
                    (i + count - 1) % count
                };
                select_tab(win, next);
            }
            return;
        }
        _ => return,
    };
    handle_menu(win, id);
}

/// 「指定行へ移動」のダイアログ
fn goto_line_dialog(win: &WindowRef, tab: &Tab) {
    if tab.is_diagram() {
        return;
    }
    let frame = win.borrow().frame;
    let last = tab.stc.get_line_count().max(1);
    let current = tab.stc.get_current_line() + 1;
    let dialog = TextEntryDialog::builder(
        &frame,
        &tr_args("find.goto_prompt", &[("max", &last.to_string())]),
        &tr("find.goto_title"),
    )
    .with_default_value(&current.to_string())
    .build();
    if dialog.show_modal() == ID_OK {
        if let Some(line) = dialog
            .get_value()
            .and_then(|v| v.trim().parse::<i32>().ok())
        {
            tab.go_to_line(line);
        }
    }
}

fn handle_menu(win: &WindowRef, id: i32) {
    // 選択中のタブ。ここで取り出しておき、各処理の中では win を借りたままにしない
    // (タブの追加・削除は win.borrow_mut() するので、借りたままだと二重借用になる)
    let current = win.borrow().current_tab();
    match id {
        ID_NEW => {
            let ft = default_filetype(&settings::get());
            new_tab(win, ft, None);
        }
        ID_OPEN => open_dialog(win),
        ID_SAVE | ID_SAVE_AS => {
            if let Some(tab) = current {
                let mode = if id == ID_SAVE_AS {
                    SaveMode::SaveAs
                } else {
                    SaveMode::Save
                };
                save_tab(win, &tab, mode);
            }
        }
        id if (ID_EOL_BASE..ID_EOL_BASE + LineEnding::ALL.len() as i32).contains(&id) => {
            if let Some(tab) = current {
                let eol = LineEnding::ALL[(id - ID_EOL_BASE) as usize];
                tab.convert_line_endings(eol);
                let frame = win.borrow().frame;
                status(
                    &frame,
                    &tr_args(
                        "status.line_ending_changed",
                        &[("eol", &tr(eol.label_key()))],
                    ),
                );
            }
            // wx が選んだ項目の印を反転させているので、今の改行コードに合わせ直す
            update_edit_menu(win);
        }
        ID_TABS_TO_SPACES | ID_SPACES_TO_TABS => {
            if let Some(tab) = current {
                let to_spaces = id == ID_TABS_TO_SPACES;
                let key = match (tab.convert_tabs(to_spaces), to_spaces) {
                    (false, _) => "status.tabs_nothing",
                    (true, true) => "status.tabs_to_spaces",
                    (true, false) => "status.spaces_to_tabs",
                };
                let frame = win.borrow().frame;
                status(&frame, &tr(key));
            }
        }
        ID_CLOSE_TAB => {
            if let Some(tab) = current {
                close_tab(win, &tab);
            }
        }
        ID_NEW_WINDOW => {
            create();
        }
        ID_MOVE_TAB => {
            if let Some(tab) = current {
                detach_tab(win, &tab, None);
            }
        }
        ID_CLOSE_OTHERS | ID_CLOSE_ALL => {
            let (current, tabs) = {
                let w = win.borrow();
                (w.current_tab(), w.tabs.clone())
            };
            for tab in tabs {
                let is_current = current
                    .as_ref()
                    .map(|c| c.key() == tab.key())
                    .unwrap_or(false);
                if id == ID_CLOSE_OTHERS && is_current {
                    continue;
                }
                if !close_tab(win, &tab) {
                    break;
                }
            }
        }
        ID_RELOAD => {
            if let Some(tab) = current {
                reload_tab(win, &tab);
            }
        }
        ID_OPEN_FOLDER => {
            if let Some(tab) = current {
                let path = tab.doc.borrow().path.clone();
                if let Some(path) = path {
                    reveal_in_file_manager(&path);
                }
            }
        }
        ID_COPY_PATH => {
            if let Some(tab) = current {
                let path = tab.doc.borrow().path.clone();
                if let Some(path) = path {
                    copy_to_clipboard(&path.display().to_string());
                }
            }
        }
        ID_VIEW_OUTLINE | ID_VIEW_PREVIEW | ID_VIEW_CONSOLE => {
            if let Some(tab) = current {
                match id {
                    ID_VIEW_OUTLINE => tab.show_outline(!tab.outline_shown()),
                    ID_VIEW_PREVIEW => tab.show_preview(!tab.preview_shown()),
                    _ => tab.show_console(!tab.console_shown()),
                }
            }
            update_dynamic_menus(win);
        }
        ID_VIEW_RULER => change_editor(win, |e| e.show_ruler = !e.show_ruler),
        ID_VIEW_EOL => change_editor(win, |e| e.show_eol = !e.show_eol),
        ID_VIEW_EOF => change_editor(win, |e| e.show_eof = !e.show_eof),
        ID_VIEW_WHITESPACE => change_editor(win, |e| e.show_whitespace = !e.show_whitespace),
        ID_VIEW_TOOLBAR => {
            change_settings(win, |s| s.general.show_toolbar = !s.general.show_toolbar)
        }
        ID_VIEW_CHANGES => change_editor(win, |e| e.highlight_changes = !e.highlight_changes),
        ID_CLEAR_CHANGES | ID_CLEAR_SAVED => {
            if let Some(tab) = current {
                tab.clear_change_marks(id == ID_CLEAR_SAVED);
            }
        }
        ID_FIND | ID_REPLACE => {
            if let Some(tab) = current {
                tab.show_find(id == ID_REPLACE);
            }
        }
        ID_FIND_NEXT | ID_FIND_PREV => {
            if let Some(tab) = current {
                tab.find_next(id == ID_FIND_NEXT);
            }
        }
        ID_GOTO_LINE => {
            if let Some(tab) = current {
                goto_line_dialog(win, &tab);
            }
        }
        ID_OPEN_VIEWER => {
            if let Some(tab) = current {
                let path = tab.doc.borrow().path.clone();
                if let Some(path) = path {
                    crate::viewer::open_one(&path);
                }
            }
        }
        ID_PREFERENCES => open_settings(win),
        ID_ABOUT => show_about(&win.borrow().frame),
        ID_CHECK_UPDATE => update_dialog::check_now(win),
        // macOS の「終了」はアプリの終了: プレビューウィンドウも閉じる
        ID_EXIT if cfg!(target_os = "macos") => quit_app(),
        ID_EXIT => quit(),
        ID_SESSION_RESTORE => restore_previous_session(win),
        ID_SESSION_LIST => show_sessions(win),
        ID_SESSION_SAVE => save_session_as(win),
        id if (ID_NEW_TYPE_BASE..ID_NEW_TYPE_BASE + FileType::ALL.len() as i32).contains(&id) => {
            let ft = FileType::ALL[(id - ID_NEW_TYPE_BASE) as usize];
            new_tab(win, ft, None);
        }
        id if (ID_ENC_REOPEN_BASE..ID_ENC_REOPEN_BASE + ENC_MAX).contains(&id) => {
            let encoding = Encoding::all()
                .get((id - ID_ENC_REOPEN_BASE) as usize)
                .copied();
            if let (Some(tab), Some(encoding)) = (current, encoding) {
                reopen_with_encoding(win, &tab, encoding);
            }
        }
        id if (ID_WRAP_BASE..ID_WRAP_BASE + Wrap::ALL.len() as i32).contains(&id) => {
            let wrap = Wrap::ALL[(id - ID_WRAP_BASE) as usize];
            change_editor(win, |e| e.wrap = wrap);
        }
        id if (ID_LINE_NUMBERS_BASE..ID_LINE_NUMBERS_BASE + LineNumbers::ALL.len() as i32)
            .contains(&id) =>
        {
            let value = LineNumbers::ALL[(id - ID_LINE_NUMBERS_BASE) as usize];
            change_editor(win, |e| e.line_numbers = value);
        }
        id if EditItem::from_id(id).is_some() => {
            // 編集 (メニューバーとエディタの右クリックメニューの両方からここに来る)
            if let (Some(item), Some(tab)) = (EditItem::from_id(id), current) {
                item.apply(&tab.edit_target());
            }
        }
        id => {
            // アクション (メニューの「アクション」とアクションバーの両方からここに来る)
            if let (Some(action), Some(tab)) = (Action::from_id(id), current) {
                if !Action::for_filetype(tab.filetype()).contains(&action) {
                    return;
                }
                match action {
                    Action::Export => export(win),
                    _ => tab.apply_action(action),
                }
            }
        }
    }
}

/// タブの右クリック: 選択中 (右クリックで選ばれた) タブに対するコンテキストメニューを出す
fn show_tab_context_menu(win: &WindowRef) {
    let (Some(tab), tabbar, tab_count) = ({
        let w = win.borrow();
        (w.current_tab(), w.host.tabbar.clone(), w.tabs.len())
    }) else {
        return;
    };
    let has_path = tab.doc.borrow().path.is_some();
    let mut menu = Menu::builder().build();
    menu.append(ID_CLOSE_TAB, &tr("tabmenu.close"), "", ItemKind::Normal);
    menu.append(
        ID_CLOSE_OTHERS,
        &tr("tabmenu.close_others"),
        "",
        ItemKind::Normal,
    );
    menu.append(ID_CLOSE_ALL, &tr("tabmenu.close_all"), "", ItemKind::Normal);
    menu.append_separator();
    menu.append(ID_SAVE, &tr("tabmenu.save"), "", ItemKind::Normal);
    menu.append(ID_SAVE_AS, &tr("tabmenu.save_as"), "", ItemKind::Normal);
    menu.append(ID_RELOAD, &tr("tabmenu.reload"), "", ItemKind::Normal);
    menu.enable_item(ID_RELOAD, has_path);
    menu.append_separator();
    menu.append(
        ID_MOVE_TAB,
        &tr("tabmenu.move_to_window"),
        "",
        ItemKind::Normal,
    );
    menu.enable_item(ID_MOVE_TAB, tab_count > 1);
    menu.append_separator();
    menu.append(
        ID_OPEN_FOLDER,
        &tr("tabmenu.open_folder"),
        "",
        ItemKind::Normal,
    );
    menu.enable_item(ID_OPEN_FOLDER, has_path);
    menu.append(ID_COPY_PATH, &tr("tabmenu.copy_path"), "", ItemKind::Normal);
    menu.enable_item(ID_COPY_PATH, has_path);
    // 位置 None = マウスの現在位置。選ばれた項目は frame.on_menu に届く
    tabbar.window().popup_menu(&mut menu, None);
}

/// ディスクから読み直す (未保存の変更があれば確認する)
fn reload_tab(win: &WindowRef, tab: &Tab) {
    let frame = win.borrow().frame;
    let name = tab.doc.borrow().title();
    if tab.doc.borrow().path.is_none() {
        return;
    }
    if tab.is_modified()
        && !dialogs::confirm(
            &frame,
            &tr_args("dialog.reload_confirm", &[("name", &name)]),
        )
    {
        return;
    }
    reload_from_disk(&frame, tab);
}

/// 文字コードを指定して読み直す (未保存の変更があれば確認する)
fn reopen_with_encoding(win: &WindowRef, tab: &Tab, encoding: Encoding) {
    let frame = win.borrow().frame;
    // 図 (.tbdg) は常に UTF-8 で読む
    if tab.doc.borrow().path.is_none() || tab.is_diagram() {
        return;
    }
    if tab.is_modified() {
        let name = tab.doc.borrow().title();
        if !dialogs::confirm(
            &frame,
            &tr_args("dialog.reload_confirm", &[("name", &name)]),
        ) {
            return;
        }
    }
    let previous = tab.doc.borrow().forced_encoding;
    tab.doc.borrow_mut().forced_encoding = Some(encoding);
    if !reload_from_disk(&frame, tab) {
        tab.doc.borrow_mut().forced_encoding = previous;
    }
    update_dynamic_menus(win);
}

/// ディスクから読み直してエディタに入れる (確認はしない)。読めたら true
fn reload_from_disk(frame: &Frame, tab: &Tab) -> bool {
    let Some(path) = tab.doc.borrow().path.clone() else {
        return false;
    };
    let settings = settings::get();
    let options = tab.doc.borrow().reload_options(&settings);
    let name = tab.doc.borrow().title();
    let Some(loaded) = load_with_checks(frame, &path, options, &settings) else {
        return false;
    };
    tab.doc.borrow_mut().apply_reloaded(&loaded);
    tab.set_text(&loaded.text);
    tab.update_status();
    status(frame, &tr_args("status.reloaded", &[("name", &name)]));
    after_load_notices(frame, tab, &loaded);
    true
}

/// ファイルを読む前後の確認をまとめて行う: 大きすぎれば断り、大きければ聞き、別スレッドで読み、
/// バイナリらしければ聞く。開かない (開けない) なら None (ダイアログは出し済み)
fn load_with_checks(
    frame: &Frame,
    path: &Path,
    options: DecodeOptions,
    settings: &Settings,
) -> Option<document::Loaded> {
    let display = path.display().to_string();
    let open_error = |e: &dyn std::fmt::Display| {
        dialogs::error(
            frame,
            &tr_args(
                "dialog.open_error",
                &[("path", &display), ("error", &e.to_string())],
            ),
        );
    };
    let size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => {
            open_error(&e);
            return None;
        }
    };
    if settings
        .files
        .max_file_bytes()
        .is_some_and(|max| size > max)
    {
        dialogs::error(
            frame,
            &tr_args(
                "dialog.too_large",
                &[
                    ("path", &display),
                    ("size", &(size / MB).to_string()),
                    ("max", &settings.files.max_file_mb.to_string()),
                ],
            ),
        );
        return None;
    }
    if settings
        .files
        .large_file_bytes()
        .is_some_and(|large| size > large)
        && !dialogs::confirm(
            frame,
            &tr_args(
                "dialog.large_file",
                &[("path", &display), ("size", &(size / MB).to_string())],
            ),
        )
    {
        return None;
    }
    let owned = path.to_path_buf();
    let outcome = background::run(
        frame,
        &tr_args("dialog.busy_open", &[("path", &display)]),
        &tr("dialog.busy_note"),
        move || document::load(&owned, options),
    );
    let loaded = match outcome {
        Outcome::Done(Ok(loaded)) => loaded,
        Outcome::Done(Err(e)) => {
            open_error(&e);
            return None;
        }
        Outcome::Abandoned(_) => {
            status(
                frame,
                &tr_args("status.open_abandoned", &[("path", &display)]),
            );
            return None;
        }
    };
    if loaded.binary
        && !dialogs::confirm(frame, &tr_args("dialog.binary_file", &[("path", &display)]))
    {
        return None;
    }
    Some(loaded)
}

/// 開いた (読み直した) 後の知らせ: 置き換え文字が入った・大きなファイルとして開いた
fn after_load_notices(frame: &Frame, tab: &Tab, loaded: &document::Loaded) {
    let name = tab.doc.borrow().title();
    if tab.is_large() {
        status(frame, &tr_args("status.large_mode", &[("name", &name)]));
    } else if loaded.lossy {
        status(
            frame,
            &tr_args(
                "status.lossy_decoded",
                &[("name", &name), ("encoding", &loaded.doc.encoding.label())],
            ),
        );
    }
}

/// OS のファイルマネージャでフォルダを開く
pub fn open_in_file_manager(dir: &Path) {
    use std::process::Command;
    let program = if cfg!(target_os = "windows") {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = Command::new(program).arg(dir).spawn() {
        eprintln!("Typball: could not open file manager: {e}");
    }
}

/// OS のファイルマネージャでファイルの場所を開く
pub fn reveal_in_file_manager(path: &Path) {
    use std::process::Command;
    let result = if cfg!(target_os = "windows") {
        Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else {
        let dir = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn()
    };
    if let Err(e) = result {
        eprintln!("Typball: could not open file manager: {e}");
    }
}

fn copy_to_clipboard(text: &str) {
    let clipboard = Clipboard::get();
    if clipboard.open() {
        let mut data = TextDataObject::new(text);
        clipboard.set_data(&mut data);
        clipboard.close();
    }
}

/// タブが切り替わった: タイトル・ステータスバー・メニューを合わせ、外部変更を確認する
fn on_tab_changed(win: &WindowRef) {
    let tab = win.borrow().current_tab();
    if let Some(tab) = tab {
        tab.update_title();
        tab.update_status();
        tab.focus_editor();
    }
    update_dynamic_menus(win);
    check_external_changes(win);
}

fn status(frame: &Frame, text: &str) {
    frame.set_status_text(text, 0);
}

// ---------------------------------------------------------------------------
// タブ操作
// ---------------------------------------------------------------------------

/// 新しいタブを開く。`text` が無ければ種別の既定テキスト
pub fn new_tab(win: &WindowRef, filetype: FileType, text: Option<&str>) -> Tab {
    let doc = Document::untitled(filetype, next_untitled_number());
    // 形式ごとの雛形 (設定 [filetypes.*] template、無ければ言語ごとの既定)。改行は設定の
    // 「新規文書の改行コード」にそろえる (雛形そのものは LF で書かれている)
    let settings = settings::get();
    let default_text = settings
        .files
        .line_ending()
        .convert(&filetype.template(&settings));
    add_tab(win, doc, text.unwrap_or(&default_text), false, None)
}

fn add_tab(
    win: &WindowRef,
    doc: Document,
    text: &str,
    modified: bool,
    index: Option<usize>,
) -> Tab {
    let host = win.borrow().host.clone();
    crate::startlog::mark("tab: start");
    let tab = Tab::new(&host, doc, text, modified, index);
    crate::startlog::mark("tab: created");
    {
        let mut w = win.borrow_mut();
        let index = index.unwrap_or(w.tabs.len()).min(w.tabs.len());
        w.tabs.insert(index, tab.clone());
        w.show_page(index);
    }
    on_tab_changed(win);
    crate::startlog::mark("tab: selected");
    tab
}

/// タブバーで選ぶ (ページも切り替える)
fn select_tab(win: &WindowRef, index: usize) {
    {
        let w = win.borrow();
        w.host.tabbar.select(index);
        w.show_page(index);
    }
    on_tab_changed(win);
}

/// ドラッグで並べ替えられた (タブバー側の並びは変更済み): `tabs` も同じ並びにする
fn reorder_tab(win: &WindowRef, from: usize, to: usize) {
    let mut w = win.borrow_mut();
    if from >= w.tabs.len() || to >= w.tabs.len() {
        return;
    }
    let tab = w.tabs.remove(from);
    w.tabs.insert(to, tab);
}

/// 無題・未変更・空のタブ (開く操作で置き換えてよいタブ)
fn is_blank(tab: &Tab) -> bool {
    tab.doc.borrow().path.is_none() && !tab.is_modified() && tab.text().is_empty()
}

/// ファイルを開く (既に開いていればそのタブへ)
pub fn open_file(win: &WindowRef, path: &Path) -> Option<Tab> {
    let existing = win.borrow().tab_for_path(path);
    if let Some(tab) = existing {
        if let Some(i) = tab.index() {
            select_tab(win, i);
        }
        return Some(tab);
    }
    let frame = win.borrow().frame;
    let settings = settings::get();
    let loaded = load_with_checks(&frame, path, document::decode_options(&settings), &settings)?;
    let blank = win.borrow().current_tab().filter(is_blank);
    let tab = add_tab(win, loaded.doc.clone(), &loaded.text, false, None);
    if let Some(blank) = blank {
        remove_tab(win, &blank);
    }
    after_load_notices(&frame, &tab, &loaded);
    Some(tab)
}

/// 前回落ちたときのスナップショットを「未保存の変更あり」のタブとして開く
fn add_recovered_tab(win: &WindowRef, item: backup::Recovered) -> Tab {
    let filetype = FileType::from_extension(&item.meta.filetype);
    let mut doc = match item.meta.path.as_deref().map(PathBuf::from) {
        Some(path) => {
            let mut doc = Document::untitled(filetype, 0);
            doc.set_path(path);
            // ディスクの (古い) 内容は確認済みの扱い: 読み直すか聞かない
            doc.acknowledge_external();
            doc
        }
        None => Document::untitled(filetype, next_untitled_number()),
    };
    if let Some(encoding) = Encoding::parse(&item.meta.encoding) {
        doc.encoding = encoding;
    }
    let blank = win.borrow().current_tab().filter(is_blank);
    let tab = add_tab(win, doc, &item.text, true, None);
    tab.set_backup_dirty();
    if let Some(blank) = blank {
        remove_tab(win, &blank);
    }
    tab
}

pub fn open_files(win: &WindowRef, paths: &[PathBuf]) {
    for path in paths {
        open_file(win, path);
    }
}

/// ドロップされたファイルを開く (フォルダは無視)。開いたら true
fn drop_files(win: &WindowRef, files: Vec<String>) -> bool {
    let paths: Vec<PathBuf> = files
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    if paths.is_empty() {
        return false;
    }
    open_files(win, &paths);
    win.borrow().frame.raise();
    true
}

fn open_dialog(win: &WindowRef) {
    let frame = win.borrow().frame;
    let dialog = FileDialog::builder(&frame)
        .with_message(&tr("dialog.open_title"))
        .with_wildcard(&FileType::open_wildcard())
        .with_style(
            FileDialogStyle::Open | FileDialogStyle::FileMustExist | FileDialogStyle::Multiple,
        )
        .build();
    if dialog.show_modal() != ID_OK {
        return;
    }
    let paths: Vec<PathBuf> = dialog.get_paths().into_iter().map(PathBuf::from).collect();
    open_files(win, &paths);
}

/// 保存のしかた
#[derive(Debug, Clone, Copy)]
enum SaveMode {
    /// 上書き保存 (無題なら保存先を聞く)
    Save,
    /// 名前を付けて保存 (保存先と文字コードを聞く)
    SaveAs,
}

/// 生きている間、タイマーの外部変更チェックとスナップショットを休ませる。保存の確認ダイアログの
/// モーダルループからもタイマーは来るので、休ませないと「読み直しますか?」が上に重なる
struct ChecksPaused {
    win: WindowRef,
    previous: bool,
}

fn pause_checks(win: &WindowRef) -> ChecksPaused {
    // 借用できなければ休ませずに進む (保存そのものを止めない)
    let previous = match win.try_borrow_mut() {
        Ok(mut w) => std::mem::replace(&mut w.checking, true),
        Err(_) => false,
    };
    ChecksPaused {
        win: win.clone(),
        previous,
    }
}

impl Drop for ChecksPaused {
    fn drop(&mut self) {
        if let Ok(mut w) = self.win.try_borrow_mut() {
            w.checking = self.previous;
        }
    }
}

/// 保存する。保存できたら true
///
/// 「行き先 (パスと文字コード) を決める → バイト列にする → 書く」の順に進み、文書 (`tab.doc`) は
/// 書き込みが成功してから `finish_save` で変える。途中でやめたり失敗したりしても、文書のパス・
/// 文字コード・未保存の印は元のまま残る。
///
/// 書き込みは別スレッドで行い (`background::run`)、長引けば進捗ダイアログを出す。ユーザーが
/// 待つのをやめたら `pending_save` に受け口を残し、`poll_pending_saves` が後で結果を拾う。
fn save_tab(win: &WindowRef, tab: &Tab, mode: SaveMode) -> bool {
    // 図形の文字を入力している途中: まだ図に入っていないので、確定させてから保存し直す
    // (確定の知らせはすぐ来る。来なくても少し待てば保存に進む)
    let retry = {
        let (win, tab) = (win.clone(), tab.clone());
        move || {
            save_tab(&win, &tab, mode);
        }
    };
    if tab.commit_then(retry) {
        return false;
    }
    let frame = win.borrow().frame;
    let name = tab.doc.borrow().title();
    if tab.pending_save().borrow().is_some() {
        status(&frame, &tr_args("status.save_pending", &[("path", &name)]));
        return false;
    }
    let _paused = pause_checks(win);
    let current = tab.doc.borrow().path.clone();
    // 上書き保存は今の保存先・文字コード・改行のまま。無題と「名前を付けて保存」はダイアログで聞く
    let (path, encoding, mut line_ending) = match (mode, current.clone()) {
        (SaveMode::Save, Some(path)) => (path, tab.doc.borrow().encoding, None),
        _ => match ask_save_target(&frame, tab) {
            Some(chosen) => chosen,
            None => return false,
        },
    };
    // 読み込みで置き換え文字が入った文書: 保存すると元のバイト列が失われることを一度は断る
    let lossy = tab.doc.borrow().lossy;
    if lossy && !dialogs::confirm(&frame, &tr_args("dialog.save_lossy", &[("name", &name)])) {
        return false;
    }
    // 開いた後に別のプログラムが書き換えたファイル: タイマーの確認 (2 秒おき) より先に保存が来ると
    // 黙って上書きしてしまうので、ここでも確かめる
    let same_file = current.as_deref() == Some(path.as_path());
    let overwritten = same_file && tab.doc.borrow().overwritten_externally();
    if overwritten
        && !dialogs::confirm(
            &frame,
            &tr_args("dialog.overwrite_external", &[("name", &name)]),
        )
    {
        return false;
    }
    let text = tab.text();
    let Some((bytes, encoding)) = encode_for_save(&frame, tab, &name, &text, encoding) else {
        return false;
    };
    // 改行コードを変えて保存する: そろえたテキストを書く。文書の改行は書けた後に finish_save でそろえる。
    // 表せない文字の確認は文書のテキストで済ませてある (位置がエディタと合う。改行はどの文字コードでも表せる)
    let bytes = match line_ending {
        Some(eol) => match fileio::encode(&eol.convert(&text), encoding) {
            Ok(converted) => converted,
            Err(_) => {
                line_ending = None;
                bytes
            }
        },
        None => bytes,
    };
    let hash = editor::hash_of(&text);
    drop(text);
    let target = SaveTarget {
        path,
        encoding,
        line_ending,
    };
    let display = target.path.display().to_string();
    let dest = target.path.clone();
    // 設定はスレッドローカルなので、書き込みのスレッドに渡す前に読んでおく
    let atomic = settings::get().files.save_method.atomic();
    // 注意書きは保存のしかたで変える: 入れ替えなら途中で止まっても元は残る、直接書き込みなら残らない
    let note = format!(
        "{}\n{}",
        tr("dialog.busy_note"),
        tr(if atomic {
            "dialog.busy_note_atomic"
        } else {
            "dialog.busy_note_direct"
        })
    );
    let outcome = background::run(
        &frame,
        &tr_args("dialog.busy_save", &[("path", &display)]),
        &note,
        move || fileio::write_with(&dest, &bytes, atomic),
    );
    match outcome {
        Outcome::Done(Ok(())) => {
            finish_save(win, tab, &target);
            true
        }
        Outcome::Done(Err(e)) => {
            save_error(&frame, &display, &e);
            false
        }
        Outcome::Abandoned(receiver) => {
            *tab.pending_save().borrow_mut() = Some(PendingSave {
                receiver,
                hash,
                target,
            });
            status(
                &frame,
                &tr_args("status.save_abandoned", &[("path", &display)]),
            );
            false
        }
    }
}

/// 保存先・文字コード・改行コードを聞く (無題の文書と「名前を付けて保存」)。保存ダイアログの中に
/// 文字コードと改行コードの選択リストがあり、最初は今のものが選ばれている。改行コードは今と違うものを
/// 選んだときだけ Some (選び直さなければ、混ざった改行もそのまま書く)。拡張子が無ければ文書の種別のものを付ける
fn ask_save_target(frame: &Frame, tab: &Tab) -> Option<(PathBuf, Encoding, Option<LineEnding>)> {
    let (name, dir, filetype, current) = {
        let doc = tab.doc.borrow();
        let dir = doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|d| d.display().to_string());
        (doc.title(), dir, doc.filetype, doc.encoding)
    };
    if tab.is_diagram() {
        // 図は SVG なので文字コードは UTF-8 のまま、改行もそのまま。保存先だけ聞く
        let mut builder = FileDialog::builder(frame)
            .with_message(&tr("dialog.save_title"))
            .with_default_file(&name)
            .with_wildcard(&filetype.save_wildcard())
            .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
        if let Some(dir) = dir {
            builder = builder.with_default_dir(&dir);
        }
        let dialog = builder.build();
        if dialog.show_modal() != ID_OK {
            return None;
        }
        let mut path = PathBuf::from(dialog.get_path()?);
        if path.extension().is_none() {
            path.set_extension(filetype.extension());
        }
        return Some((path, Encoding::UTF8, None));
    }
    // 一覧に無い文字コード (BOM 無しの UTF-16 や、推定で出た珍しいもの) はそのまま保てるように足す
    let mut encodings = Encoding::all();
    let selected = match encodings.iter().position(|e| *e == current) {
        Some(i) => i,
        None => {
            encodings.insert(0, current);
            0
        }
    };
    // 設定の「新規文書の文字コード」(初期値は UTF-8) には「(デフォルト)」を添えて、迷ったときの選び先が
    // 分かるようにする
    let default = Encoding::parse(&settings::get().files.default_encoding).unwrap_or_default();
    let labels: Vec<String> = encodings
        .iter()
        .map(|e| {
            if *e == default {
                tr_args("dialog.save_encoding_default", &[("encoding", &e.label())])
            } else {
                e.label()
            }
        })
        .collect();
    let mut builder = FileDialog::builder(frame)
        .with_message(&tr("dialog.save_title"))
        .with_default_file(&name)
        .with_wildcard(&filetype.save_wildcard())
        .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
    if let Some(dir) = dir {
        builder = builder.with_default_dir(&dir);
    }
    let dialog = builder.build();
    let current_eol = tab.line_ending();
    let eol_labels: Vec<String> = LineEnding::ALL.iter().map(|e| tr(e.label_key())).collect();
    let (result, chosen) = crate::filedialog::show_modal_with_choices(
        &dialog,
        &[
            crate::filedialog::Choice {
                label: &tr("dialog.save_encoding"),
                items: &labels,
                selection: selected,
            },
            crate::filedialog::Choice {
                label: &tr("dialog.save_line_ending"),
                items: &eol_labels,
                selection: LineEnding::ALL
                    .iter()
                    .position(|e| *e == current_eol)
                    .unwrap_or(0),
            },
        ],
    );
    if result != ID_OK {
        return None;
    }
    let mut path = PathBuf::from(dialog.get_path()?);
    if path.extension().is_none() {
        path.set_extension(filetype.extension());
    }
    let encoding = chosen
        .first()
        .and_then(|i| encodings.get(*i))
        .copied()
        .unwrap_or(current);
    let line_ending = chosen
        .get(1)
        .and_then(|i| LineEnding::ALL.get(*i))
        .copied()
        .filter(|e| *e != current_eol);
    Some((path, encoding, line_ending))
}

/// テキストを保存用のバイト列にする。その文字コードで表せない文字があれば、どの文字かを示して
/// UTF-8 に切り替えるか聞く。やめたら None (表せない文字を選択して、直せるようにする)
fn encode_for_save(
    frame: &Frame,
    tab: &Tab,
    name: &str,
    text: &str,
    encoding: Encoding,
) -> Option<(Vec<u8>, Encoding)> {
    let bad = match fileio::encode(text, encoding) {
        Ok(bytes) => return Some((bytes, encoding)),
        Err(bad) => bad,
    };
    let line = tab.stc.line_from_position(scintilla::pos(bad.offset)) + 1;
    let switch = dialogs::confirm(
        frame,
        &tr_args(
            "dialog.unencodable",
            &[
                ("name", name),
                ("encoding", &encoding.label()),
                ("line", &line.to_string()),
                ("char", &bad.ch.to_string()),
                ("code", &format!("U+{:04X}", bad.ch as u32)),
            ],
        ),
    );
    if !switch {
        let start = scintilla::pos(bad.offset);
        tab.stc
            .set_selection(start, start + scintilla::pos(bad.ch.len_utf8()));
        tab.stc.set_focus();
        return None;
    }
    // UTF-8 はどの文字も表せる
    let utf8 = Encoding::UTF8;
    fileio::encode(text, utf8).ok().map(|bytes| (bytes, utf8))
}

fn save_error(frame: &Frame, path: &str, e: &std::io::Error) {
    dialogs::error(
        frame,
        &tr_args(
            "dialog.save_error",
            &[("path", path), ("error", &e.to_string())],
        ),
    );
}

/// `target` に書けた: 保存先と文字コードを文書に反映し、改行コードを変えて書いたなら文書の改行もそろえる。
/// 未保存の印には触らない
fn apply_saved_target(tab: &Tab, target: &SaveTarget) {
    if let Some(eol) = target.line_ending {
        tab.convert_line_endings(eol);
    }
    let moved = tab.doc.borrow_mut().saved_to(target);
    if moved {
        // 別の名前で保存した: 色分け・ペイン・アクションバーを種別に合わせ直し、プレビューを
        // 新しい場所を基準に組み直す。同じファイルへの上書きでは要らない (全文の引き直しは重い)
        tab.filetype_changed();
    }
}

/// 書き込みが成功した後の後始末: 文書への反映・保存済みの印・スナップショット・メニュー・ステータス
fn finish_save(win: &WindowRef, tab: &Tab, target: &SaveTarget) {
    let previous = tab.doc.borrow().encoding;
    apply_saved_target(tab, target);
    tab.mark_saved();
    tab.update_status();
    if tab.is_diagram() {
        // 図を取り込んでいる文書 (`#image("図.tbdg")`) のプレビューに、保存した図を反映する
        for other in all_windows() {
            let tabs = other.borrow().tabs.clone();
            for t in tabs.iter().filter(|t| t.key() != tab.key()) {
                t.linked_file_saved();
            }
        }
    }
    if tab.backup_written().replace(false) {
        backup::remove(tab.backup_id());
    }
    update_dynamic_menus(win);
    let frame = win.borrow().frame;
    let path = target.path.display().to_string();
    let message = if previous == target.encoding {
        tr_args("status.saved", &[("path", &path)])
    } else {
        // 文字コードを変えて保存した (保存ダイアログで選んだ、または表せない文字があって UTF-8 にした)
        tr_args(
            "status.saved_encoding",
            &[("path", &path), ("encoding", &target.encoding.label())],
        )
    };
    status(&frame, &message);
}

/// 待つのをやめた保存が終わっていれば結果を反映する (外部変更の監視と同じタイマーから)
fn poll_pending_saves(win: &WindowRef, frame: &Frame, tabs: &[Tab]) {
    for tab in tabs {
        let finished = {
            let mut slot = tab.pending_save().borrow_mut();
            let Some(pending) = slot.as_ref() else {
                continue;
            };
            let received = pending.receiver.try_recv();
            fileio::debug_log(|| format!("pending save poll: {received:?}"));
            let result = match received {
                Ok(result) => result,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => {
                    Err(std::io::Error::other("the save thread stopped"))
                }
            };
            slot.take().map(|pending| (result, pending))
        };
        let Some((result, pending)) = finished else {
            continue;
        };
        let name = tab.doc.borrow().title();
        match result {
            Ok(()) if editor::hash_of(&tab.text()) == pending.hash => {
                finish_save(win, tab, &pending.target)
            }
            Ok(()) => {
                // ディスクには書けたが、その後に編集されている: 保存先だけ反映して未保存のままにする
                // (ファイルの状態を取り直すので、自分の書き込みを外部変更とは扱わない)
                apply_saved_target(tab, &pending.target);
                tab.update_title();
                tab.update_status();
                update_dynamic_menus(win);
                status(
                    frame,
                    &tr_args("status.save_finished_edited", &[("name", &name)]),
                );
            }
            Err(e) => save_error(frame, &pending.target.path.display().to_string(), &e),
        }
    }
}

/// エディタの変更の後始末 (色分けなど) がまだなら、する。ふつうはエディタを描く直前に済むが、エディタが
/// 描かれない (隠れている) 間に変わった文書はここで拾う
fn flush_tab_changes(win: &WindowRef) {
    let Ok(w) = win.try_borrow() else {
        return;
    };
    let tabs = w.tabs.clone();
    drop(w);
    for tab in tabs {
        tab.flush_changes();
    }
}

/// 未保存の文書のスナップショットを書く (数秒ごと)。保存済み (未変更) に戻ったタブのものは消す
fn backup_tick(win: &WindowRef) {
    if background::is_waiting() {
        return;
    }
    let Ok(w) = win.try_borrow() else {
        return;
    };
    if w.checking {
        return;
    }
    let tabs = w.tabs.clone();
    drop(w);
    let settings = settings::get();
    if !settings.files.recovery_backup {
        return;
    }
    // 前回の書き込みが失敗していたら、その文書は次に書き直す
    if let Some(failed) = backup::take_failed() {
        if let Some(tab) = tabs.iter().find(|t| t.backup_id() == failed) {
            tab.set_backup_dirty();
        }
    }
    for tab in tabs {
        if !tab.is_modified() || tab.is_large() {
            if tab.backup_written().replace(false) {
                backup::remove(tab.backup_id());
            }
            continue;
        }
        // 別スレッドの書き込みは 1 つずつ。走っていれば次の tick で
        if backup::is_writing() || !tab.take_backup_dirty() {
            continue;
        }
        let meta = {
            let doc = tab.doc.borrow();
            backup::Meta {
                path: doc.path.as_ref().map(|p| p.display().to_string()),
                filetype: doc.filetype.extension().to_string(),
                encoding: doc.encoding.id(),
                untitled: doc.untitled,
            }
        };
        fileio::debug_log(|| format!("snapshot {} queued", tab.backup_id()));
        if backup::write_async(tab.backup_id(), tab.text(), meta) {
            tab.backup_written().set(true);
        } else {
            tab.set_backup_dirty();
        }
    }
}

/// 未保存なら保存するか確認する。続行してよければ true
fn confirm_discard(win: &WindowRef, tab: &Tab) -> bool {
    // 図形の文字を入力している途中: 確定させるだけにして、閉じるのはやめる (確定した内容はこの後で届くので、
    // 今は未保存かどうかが分からない)。もう一度閉じれば、未保存の確認が正しく出る
    if tab.commit_then(|| {}) {
        if let Some(i) = tab.index() {
            select_tab(win, i);
        }
        let frame = win.borrow().frame;
        status(&frame, &tr("status.diagram_committed"));
        return false;
    }
    let pending = tab.pending_save().borrow().is_some();
    if !pending && !tab.is_modified() {
        return true;
    }
    let frame = win.borrow().frame;
    if let Some(i) = tab.index() {
        select_tab(win, i);
    }
    if pending {
        // 待つのをやめた保存が裏で続いている。タブを閉じても書き込みは続くが、Typball が終了すると
        // 途中で止まる (直接書き込みならファイルが壊れる) ので、閉じてよいかを聞く
        let name = tab.doc.borrow().title();
        return dialogs::confirm(
            &frame,
            &tr_args("dialog.close_pending_save", &[("name", &name)]),
        );
    }
    let message = tr_args(
        "dialog.save_changes",
        &[("name", &tab.doc.borrow().title())],
    );
    let dialog = MessageDialog::builder(&frame, &message, "Typball")
        .with_style(
            MessageDialogStyle::YesNo
                | MessageDialogStyle::Cancel
                | MessageDialogStyle::IconQuestion,
        )
        .build();
    match dialog.show_modal() {
        ID_YES => save_tab(win, tab, SaveMode::Save),
        ID_NO => true,
        _ => false,
    }
}

/// タブを閉じる (未保存なら確認)。最後のタブを閉じたときは設定 `[general] last_tab` に従って
/// 空のタブを 1 つ残すか、ウィンドウを閉じる (最後のウィンドウなら終了になる)
fn close_tab(win: &WindowRef, tab: &Tab) -> bool {
    // 図形の文字を入力している途中なら、確定させてから閉じ直す (未保存の確認はそのときに出る)
    let retry = {
        let (win, tab) = (win.clone(), tab.clone());
        move || {
            // 待っている間に別の操作で閉じられていたら何もしない
            if tab.index().is_some() {
                close_tab(&win, &tab);
            }
        }
    };
    if tab.commit_then(retry) {
        return false;
    }
    if !confirm_discard(win, tab) {
        return false;
    }
    remove_tab(win, tab);
    if win.borrow().tabs.is_empty() {
        settle_without_tabs(win);
    }
    true
}

/// 確認なしにタブを外して破棄する
fn remove_tab(win: &WindowRef, tab: &Tab) {
    if tab.backup_written().replace(false) {
        backup::remove(tab.backup_id());
    }
    {
        let mut w = win.borrow_mut();
        if let Some(i) = w.index_of(tab) {
            w.host.tabbar.remove(i);
            w.tabs.remove(i);
        }
        tab.destroy();
        // タブバーが選び直したタブのページを出す
        if let Some(sel) = w.host.tabbar.selected() {
            w.show_page(sel);
        }
    }
    on_tab_changed(win);
}

/// ウィンドウを閉じる前に全タブの未保存を確認する
fn confirm_close_all(win: &WindowRef) -> bool {
    let tabs = win.borrow().tabs.clone();
    tabs.iter().all(|tab| confirm_discard(win, tab))
}

thread_local! {
    /// 更新の適用後の終了中 (on_close で未保存の確認をしない)
    static RESTARTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// すべてのウィンドウで未保存の確認をする (更新で再起動する前)。続行してよければ true
pub fn confirm_close_all_windows() -> bool {
    all_windows().iter().all(confirm_close_all)
}

/// 全ウィンドウで開いているファイル (再起動後に開き直す)
pub fn open_paths() -> Vec<PathBuf> {
    all_windows()
        .iter()
        .flat_map(|w| {
            w.borrow()
                .tabs
                .iter()
                .filter_map(|t| t.doc.borrow().path.clone())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// 確認なしに全ウィンドウを閉じる (更新を適用して新しい Typball を起動した後)
pub fn close_all_for_restart() {
    RESTARTING.with(|r| r.set(true));
    // 全ウィンドウを「開いていたウィンドウ」としてセッションに残す
    session::begin_quit(false);
    for w in all_windows() {
        let frame = w.borrow().frame;
        frame.close(true);
    }
    // プレビューだけのウィンドウが残るとプロセスが終わらず、新しい Typball が待ち続ける
    for frame in crate::viewer::frames() {
        frame.close(true);
    }
}

/// タブを新しいウィンドウへ移す (テキストと未保存状態ごと)。`position` は新しいウィンドウの位置。
/// 元のウィンドウが空になったらそのウィンドウは閉じる
fn detach_tab(win: &WindowRef, tab: &Tab, position: Option<Point>) {
    let new_win = create_empty(position);
    move_tab_to_window(win, tab, &new_win, None);
}

/// タブを別のウィンドウへ移す (`index` はそのウィンドウでの位置、None なら末尾)
fn move_tab_to_window(win: &WindowRef, tab: &Tab, target: &WindowRef, index: Option<usize>) {
    if Rc::ptr_eq(win, target) {
        return;
    }
    let text = tab.text();
    let doc = tab.doc.borrow().clone();
    let modified = tab.is_modified();
    add_tab(target, doc, &text, modified, index);
    // 切り離したタブの新しいウィンドウは、ここで初めて表示する
    reveal(target);
    remove_tab(win, tab);
    target.borrow().frame.raise();
    let frame = win.borrow().frame;
    if win.borrow().tabs.is_empty() {
        frame.close(true);
    }
}

/// 画面座標 `screen` の上にタブバーがある別のウィンドウ
fn window_under_tabbar(win: &WindowRef, screen: Point) -> Option<WindowRef> {
    all_windows().into_iter().find(|other| {
        if Rc::ptr_eq(other, win) {
            return false;
        }
        let other = other.borrow();
        // 余白はそのウィンドウのある画面の拡大率で換算する
        let margin = other.frame.from_dip_int(DROP_MARGIN);
        let rect = inflate(&other.host.tabbar.screen_rect(), margin);
        contains(&rect, screen)
    })
}

/// タブバーの外で離したら何が起きるか (ドラッグ中のカーソルのバッジ用)。
/// あわせて、ポインタの下にある別ウィンドウのタブバーに挿入位置のマーカーを出し、
/// それ以外のバーのマーカーを消す。`screen` が None (自分のバーの中、またはドラッグ終了) なら消すだけ
fn drag_target(win: &WindowRef, screen: Option<Point>) -> DragTarget {
    let under = screen.and_then(|p| window_under_tabbar(win, p));
    for other in all_windows() {
        let marker = match (&under, screen) {
            (Some(u), Some(p)) if Rc::ptr_eq(u, &other) => {
                Some(other.borrow().host.tabbar.drop_index(p))
            }
            _ => None,
        };
        other.borrow().host.tabbar.set_drop_marker(marker);
    }
    if under.is_some() {
        DragTarget::OtherWindow
    } else if screen.is_none() || win.borrow().tabs.len() <= 1 {
        DragTarget::Nothing
    } else {
        DragTarget::NewWindow
    }
}

/// タブをタブバーの外で離した: 他のウィンドウのタブバーの上ならそこへ、そうでなければ
/// 離した位置に新しいウィンドウを作って移す
fn drop_tab(win: &WindowRef, tab: &Tab, screen: Point) {
    if let Some(other) = window_under_tabbar(win, screen) {
        let index = other.borrow().host.tabbar.drop_index(screen);
        move_tab_to_window(win, tab, &other, Some(index));
        return;
    }
    // 1 つしかタブが無いウィンドウからの切り離しは、ウィンドウを動かすのと同じなので何もしない
    if win.borrow().tabs.len() <= 1 {
        return;
    }
    // ポインタがタイトルバーの左寄りに来るようにずらす
    let grab = win.borrow().frame.from_dip_point(Point::new(80, 20));
    detach_tab(
        win,
        tab,
        Some(Point::new(screen.x - grab.x, screen.y - grab.y)),
    );
}

// ---------------------------------------------------------------------------
// アクション
// ---------------------------------------------------------------------------

/// 書き出し画面を開く (Typst / Markdown)。書き出したらステータスバーに出す
fn export(win: &WindowRef) {
    let Some(tab) = win.borrow().current_tab() else {
        return;
    };
    let frame = win.borrow().frame;
    let text = tab.text();
    let (path, title) = {
        let doc = tab.doc.borrow();
        (doc.path.clone(), doc.title())
    };
    let source = crate::export_dialog::Source {
        filetype: tab.filetype(),
        text: &text,
        path: path.as_deref(),
        title: &title,
    };
    if let Some(message) = crate::export_dialog::show(&frame, &source) {
        status(&frame, &message);
    }
}

// ---------------------------------------------------------------------------
// 外部変更
// ---------------------------------------------------------------------------

/// 開いているファイルが外部で変わっていないか調べ、設定に従って読み直す・確認する・知らせる
fn check_external_changes(win: &WindowRef) {
    // 読み書きの進捗ダイアログで待っている間 (そのモーダルループからタイマーが来る) は何もしない
    if background::is_waiting() {
        fileio::debug_log(|| "external check skipped: waiting".to_string());
        return;
    }
    let Ok(w) = win.try_borrow() else {
        fileio::debug_log(|| "external check skipped: window borrowed".to_string());
        return;
    };
    if w.checking {
        fileio::debug_log(|| "external check skipped: already checking".to_string());
        return;
    }
    let tabs = w.tabs.clone();
    let frame = w.frame;
    drop(w);
    win.borrow_mut().checking = true;
    poll_pending_saves(win, &frame, &tabs);
    let mode = settings::get().files.external_change;
    for tab in tabs {
        // 自分の保存が裏で続いているタブは、その書き込みを外部変更と見ない
        if tab.pending_save().borrow().is_some() || !tab.doc.borrow().changed_externally() {
            continue;
        }
        handle_external_change(&frame, &tab, mode);
    }
    win.borrow_mut().checking = false;
}

fn handle_external_change(frame: &Frame, tab: &Tab, mode: ExternalChange) {
    let (name, exists) = {
        let doc = tab.doc.borrow();
        (
            doc.title(),
            doc.path.as_ref().map(|p| p.is_file()).unwrap_or(false),
        )
    };
    // 同じ変更について二度聞かない
    tab.doc.borrow_mut().acknowledge_external();
    if !exists {
        status(
            frame,
            &tr_args("status.external_deleted", &[("name", &name)]),
        );
        return;
    }
    let ask = |key: &str| dialogs::confirm(frame, &tr_args(key, &[("name", &name)]));
    let reload = match mode {
        ExternalChange::Ignore => false,
        ExternalChange::Reload if !tab.is_modified() => true,
        ExternalChange::Reload => ask("dialog.reload_modified"),
        ExternalChange::Ask if tab.is_modified() => ask("dialog.reload_modified"),
        ExternalChange::Ask => ask("dialog.reload"),
    };
    if !reload {
        status(
            frame,
            &tr_args("status.external_changed", &[("name", &name)]),
        );
        return;
    }
    reload_from_disk(frame, tab);
}

// ---------------------------------------------------------------------------
// 設定・バージョン情報・ウィンドウ位置
// ---------------------------------------------------------------------------

/// 設定ダイアログを開き、OK なら保存して全ウィンドウに反映する
fn open_settings(win: &WindowRef) {
    let frame = win.borrow().frame;
    // 設定の「更新を今すぐ確認」(反映した後のチャネルで確認する)
    if edit_settings(&frame) {
        update_dialog::check_now(win);
    }
}

/// プレビューウィンドウから設定を開く (macOS のアプリメニュー)。更新の確認はエディタのウィンドウで
/// 進めるので、無ければ作る
pub(crate) fn open_settings_from_viewer(frame: &Frame) {
    if edit_settings(frame) {
        let win = all_windows().into_iter().next().unwrap_or_else(create);
        update_dialog::check_now(&win);
    }
}

/// 設定ダイアログを `frame` の上に出し、変わっていれば保存して全ウィンドウに反映する。
/// 「更新を今すぐ確認」が押されていたら true
fn edit_settings(frame: &Frame) -> bool {
    let before = settings::get();
    let Some(outcome) = settings_dialog::show(frame, &before) else {
        return false;
    };
    commit_settings(frame, &before, &outcome.settings);
    outcome.check_update
}

/// 表示メニューからエディタ設定を変える。今のタブの種別で上書きされている項目 ([filetypes.*.editor]) は
/// その上書きを、そうでない項目は全体の設定を変える (どちらでも、今のタブの表示が変わる)
fn change_editor(win: &WindowRef, change: impl FnOnce(&mut settings::Editor)) {
    let filetype = win.borrow().current_tab().map(|tab| tab.filetype());
    change_settings(win, |s| s.change_editor_for(filetype, change));
}

/// 設定を 1 か所変えて保存し、全ウィンドウに反映する (表示メニューからの変更用)
fn change_settings(win: &WindowRef, change: impl FnOnce(&mut Settings)) {
    let before = settings::get();
    let mut after = before.clone();
    change(&mut after);
    let frame = win.borrow().frame;
    commit_settings(&frame, &before, &after);
}

/// `before` から `after` に変わっていれば、有効な設定を入れ替えて保存し、全ウィンドウに反映する。
/// 保存できなければステータスバーで知らせる (設定はこのプロセスの中では変わる)
fn commit_settings(frame: &Frame, before: &Settings, after: &Settings) {
    if after == before {
        return;
    }
    settings::set(after.clone());
    if let Err(e) = after.save() {
        status(
            frame,
            &tr_args("status.settings_save_error", &[("error", &e)]),
        );
    }
    apply_settings(before, after);
}

/// 変更された設定を開いているすべてのウィンドウに反映する
fn apply_settings(before: &Settings, after: &Settings) {
    let language_changed = after.general.language != before.general.language;
    if language_changed {
        i18n::set_language(&after.general.language);
    }
    // Typst の既定フォント (文書が #set text で指定しないとき)。タブの組み直しより先に
    typball_core::set_default_text(&after.preview.font_face, after.preview.font_pt().into());
    crate::viewer::apply_settings(before, after);
    // 配色。ウィンドウ (wx の部品) は wx に指示し、開いている全ウィンドウを塗り直させる
    if after.general.theme != before.general.theme {
        theme::set_appearance(after.general.theme);
        let mut frames: Vec<Frame> = all_windows().iter().map(|w| w.borrow().frame).collect();
        frames.extend(crate::viewer::frames());
        theme::repaint_native(&frames);
    }
    let theme_changed = theme::refresh(after);
    if after.general.show_toolbar != before.general.show_toolbar {
        apply_toolbar_visibility(after.general.show_toolbar);
    }
    let tabs_changed = after.editor != before.editor
        || after.filetypes != before.filetypes
        || after.files != before.files
        || after.panes != before.panes
        || after.preview != before.preview
        || language_changed;
    for win in all_windows() {
        if language_changed {
            build_menu_bar(&win);
        }
        if tabs_changed {
            let tabs = win.borrow().tabs.clone();
            for tab in &tabs {
                tab.apply_settings(before, after);
            }
        }
        // 表示メニューのチェック (折り返し・行番号など) を合わせる
        update_dynamic_menus(&win);
    }
    apply_theme(theme_changed);
}

/// 配色の変更 (wx の SysColourChanged) を見張る。メインウィンドウとプレビューウィンドウに付ける。
/// OS のライト / ダークの切り替えのほか、設定でウィンドウの配色を変えたときも届く
/// (theme::repaint_native が WM_SYSCOLORCHANGE を送る)。明暗を決め直し、変わった部分
/// (エディタ・プレビュー・自前描画) を塗り直す。wx の部品は wx 自身が塗り直す
pub fn watch_system_theme(frame: &Frame) {
    use wxdragon::event::{EventType, WxEvtHandler};
    frame.bind_internal(EventType::SYS_COLOUR_CHANGED, |event| {
        // wx 自身の処理 (子ウィンドウへの伝播) を止めない
        event.skip(true);
        apply_theme(theme::refresh(&settings::get()));
    });
}

/// 明暗の変わった部分を全ウィンドウで塗り直す
fn apply_theme(changed: theme::Changed) {
    if changed == theme::Changed::default() {
        return;
    }
    let settings = settings::get();
    for win in all_windows() {
        let tabs = win.borrow().tabs.clone();
        for tab in &tabs {
            tab.apply_theme(changed, &settings);
        }
        if changed.ui {
            win.borrow().frame.refresh(true, None);
        }
    }
    crate::viewer::apply_theme(changed);
}

/// バージョン情報
pub(crate) fn show_about(frame: &Frame) {
    let mut info = AboutDialogInfo::new();
    info.set_name("Typball");
    info.set_version(&crate::update::version_label());
    info.set_description(&tr("about.description"));
    info.set_copyright(&tr("about.copyright"));
    info.set_website_ex(env!("CARGO_PKG_REPOSITORY"), &tr("about.website"));
    // Typball 自身の LICENSE に続けて、同梱フォント・ライブラリのライセンスの一覧 (全文は THIRD-PARTY-NOTICES.txt)
    info.set_licence(&format!(
        "{}\n\n{}",
        include_str!("../../../LICENSE").trim_end(),
        tr("about.third_party")
    ));
    // 大きめのアイコン (96 DIP 相当。画面の拡大率に合わせて実ピクセルを決める)
    if let Some(icon) = crate::appicon::large_bitmap(frame.from_dip_int(96).max(1) as u32) {
        info.set_icon(&icon);
    }
    show_about_box(&info, Some(frame));
}

/// ウィンドウを閉じるときに位置とサイズを保存する (最後に閉じたウィンドウのものが残る)
fn save_window_geometry(frame: &Frame) {
    settings::update(|s| crate::winplace::save(frame, &mut s.window));
}

// ---------------------------------------------------------------------------
// セッション (ウィンドウごとのタブの状態の記録と復元。ファイルの読み書きは session.rs)
// ---------------------------------------------------------------------------

/// セッションに記録する、タブ 1 つ分の状態。文書を借りられなければ None
fn tab_state(tab: &Tab) -> Option<TabState> {
    let doc = tab.doc.try_borrow().ok()?;
    let (line, top) = tab.view_position();
    Some(TabState {
        path: doc.path.as_ref().map(|p| p.display().to_string()),
        filetype: doc.filetype.extension().to_string(),
        encoding: doc.encoding.id(),
        forced: doc.forced_encoding.is_some(),
        untitled: if doc.path.is_none() { doc.untitled } else { 0 },
        // 無題のタブだけ: 書きかけの内容があるか (終わったセッションの一覧に「無題もあった」と出すため)
        modified: doc.path.is_none() && tab.is_modified(),
        snapshot: Some(tab.backup_id()),
        line,
        top,
    })
}

/// セッションに記録する、ウィンドウ 1 つ分の状態 (位置と大きさ・タブの並び・選んでいるタブ)
fn window_state(w: &MainWindow) -> Option<WindowState> {
    let tabs: Vec<TabState> = w.tabs.iter().map(tab_state).collect::<Option<_>>()?;
    let mut place = w.place.try_borrow_mut().ok()?;
    crate::winplace::save(&w.frame, &mut place);
    Some(WindowState {
        x: place.x,
        y: place.y,
        width: place.width,
        height: place.height,
        maximized: place.maximized,
        active: w.host.tabbar.selected().unwrap_or(0),
        closed: String::new(),
        tabs,
    })
}

/// 開いている全ウィンドウの状態。借りられないウィンドウがあれば (何かの処理の途中) None
fn open_window_states() -> Option<Vec<WindowState>> {
    all_windows()
        .iter()
        .map(|win| window_state(&*win.try_borrow().ok()?))
        .collect()
}

/// 開いている全ウィンドウの状態をセッションに記録する (数秒ごと・ウィンドウを閉じたとき)。
/// 前に書いたものと同じなら何も書かない
fn record_session() {
    if let Some(open) = open_window_states() {
        session::record(open, &session::now());
    }
}

/// すべてのウィンドウを閉じて終了する (ファイル > 終了)。閉じたウィンドウは全部、セッションの
/// 「終了時に開いていたウィンドウ」になる (ウィンドウを 1 つずつ閉じたときは、最後の 1 つだけ)
fn quit() {
    session::begin_quit(false);
    for w in all_windows() {
        let frame = w.borrow().frame;
        // close() は on_close を同期的に呼ぶ。キャンセルされた (まだ登録に残っている)
        // ウィンドウがあればそこで止める
        frame.close(false);
        if all_windows().iter().any(|x| Rc::ptr_eq(x, &w)) {
            // 終了をやめた: それまでに閉じたウィンドウは「途中で閉じたウィンドウ」に回す
            session::cancel_quit(&session::now());
            record_session();
            break;
        }
    }
}

/// アプリを終了する (macOS の「Typball を終了」)。エディタのウィンドウを閉じ ([`quit`])、未保存の確認で
/// 取りやめられなければ、プレビューウィンドウも閉じる
pub(crate) fn quit_app() {
    if !all_windows().is_empty() {
        quit();
    }
    if all_windows().is_empty() {
        for frame in crate::viewer::frames() {
            frame.close(true);
        }
    }
}

/// OS のシャットダウン (サインアウト・再起動) が決まった / 取り消された
#[cfg(windows)]
fn end_session_decided(ending: bool) {
    let now = session::now();
    if ending {
        // この後すぐプロセスが終わるので、書き終わるまで待つ。正常終了の印は付かないので、
        // 次の起動で「中断された」セッションとして開き直せる (未保存の内容はスナップショットから)
        if let Some(open) = open_window_states() {
            session::record_now(open, &now);
        }
    } else {
        session::cancel_quit(&now);
        record_session();
    }
}

/// OS のシャットダウンの知らせ (WM_QUERYENDSESSION / WM_ENDSESSION) を受ける。
///
/// wx はシャットダウンの問い合わせを受けると、最初のウィンドウだけを閉じる (wxApp::OnQueryEndSession)。
/// 何もしないと、そのウィンドウだけが「途中で閉じたウィンドウ」になって、次の起動で戻らない。
/// 問い合わせの時点で「終了の途中」にしておき、シャットダウンが決まったら残りのウィンドウも書く
#[cfg(windows)]
mod end_session {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use wxdragon::prelude::*;

    use crate::win32::{
        DefSubclassProc, Hwnd, RemoveWindowSubclass, SetWindowSubclass, WM_NCDESTROY,
    };

    const WM_QUERYENDSESSION: u32 = 0x0011;
    const WM_ENDSESSION: u32 = 0x0016;
    const SUBCLASS_ID: usize = 0x7479_7073; // "typs"

    pub fn watch(frame: &Frame) {
        let hwnd = frame.get_handle();
        if hwnd.is_null() {
            return;
        }
        // SAFETY: hwnd は生存中のウィンドウ。手続きは WM_NCDESTROY で自分を外す
        unsafe {
            SetWindowSubclass(hwnd as Hwnd, subclass_proc, SUBCLASS_ID, 0);
        }
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
        _id: usize,
        _data: usize,
    ) -> isize {
        // パニックを Windows の呼び出し元へ伝えない
        match msg {
            WM_QUERYENDSESSION => {
                let _ = catch_unwind(|| crate::session::begin_quit(true));
            }
            WM_ENDSESSION => {
                let _ = catch_unwind(AssertUnwindSafe(|| super::end_session_decided(wparam != 0)));
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, subclass_proc, SUBCLASS_ID);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// 落ちたプロセスのスナップショット: (書いたプロセス, 文書の番号) → 中身
type Snapshots = HashMap<(u32, u64), backup::Recovered>;

/// セッションから開き直した結果
#[derive(Default)]
struct Restored {
    windows: Vec<WindowRef>,
    /// 開いたタブ
    tabs: usize,
    /// そのうち、未保存だった内容をスナップショットから戻したもの
    recovered: usize,
    /// 見つからなかったファイル
    missing: usize,
    /// もう開いていたファイル
    already_open: usize,
}

impl Restored {
    fn merge(&mut self, other: Restored) {
        self.windows.extend(other.windows);
        self.tabs += other.tabs;
        self.recovered += other.recovered;
        self.missing += other.missing;
        self.already_open += other.already_open;
    }

    /// ステータスバーに出す文
    fn summary(&self) -> String {
        if self.tabs == 0 && self.missing == 0 && self.already_open == 0 {
            return tr("status.session_nothing");
        }
        let mut text = tr_args(
            "status.session_restored",
            &[
                ("windows", &self.windows.len().to_string()),
                ("tabs", &self.tabs.to_string()),
            ],
        );
        if self.missing > 0 {
            text.push_str(&tr_args(
                "status.session_missing",
                &[("n", &self.missing.to_string())],
            ));
        }
        if self.already_open > 0 {
            text.push_str(&tr_args(
                "status.session_already_open",
                &[("n", &self.already_open.to_string())],
            ));
        }
        text
    }
}

/// そのファイルを開いているタブが、どれかのウィンドウにあるか
fn is_open_anywhere(path: &Path) -> bool {
    all_windows()
        .iter()
        .any(|w| w.borrow().tab_for_path(path).is_some())
}

/// セッションのウィンドウを開き直す。ウィンドウごとに新しいウィンドウを作り、記録した位置と大きさで出す。
///
/// - `snapshots` に、そのタブの未保存の内容 (`pid` のプロセスが書いたスナップショット) があれば、
///   ディスクのファイルの代わりにそれを「未保存の変更あり」で開く (使ったものは `snapshots` から抜く)
/// - もうどこかのウィンドウで開いているファイルと、見つからないファイルは飛ばす
/// - 開くタブが 1 つも無いウィンドウは作らない
fn restore_windows(states: &[WindowState], pid: u32, snapshots: &mut Snapshots) -> Restored {
    enum Source {
        Snapshot(backup::Recovered),
        File(PathBuf),
    }
    let mut out = Restored::default();
    for state in states {
        // 開くものを先に決める (何も無ければウィンドウを作らない)
        let mut plan: Vec<(usize, Source)> = Vec::new();
        for (i, tab) in state.tabs.iter().enumerate() {
            let snapshot = tab.snapshot.and_then(|id| snapshots.remove(&(pid, id)));
            if let Some(item) = snapshot {
                plan.push((i, Source::Snapshot(item)));
                continue;
            }
            let Some(path) = tab.path.as_deref().map(PathBuf::from) else {
                continue;
            };
            if is_open_anywhere(&path)
                || plan
                    .iter()
                    .any(|(_, s)| matches!(s, Source::File(p) if *p == path))
            {
                out.already_open += 1;
            } else if !path.is_file() {
                out.missing += 1;
            } else {
                plan.push((i, Source::File(path)));
            }
        }
        if plan.is_empty() {
            continue;
        }
        let place = settings::Window {
            width: state.width,
            height: state.height,
            x: state.x,
            y: state.y,
            maximized: state.maximized,
        };
        let win = build_window(None, Some(&place));
        let mut active = None;
        for (i, source) in plan {
            let saved = &state.tabs[i];
            let tab = match source {
                Source::Snapshot(item) => {
                    out.recovered += 1;
                    Some(add_recovered_tab(&win, item))
                }
                Source::File(path) => open_restored_file(&win, &path, saved),
            };
            let Some(tab) = tab else {
                continue;
            };
            tab.restore_view_position(saved.line, saved.top);
            out.tabs += 1;
            if i == state.active {
                active = Some(tab);
            }
        }
        if win.borrow().tabs.is_empty() {
            // どれも開けなかった (大きすぎる・読めない): 空のウィンドウにしない
            new_tab(&win, default_filetype(&settings::get()), None);
        }
        // 選んでいたタブを選び直す (開けなかったら先頭)
        let index = active.and_then(|tab| tab.index()).unwrap_or(0);
        select_tab(&win, index);
        reveal(&win);
        out.windows.push(win);
    }
    out
}

/// セッションに記録されていたファイルを開く。文字コードを指定して開いていたなら、同じ文字コードで読む
fn open_restored_file(win: &WindowRef, path: &Path, saved: &TabState) -> Option<Tab> {
    let frame = win.borrow().frame;
    let settings = settings::get();
    let mut options = document::decode_options(&settings);
    if saved.forced {
        options.forced = Encoding::parse(&saved.encoding);
    }
    let loaded = load_with_checks(&frame, path, options, &settings)?;
    let tab = add_tab(win, loaded.doc.clone(), &loaded.text, false, None);
    after_load_notices(&frame, &tab, &loaded);
    Some(tab)
}

/// 起動時: 中断された (落ちた・強制終了・OS のシャットダウン) セッションのウィンドウを開き直し、
/// 未保存だった文書をスナップショットから戻す。設定が「いつも復元」なら、中断されていなくても
/// 前回のセッションを開き直す (`opening_files`: ファイルを指定して起動したときは、中断されたときだけ)。
/// ウィンドウを作ったら、そのうち最後にアクティブになったものを返す
pub fn restore_at_startup(settings: &Settings, opening_files: bool) -> Option<WindowRef> {
    let mut snapshots: Snapshots = if settings.files.recovery_backup {
        backup::recover()
            .into_iter()
            .map(|item| ((item.pid, item.id), item))
            .collect()
    } else {
        HashMap::new()
    };
    // 中断されたセッションは、復元しない設定でも引き取っておく (一覧では「中断」と出る)
    let interrupted = session::take_interrupted();
    let mut restored = Restored::default();
    let mut from_session = false;
    match settings.session.restore {
        SessionRestore::Never => {}
        _ if !interrupted.is_empty() => {
            for s in &interrupted {
                restored.merge(restore_windows(&s.open_windows(), s.pid, &mut snapshots));
            }
            from_session = true;
        }
        SessionRestore::Always if !opening_files => {
            if let Some(s) = session::previous() {
                restored.merge(restore_windows(
                    &s.open_windows(),
                    s.pid,
                    &mut HashMap::new(),
                ));
                from_session = true;
            }
        }
        _ => {}
    }
    // セッションのタブに結び付かなかったスナップショット (セッションを復元しない設定、
    // セッションを書く前に落ちた、など) は、1 つのウィンドウにまとめて開く
    if !snapshots.is_empty() {
        let mut items: Vec<backup::Recovered> = snapshots.into_values().collect();
        items.sort_by_key(|item| (item.pid, item.id));
        let target = match restored.windows.first() {
            Some(win) => win.clone(),
            None => create(),
        };
        for item in items {
            add_recovered_tab(&target, item);
            restored.recovered += 1;
            restored.tabs += 1;
        }
        if restored.windows.is_empty() {
            restored.windows.push(target);
        }
    }
    let win = active_window().filter(|_| !restored.windows.is_empty())?;
    let frame = win.borrow().frame;
    if from_session {
        status(&frame, &restored.summary());
    }
    if restored.recovered > 0 {
        dialogs::info(
            &frame,
            &tr_args(
                "dialog.recovered",
                &[("n", &restored.recovered.to_string())],
            ),
        );
    }
    Some(win)
}

/// 何も開いていないウィンドウか (無題で未変更のタブが 1 つだけ)。セッションを開き直したら閉じてよい
fn is_pristine(win: &WindowRef) -> bool {
    let w = win.borrow();
    w.tabs.len() == 1
        && w.tabs
            .iter()
            .all(|t| t.doc.borrow().path.is_none() && !t.is_modified())
}

/// セッションのウィンドウを開き直して、結果をステータスバーに出す (メニューと一覧の画面から)。
/// 呼び出したウィンドウが何も開いていなければ、開き直した後で閉じる
fn restore_from_menu(win: &WindowRef, states: &[WindowState]) {
    let pristine = is_pristine(win);
    let restored = restore_windows(states, 0, &mut HashMap::new());
    // この起動中に閉じたウィンドウを開き直したなら、「閉じたウィンドウ」の一覧からは外す
    session::forget_closed(states);
    let summary = restored.summary();
    let target = restored.windows.last().unwrap_or(win).clone();
    let frame = target.borrow().frame;
    status(&frame, &summary);
    if restored.windows.is_empty() {
        return;
    }
    frame.raise();
    if pristine {
        let own = win.borrow().frame;
        own.close(false);
    }
}

/// ファイル > セッション > 前回のセッションを復元
fn restore_previous_session(win: &WindowRef) {
    match session::previous() {
        Some(s) => restore_from_menu(win, &s.open_windows()),
        None => {
            let frame = win.borrow().frame;
            status(&frame, &tr("status.session_none"));
        }
    }
}

/// 今のセッションの中身 (開いているウィンドウと、この実行中に閉じたウィンドウ)
fn current_session() -> Option<Session> {
    session::snapshot(open_window_states()?, &session::now())
}

/// ファイル > セッション > セッションの一覧: 過去のセッションを見て、選んだウィンドウ (タブ) を開き直す
fn show_sessions(win: &WindowRef) {
    let frame = win.borrow().frame;
    let _paused = pause_checks(win);
    let chosen = session_dialog::show(&frame, current_session());
    drop(_paused);
    if let Some(states) = chosen {
        restore_from_menu(win, &states);
    }
}

/// ファイル > セッション > 今のセッションに名前を付けて保存
fn save_session_as(win: &WindowRef) {
    let frame = win.borrow().frame;
    let Some(current) = current_session() else {
        return;
    };
    if current
        .open_windows()
        .iter()
        .all(|w| w.tabs.iter().all(|t| t.path.is_none()))
    {
        status(&frame, &tr("status.session_no_files"));
        return;
    }
    let _paused = pause_checks(win);
    if let Some(name) = session_dialog::save_as(&frame, &current, "") {
        status(&frame, &tr_args("status.session_saved", &[("name", &name)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// メニューの ID は「起点 + 一覧の添字」で振っている。一覧に項目を足して次の ID に食い込むと、
    /// 先に書いてある方の項目として黙って動く (行番号の 5 つ目がルーラーの切り替えになる、など)。
    /// 一覧を増やしたらここで気付けるようにする
    #[test]
    fn menu_id_ranges_do_not_run_into_the_next_id() {
        let end = |base: i32, items: usize| base + i32::try_from(items).unwrap();
        assert!(end(ID_NEW_TYPE_BASE, FileType::ALL.len()) <= ID_OPEN);
        assert!(end(ID_WRAP_BASE, Wrap::ALL.len()) <= ID_LINE_NUMBERS_BASE);
        assert!(end(ID_LINE_NUMBERS_BASE, LineNumbers::ALL.len()) <= ID_VIEW_RULER);
        assert!(end(ID_EOL_BASE, LineEnding::ALL.len()) <= ID_VIEW_EOL);
        // 文字コードは ENC_MAX を超えたぶんがメニューに出なくなる
        assert!(end(0, Encoding::all().len()) <= ENC_MAX);

        // モジュールごとの範囲: このファイル → 編集 (editmenu.rs) → アクション (actions.rs) →
        // ペイン (tab.rs) → 文字コード
        assert!(ID_SESSION_SAVE < editmenu::ID_EDIT_BASE);
        assert!(end(editmenu::ID_EDIT_BASE, EditItem::ALL.len()) <= crate::actions::ID_ACTION_BASE);
        assert!(
            end(crate::actions::ID_ACTION_BASE, Action::ALL.len()) <= crate::tab::PANE_MENU_BASE
        );
        assert!(crate::tab::PANE_MENU_END <= ID_ENC_REOPEN_BASE);
    }
}
