//! Typball: Typst のプレビュー付きタブエディタ (wxWidgets / wxDragon)
//!
//! - `window.rs`          メインウィンドウ (メニュー・タブ管理・ファイル操作・外部変更の監視)
//! - `viewer.rs`          プレビュー専用ウィンドウ (`--view`、ファイル → プレビューウィンドウで開く)
//! - `assoc.rs`           ファイルの関連付け (設定 → 関連付け。Windows のレジストリ / XDG / Launch Services)
//! - `appicon.rs`         ウィンドウのアイコン (Windows は exe に埋め込んだアイコン) とバージョン情報の大きな絵
//! - `tabbar.rs`          自前描画のタブバー (アイコン・閉じるボタン・ドラッグ)
//! - `tab.rs`             1 タブ分のページ (アウトライン | ツールバー + ルーラー + エディタ + 行番号 | プレビュー)
//! - `pane.rs`            サイドペインのヘッダ (切り離し・閉じる) と浮動ウィンドウ
//! - `actions.rs`         形式ごとの操作 (アクション) の一覧。メニューとアクションバーの元
//! - `actionbar.rs`       アクションバー (アイコンの並び) と書式付けの編集処理
//! - `editmenu.rs`        「編集」メニューとエディタの右クリックメニュー (フォーカス先への振り分け)
//! - `findbar.rs`         検索 / 置換バー (「検索」メニューから出す)
//! - `theme.rs`           自前描画の部品で共通の配色・フォント・描画ヘルパ
//! - `document.rs`        ファイル 1 つ分のメタ情報 (パス・種別・更新時刻)
//! - `filetype.rs`        ファイル種別 (.txt / .md / .typ) ごとの性質
//! - `outline.rs`         見出し一覧の抽出
//! - `editor.rs`          エディタ (Scintilla) の見た目・シンタックスハイライト・編集行の追跡
//! - `gutter.rs`          自前描画のルーラーと右側行番号
//! - `scintilla.rs`       wxDragon が公開していない Scintilla メッセージの送信
//! - `preview.rs`         Typst をコンパイルしてプレビューを描く
//! - `webpreview.rs`      WebView のプレビュー (Markdown → HTML、サイトモード)
//! - `mdhtml.rs`          Markdown → HTML の変換 (画像 URL の書き換え・コードの色付け)
//! - `site.rs`            静的サイトジェネレーターのプロジェクト検出と開発サーバーの起動
//! - `sitepages.rs`       サイトモードで、開いているファイルのページの URL を求める部品 (一覧の CSV・URL の規則)
//! - `shortcode.rs`       Hugo の `highlight` ショートコードをコードの囲みとして読むための置き換え
//! - `webview2_loader.rs` WebView2 の自前ローダー (MinGW ビルドで WebView2Loader.dll を不要にする)
//! - `update.rs`          GitHub Releases での更新の確認・取得・検証・自分自身の入れ替え
//! - `update_dialog.rs`   更新のダイアログと進捗表示 (ヘルプ → 更新を確認、起動時の自動確認)
//! - `instance.rs`        シングルインスタンス (2 つ目の起動は先行プロセスにファイルを渡して終わる)
//! - `startlog.rs`        起動の内訳の記録 (調査用。環境変数 `TYPBALL_START_LOG`)
//! - `fonts.rs`           同梱フォント (Noto Sans JP・UDEV Gothic) を OS にプロセス専用で登録する
//! - `session.rs`         セッション (ウィンドウごとのタブの状態) の記録。設定フォルダの Session/ に起動ごとに 1 ファイル
//! - `session_dialog.rs`  セッションの一覧 (過去のセッションを見て、選んだウィンドウを開き直す)
//! - `settings.rs`        設定の構造体と TOML ファイル (Settings.toml) の読み書き
//! - `settings_dialog.rs` 設定ダイアログ
//! - `i18n.rs`            UI 文字列の多言語対応
//! - `ime_win.rs`         Windows の IME 変換ウィンドウ位置の補正
//! - `dnd_win.rs`         Windows のファイルのドロップ先 (Scintilla のテキストドロップと両立させる)
#![windows_subsystem = "windows"]

mod actionbar;
mod actions;
mod appicon;
mod assoc;
mod background;
mod backup;
mod diagram;
mod dialogs;
#[cfg(windows)]
mod dnd_win;
mod document;
mod editmenu;
mod editor;
mod export_dialog;
mod filedialog;
mod fileio;
mod filetype;
mod findbar;
mod fonts;
mod gutter;
mod i18n;
mod iconsheet;
#[cfg(windows)]
mod ime_win;
mod indent;
mod instance;
mod marks;
mod mdhtml;
mod mdstyle;
mod mermaid;
mod outline;
mod pane;
mod preview;
mod previewbar;
mod scintilla;
mod session;
mod session_dialog;
mod settings;
mod settings_dialog;
mod shortcode;
mod site;
mod sitepages;
mod startlog;
mod tab;
mod tabbar;
mod tabs;
mod textctrl;
mod theme;
mod toolbar;
mod typstyle;
mod update;
mod update_dialog;
mod viewer;
mod webpreview;
#[cfg(all(windows, target_env = "gnu"))]
mod webview2_loader;
#[cfg(windows)]
mod win32;
mod window;
mod winplace;

use std::path::PathBuf;

use filetype::FileType;
use i18n::tr_args;
use instance::{Claim, Request};
use settings::{InstanceMode, OpenMode, Settings};
use window::WindowRef;
use wxdragon::AppEvents;

/// コマンドライン: 開き方 (`--edit` = エディタ、`--view` = プレビュー専用ウィンドウ。どちらも無ければ
/// 形式ごとの設定 `[filetypes.*] open_mode`)、`--new-instance` (先行プロセスに渡さず別プロセスで起動)、
/// `--wait-pid <pid>` (更新で再起動したとき: 古いプロセスの終了を待ってから起動する)、
/// `--unregister-associations` (この Typball の関連付けを解除して終わる。アンインストーラーが呼ぶ)、
/// 開くファイル (絶対パスにして返す)
struct Args {
    mode: Option<OpenMode>,
    new_instance: bool,
    wait_pid: Option<u32>,
    unregister_associations: bool,
    files: Vec<PathBuf>,
}

fn parse_args() -> Args {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut args = Args {
        mode: None,
        new_instance: false,
        wait_pid: None,
        unregister_associations: false,
        files: Vec::new(),
    };
    let mut raw = std::env::args_os().skip(1);
    while let Some(arg) = raw.next() {
        if arg == "--view" || arg == "-v" {
            args.mode = Some(OpenMode::Viewer);
            continue;
        }
        if arg == "--edit" || arg == "-e" {
            args.mode = Some(OpenMode::Editor);
            continue;
        }
        if arg == "--new-instance" {
            args.new_instance = true;
            continue;
        }
        if arg == assoc::UNREGISTER_ARG {
            args.unregister_associations = true;
            continue;
        }
        if arg == update::WAIT_PID_ARG {
            args.wait_pid = raw.next().and_then(|v| v.to_str()?.parse().ok());
            continue;
        }
        let p = PathBuf::from(arg);
        if p.as_os_str().is_empty() {
            continue;
        }
        args.files
            .push(if p.is_absolute() { p } else { cwd.join(p) });
    }
    args
}

fn main() {
    startlog::mark("main");
    // 同梱フォントの OS への登録 (Windows で約 40 ms) を、他の準備と並行して進める
    fonts::start_registering();
    let args = parse_args();
    // アンインストーラーから: 設定 → 関連付け でこの Typball に登録した関連付けを解除して終わる
    // (ウィンドウは出さない。先に動いている Typball にも渡さない)
    if args.unregister_associations {
        assoc::unregister_own();
        return;
    }
    // 更新で再起動した: 古いプロセスが終わるのを待つ。待たないと、まだ動いている古いプロセスを
    // 「先に動いている Typball」とみなしてファイルを渡して終わってしまう (シングルインスタンス)。
    // 古いプロセスが閉じるときに保存する設定 (ウィンドウの位置) を読むためにも、設定より先に待つ
    if let Some(pid) = args.wait_pid {
        update::wait_for_exit(pid);
        // macOS: 入れ替えで退避してあった古い .app を消す
        update::finish_update(pid);
    }
    let (loaded, load_error) = Settings::load();
    startlog::mark("settings loaded");

    // シングルインスタンス: 先に動いている Typball があればファイルを渡して、このプロセスは終わる
    // (GUI を作る前に済ませるので、ダブルクリックしたファイルはすぐ既存のウィンドウに出る)
    let server = if loaded.instance.mode == InstanceMode::Single && !args.new_instance {
        let request = Request {
            mode: args.mode,
            files: args.files.clone(),
        };
        match instance::claim(&request) {
            Claim::Forwarded => return,
            Claim::Owner(server) => Some(server),
            Claim::Alone => None,
        }
    } else {
        None
    };

    // システムフォントの検索は時間がかかる (フォントファイルが OS のキャッシュに無いと数秒) ので、先に別スレッドで
    // 始めておく。GUI スレッドはこれを待たない: 終わる前に Typst のプレビューを組もうとしたら見送り、
    // 終わったときに組み直す (下の preview::watch_engine)。普段は前回の結果の控えを読むだけなので、すぐ終わる。
    // エディタ用の UDEV Gothic を、Typst からも使えるようにする (プレビューのフォントに選べる)。
    // どちらもフォントの一覧を作る前 (下の warm_up より前) に渡す
    typball_core::add_embedded_fonts(&fonts::editor_font_data());
    typball_core::set_font_cache(fonts::cache_path(), &fonts::cache_stamp());
    std::thread::spawn(typball_core::warm_up);
    // コードの色付け用の構文定義の読み込みも同様
    std::thread::spawn(mdhtml::warm_up);
    // Typst の文書の中の Mermaid: コンパイルに表示ルールを差し込み、図が描けたらプレビューを組み直す
    mermaid::install();
    mermaid::on_rendered(|| {
        window::rerender_typst();
        viewer::rerender_typst();
    });
    startlog::mark("before wx");
    let _ = wxdragon::main(move |app| {
        startlog::mark("wx initialized");
        // macOS: Finder でファイルを開く (関連付けのダブルクリック、Dock へのドロップ) と、引数ではなく
        // Apple イベントで届く。起動のきっかけになったファイルも、ウィンドウを作った後にここへ届く。
        // 他の OS では何も起きない (wxDragon が macOS だけ実装している)
        app.on_open_files(|files| {
            let request = Request {
                mode: None,
                files: files.into_iter().map(PathBuf::from).collect(),
            };
            wxdragon::call_after(Box::new(move || open_request(request)));
            wxdragon::wake_up_idle();
        });
        // 同梱フォント (エディタの UDEV Gothic・プレビューの Noto Sans JP) を wx の部品から名前で使えるよう
        // このプロセスに登録する。GTK は wx の初期化後でないと登録できないのでここで、ウィンドウを作る前に。
        // Windows は main の最初に別スレッドで始めてあり、エディタなどを作る直前に待つ (fonts::ensure_registered)
        #[cfg(not(windows))]
        fonts::ensure_registered();
        i18n::set_language(&loaded.general.language);
        settings::set(loaded.clone());
        // ライト / ダーク。最初のウィンドウを作る前に決めておく (後からでも切り替えられるが、
        // 一度ライトで描いてから塗り直すのでちらつく)
        theme::init_ui(&loaded);
        // 調査用: 自前で描くアイコンの見本を書いて終わる (環境変数 TYPBALL_ICON_SHEET)
        if iconsheet::dump_if_requested() {
            std::process::exit(0);
        }
        // Typst の既定フォント (文書が #set text(font:) で指定しないときに使う)
        typball_core::set_default_text(&loaded.preview.font_face, loaded.preview.font_pt().into());
        // フォントの一覧ができたら、それを待って見送っていたプレビューを組む
        preview::watch_engine();

        // セッション (ウィンドウごとのタブの状態) の記録を始める。前回が中断された (落ちた・強制終了・
        // OS のシャットダウン) なら、そのときのウィンドウとタブを開き直し、保存されていなかった文書を戻す
        // (設定によっては、中断されていなくても前回のセッションを開き直す)
        session::start(&session::now());
        startlog::mark("ready for windows");
        let restored = window::restore_at_startup(&loaded, !args.files.is_empty());
        let win = match restored {
            // 開き直したウィンドウがある: 起動時に渡されたファイルはそこへ足す
            Some(win) => {
                let (view, edit) = split_by_mode(args.mode, args.files, &loaded);
                viewer::open(&view);
                window::open_files(&win, &edit);
                Some(win)
            }
            None => open_at_startup(args.mode, args.files, &loaded),
        };
        startlog::mark("windows created");
        // 古いセッションを片付ける (別スレッド)
        session::prune(usize::try_from(loaded.session.keep).unwrap_or(usize::MAX));
        if let (Some(win), Some(e)) = (&win, load_error) {
            win.borrow().frame.set_status_text(
                &tr_args(
                    "status.settings_load_error",
                    &[("backup", settings::BROKEN_FILE_NAME), ("error", &e)],
                ),
                0,
            );
        }
        // 前回の更新で残ったダウンロードを片付け、間隔が空いていれば新しい版を確認する (別スレッド)
        std::thread::spawn(update::cleanup_downloads);
        if let Some(win) = &win {
            update_dialog::check_on_startup(win);
        }
        // 後から起動した Typball からの要求を受ける。受信スレッドから GUI スレッドへ渡す
        if let Some(server) = server {
            server.listen(|request| {
                wxdragon::call_after(Box::new(move || open_request(request)));
                // call_after の中身はアイドル時に実行されるので、何も起きていないアプリを起こす
                wxdragon::wake_up_idle();
            });
        }
    });
    // サイトモードで起動した開発サーバー (子プロセス) は親が終わっても残るので、ここで止める
    site::stop_all();
}

/// ファイルを、プレビューウィンドウで開くものとエディタで開くものに分ける
/// (`--edit` / `--view` が無ければ形式ごとの設定 `open_mode` に従う)
fn split_by_mode(
    mode: Option<OpenMode>,
    files: Vec<PathBuf>,
    settings: &Settings,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    files.into_iter().partition(|p| {
        mode.unwrap_or_else(|| FileType::from_path(p).open_mode(settings)) == OpenMode::Viewer
    })
}

/// 起動時にファイルを開く。エディタのウィンドウを作ったらそれを返す (プレビューウィンドウだけなら None)。
///
/// 渡されたファイルが 1 つも開けなかったときは、最後のタブを閉じたときの設定 (`[general] last_tab`) に従う:
/// 空のタブのエディタで起動するか、何も開かずに終了する (None。ウィンドウが 1 つも残らないので wx が終わる)
fn open_at_startup(
    mode: Option<OpenMode>,
    files: Vec<PathBuf>,
    settings: &Settings,
) -> Option<WindowRef> {
    let (view, edit) = split_by_mode(mode, files, settings);
    if edit.is_empty() && !view.is_empty() {
        // プレビューだけ: 1 つでも開けたらエディタは出さない
        if viewer::open(&view) > 0 {
            return None;
        }
        return window::create_after_failure();
    }
    viewer::open(&view);
    // ファイルが無ければ既定の形式の新規タブ (形式ごとの雛形) を 1 つ開く
    window::create_with_files(&edit)
}

/// 後から起動した Typball から渡された要求を開く (GUI スレッド)。エディタで開くファイルは最後に
/// アクティブだったウィンドウのタブに入れ、そのウィンドウを前面に出す。ファイル無しの要求
/// (Typball をもう一度起動しただけ) はウィンドウを前面に出すだけ
fn open_request(request: Request) {
    let settings = settings::get();
    let (view, edit) = split_by_mode(request.mode, request.files, &settings);
    for path in &view {
        if let Some(v) = viewer::open_one(path) {
            window::bring_to_front(&v.frame);
        }
    }
    if edit.is_empty() && !view.is_empty() {
        return;
    }
    let win = match window::active_window() {
        Some(win) => {
            window::open_files(&win, &edit);
            win
        }
        // 1 つも開けず、設定でウィンドウを閉じたときは何も残らない (プレビューウィンドウだけが続く)
        None => match window::create_with_files(&edit) {
            Some(win) => win,
            None => return,
        },
    };
    let frame = win.borrow().frame;
    window::bring_to_front(&frame);
}
