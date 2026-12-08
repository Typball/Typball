//! アプリ設定
//!
//! 設定は TOML ファイル 1 つに保存する ([`path`] を参照)。
//! 構造体に `#[serde(default)]` を付けてあるので、古いファイルに無い項目は既定値で埋まり、
//! 知らない項目は無視される。したがって項目を追加・削除してもファイルの移行作業は不要。
//!
//! 設定項目を増やす手順:
//! 1. 該当セクションの構造体にフィールドを足し、`Default` に既定値を書く
//! 2. `settings_dialog.rs` の該当ページにウィジェットと読み取りクロージャを足す
//! 3. 値を使う側 (`main.rs` の `apply_settings` など) で参照する

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::filetype::FileType;

use serde::{Deserialize, Serialize};

/// 設定ファイル名。実行ファイルと同じフォルダにこの名前のファイルがあればそれを優先する
/// (ポータブル運用・設定移行用)。
pub const FILE_NAME: &str = "Settings.toml";

/// 読めなかった設定ファイルの写しの名前 (設定ファイルと同じフォルダ。[`Settings::load`])
pub const BROKEN_FILE_NAME: &str = "Settings.broken.toml";

/// 設定ディレクトリ名 (OS の設定フォルダ配下)
const APP_DIR: &str = "Typball";

/// 数値の設定の範囲 (下限, 上限)。設定画面の入力欄と、値を使う側の丸めで同じ範囲を使う。
/// Settings.toml は手で書けるので、構造体の値はこの範囲に入っているとは限らない: 使う側は
/// `Editor::font_pt` などの読み取り用のメソッドを通すこと (保存してある値は書き換えない)
pub mod range {
    pub type Range = (i32, i32);

    /// フォントのサイズ (pt)
    pub const FONT_SIZE: Range = (6, 72);
    /// ペイン (アウトライン・コンソール) の文字の大きさ (pt)。上限は UI フォント (theme::ui_font) と同じ
    pub const PANE_FONT_SIZE: Range = (6, 24);
    /// タブ幅 (半角の文字数)
    pub const TAB_WIDTH: Range = (1, 16);
    /// 行間 (px)
    pub const LINE_SPACING: Range = (0, 40);
    /// 折り返しの文字数
    pub const WRAP_COLUMN: Range = (10, 1000);
    /// 自動で記録したセッションを残す数
    pub const SESSION_KEEP: Range = (0, 1000);
    /// 更新の確認の間隔 (時間)
    pub const UPDATE_INTERVAL_HOURS: Range = (1, 24 * 30);
    /// ファイルの大きさの上限 (MB)
    pub const FILE_MB: Range = (0, 100_000);

    /// `value` を範囲に丸める
    pub fn clamp(value: i32, range: Range) -> i32 {
        value.clamp(range.0, range.1)
    }

    /// 符号なしの設定値を、入力欄 (SpinCtrl は i32) に入れる値にする。範囲を超える値は上限に丸める
    /// (`as i32` だと 2^31 以上が負になり、入力欄が 0 = 無制限に直してしまう)
    pub fn clamp_u32(value: u32, range: Range) -> i32 {
        clamp(i32::try_from(value).unwrap_or(i32::MAX), range)
    }
}

const BYTES_PER_MB: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub general: General,
    pub editor: Editor,
    pub files: Files,
    pub filetypes: FileTypes,
    pub panes: PaneLayout,
    pub preview: Preview,
    pub update: Update,
    pub window: Window,
    pub instance: Instance,
    pub export: Export,
    pub session: SessionOptions,
}

/// 配色 (ウィンドウ・エディタ・プレビューで別々に選ぶ)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// OS の設定 (アプリのモード) に従う
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Self::System, Self::Light, Self::Dark];
}

/// Typball をもう一度起動したとき (関連付けのダブルクリックなど) にどうするか
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstanceMode {
    /// 先に動いている Typball にファイルを渡して、そちらで開く (`instance.rs`)
    #[default]
    Single,
    /// 起動のたびに別のプロセスになる (タブの移動は同じプロセスのウィンドウ間だけ)
    Multiple,
}

impl InstanceMode {
    pub const ALL: [InstanceMode; 2] = [Self::Single, Self::Multiple];
}

/// 起動のしかた
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Instance {
    pub mode: InstanceMode,
}

/// 起動したときにセッション (ウィンドウごとのタブ) を開き直すか
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRestore {
    /// 開き直さない (未保存だった文書だけは `files.recovery_backup` で戻る)
    Never,
    /// 前回が中断された (落ちた・強制終了・OS のシャットダウン) ときだけ開き直す
    #[default]
    Interrupted,
    /// いつも前回のセッションを開き直す (ファイルを指定して起動したときは、中断されたときだけ)
    Always,
}

impl SessionRestore {
    pub const ALL: [SessionRestore; 3] = [Self::Never, Self::Interrupted, Self::Always];
}

/// セッション (`session.rs`: ウィンドウごとのタブの状態の記録)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionOptions {
    /// 起動したときに開き直すか
    pub restore: SessionRestore,
    /// 自動で記録したセッションを残す数 (古いものから消す)。0 なら終了時に消す
    /// (動いている間は、中断に備えて記録する)。名前を付けて保存したものは数えない
    pub keep: u32,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            restore: SessionRestore::default(),
            keep: 30,
        }
    }
}

/// 更新チャネル
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// タグを打って公開した Release だけ (既定)
    #[default]
    Stable,
    /// 既定ブランチへの push ごとに CI が組んだビルド (固定タグ `nightly` の pre-release) も対象にする
    Nightly,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Self::Stable, Self::Nightly];
}

/// 更新の確認 (GitHub Releases)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    /// 起動時に新しい版があるか確認する
    pub check_on_startup: bool,
    /// 安定版だけか、開発版 (nightly) も受け取るか
    pub channel: Channel,
    /// 確認の間隔 (時間)。前回の確認からこれだけ経っていなければ起動時に確認しない
    pub interval_hours: u32,
    /// 最後に確認した時刻 (UNIX 秒)
    pub last_check: u64,
    /// 「この版はスキップ」を選んだバージョン (その版は起動時に知らせない)
    pub skipped_version: String,
}

impl Default for Update {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            channel: Channel::Stable,
            interval_hours: 24,
            last_check: 0,
            skipped_version: String::new(),
        }
    }
}

/// Markdown のプレビューの方式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkdownMode {
    /// サイト (Hugo など) のプロジェクトの中ならサイトモード、そうでなければ Markdown モード
    #[default]
    Auto,
    /// 常に Markdown を HTML にして表示する (入力に追従)
    Markdown,
    /// 常に開発サーバーの出力を表示する (保存で更新)
    Site,
}

impl MarkdownMode {
    pub const ALL: [MarkdownMode; 3] = [Self::Auto, Self::Markdown, Self::Site];
}

/// プレビューペイン (Markdown / サイトモード) の設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preview {
    /// プレビューの既定フォント: Typst は文書が `#set text(font:)` で指定しないときの既定、Markdown は本文、
    /// プレビューウィンドウのテキスト表示にも使う。既定は同梱の Noto Sans JP
    pub font_face: String,
    /// 同じくサイズ (pt)
    pub font_size: i32,
    /// プレビューのタブ幅 (半角の文字数): プレビューウィンドウのテキスト表示と、Markdown のコードの中のタブ。
    /// エディタのタブ幅 (`[editor] tab_width`) とは別に決める
    pub tab_width: i32,
    pub markdown_mode: MarkdownMode,
    /// 前の版の設定 (開発サーバーのコマンドと URL が 1 組だけだった)。読むだけで、書き出さない。
    /// 既定から変えてあれば、読み込みのときに Hugo の定義の上書きへ移す ([`Preview::migrate`])
    #[serde(skip_serializing)]
    pub site_command: Option<String>,
    #[serde(skip_serializing)]
    pub site_url: Option<String>,
    /// プレビューの配色。Typst は暗いとき明るさを反転して描き、Markdown は CSS を切り替える
    /// (サイトモードはサイト自身の CSS に任せる)
    pub theme: Theme,
    /// Typst のプレビューの倍率: "fit_width" (幅に合わせる) / "fit_page" (ページ全体) / "125" (%)。
    /// プレビューのツールバーで最後に選んだもの
    pub typst_zoom: String,
    /// 静的サイトジェネレーターの定義 (`[preview.generators.hugo]` など)。内蔵の定義 (`site.rs`) と同じ ID なら
    /// 書いた項目だけを上書きし、内蔵に無い ID なら新しい定義になる。テーブルなので、この構造体の最後に置く
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub generators: BTreeMap<String, GeneratorOverride>,
}

/// ジェネレーターの定義の上書き / 追加 (`[preview.generators.<ID>]`)。項目の意味は `site::Generator` と同じ。
/// 書かれていない項目は、内蔵の定義の値 (内蔵に無い ID なら空) のまま
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneratorOverride {
    /// 画面に出す名前 (内蔵に無い ID の定義だけ)
    pub name: Option<String>,
    /// false にすると検出しない
    pub enabled: Option<bool>,
    /// プロジェクトのルートを見分ける条件 (どれか 1 つに当てはまればよい)
    pub detect: Option<Vec<String>>,
    /// 開発サーバーのコマンド。`{port}` `{port2}` `{root}` が置き換わる
    pub command: Option<String>,
    /// WebView に表示する URL。`{port}` が置き換わる
    pub url: Option<String>,
    /// ルート相対の URL を探すフォルダ (プロジェクトのフォルダからの相対)
    pub static_dirs: Option<Vec<String>>,
    /// 「ファイル → URL」の一覧 (CSV) を出すコマンド。空の文字列を書くと、内蔵の定義のコマンドを使わない
    pub pages_command: Option<String>,
    /// ページの URL の規則 (`フォルダ => ひな形`)。空の配列を書くと、内蔵の定義の規則を使わない
    pub page_urls: Option<Vec<String>>,
}

impl Preview {
    /// フォントのサイズ (pt、範囲に丸めた値)
    pub fn font_pt(&self) -> i32 {
        range::clamp(self.font_size, range::FONT_SIZE)
    }

    /// タブ幅 (半角の文字数、範囲に丸めた値)
    pub fn tab_cols(&self) -> i32 {
        range::clamp(self.tab_width, range::TAB_WIDTH)
    }

    /// 前の版の `site_command` / `site_url` を、Hugo の定義の上書きへ移す (前の版が見つけるのは Hugo だけだった)
    fn migrate(&mut self) {
        const OLD_COMMAND: &str = "hugo server -D -N -M --port {port} -s {root}";
        const OLD_URL: &str = "http://localhost:{port}/";
        let command = self.site_command.take().filter(|c| {
            let c = c.trim();
            !c.is_empty() && c != OLD_COMMAND
        });
        let url = self.site_url.take().filter(|u| {
            let u = u.trim();
            !u.is_empty() && u != OLD_URL
        });
        if command.is_none() && url.is_none() {
            return;
        }
        let hugo = self.generators.entry("hugo".to_string()).or_default();
        if hugo.command.is_none() {
            hugo.command = command;
        }
        if hugo.url.is_none() {
            hugo.url = url;
        }
    }
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            font_face: typball_core::EMBEDDED_FONT_FAMILY.to_string(),
            font_size: 12,
            tab_width: 4,
            markdown_mode: MarkdownMode::Auto,
            site_command: None,
            site_url: None,
            theme: Theme::System,
            typst_zoom: "fit_width".to_string(),
            generators: BTreeMap::new(),
        }
    }
}

/// 書き出し (アクション → 書き出し) で最後に選んだ形式と設定
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Export {
    /// Typst の形式: "pdf" / "png" (1 ファイル) / "png_pages" (ページごと) / "svg" / "svg_pages"
    pub typst_format: String,
    /// Markdown の形式: "pdf" / "html"
    pub markdown_format: String,
    /// PDF のバージョン ("1.7" など) と PDF/A ("" = 無し、"a-2b" など)
    pub pdf_version: String,
    pub pdf_a: String,
    pub pdf_ua: bool,
    pub pdf_tagged: bool,
    /// PNG の解像度 (dpi)
    pub png_dpi: u32,
    /// HTML に画像を埋め込む (data: URL)
    pub html_embed_images: bool,
    /// Markdown の PDF の用紙 ("A4" など) と向き
    pub paper: String,
    pub landscape: bool,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            typst_format: "pdf".to_string(),
            markdown_format: "pdf".to_string(),
            pdf_version: "1.7".to_string(),
            pdf_a: String::new(),
            pdf_ua: false,
            pdf_tagged: true,
            png_dpi: 144,
            html_embed_images: true,
            paper: "A4".to_string(),
            landscape: false,
        }
    }
}

/// サイドペインを置く場所
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanePosition {
    Left,
    Right,
    Bottom,
}

impl PanePosition {
    pub const ALL: [PanePosition; 3] = [Self::Left, Self::Right, Self::Bottom];

    /// 左右の縦長の置き場か (下は横長)
    pub fn is_side(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Bottom => 2,
        }
    }
}

/// 下の置き場の幅
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BottomWidth {
    /// エディタの幅 (左右のペインはウィンドウの下端まで伸びる)
    #[default]
    Editor,
    /// ウィンドウの幅 (左右のペインの下にも広がる)
    Window,
}

impl BottomWidth {
    pub const ALL: [BottomWidth; 2] = [Self::Editor, Self::Window];
}

/// アウトラインの見出しの階層の見せ方
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutlineStyle {
    /// 空白で字下げする
    Indent,
    /// 罫線 (├ │ └) でつないで木の形にする
    #[default]
    Tree,
}

impl OutlineStyle {
    pub const ALL: [OutlineStyle; 2] = [Self::Indent, Self::Tree];
}

/// アウトライン・コンソールの文字の大きさの既定 (pt)。UI フォント (9pt) より少し大きくして読みやすくする
pub const DEFAULT_PANE_FONT_SIZE: i32 = 11;

/// ペインの配置 (全ウィンドウ・全タブで共通。ペインのヘッダのメニューから変える)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneLayout {
    pub outline: PanePosition,
    pub preview: PanePosition,
    /// コンソール (Typst のコンパイル結果・Markdown の変換結果・開発サーバーの出力)
    pub console: PanePosition,
    /// 下の置き場をエディタの幅にするか、ウィンドウの幅いっぱいにするか
    pub bottom_width: BottomWidth,
    /// アウトラインの見出しの階層の見せ方 (字下げか、罫線の木か)
    pub outline_style: OutlineStyle,
    /// アウトラインの文字の大きさ (pt)。0 なら UI フォント (OS の既定の GUI フォント) と同じ大きさ。
    /// 既定は [`DEFAULT_PANE_FONT_SIZE`]
    pub outline_font_size: i32,
    /// コンソールの文字の大きさ (pt)。0 なら UI フォントと同じ大きさ
    pub console_font_size: i32,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self {
            outline: PanePosition::Left,
            preview: PanePosition::Right,
            console: PanePosition::Bottom,
            bottom_width: BottomWidth::Editor,
            outline_style: OutlineStyle::Tree,
            outline_font_size: DEFAULT_PANE_FONT_SIZE,
            console_font_size: DEFAULT_PANE_FONT_SIZE,
        }
    }
}

/// 一般
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// 表示言語。"system" で OS に従う。それ以外は locales/ の言語コード ("ja", "en")
    pub language: String,
    /// ウィンドウの最後のタブを閉じたときの動作
    pub last_tab: LastTab,
    /// ウィンドウ (メニュー・タブ・ペイン・ダイアログ) の配色
    pub theme: Theme,
    /// メニューバーの下 (タブの上) にツールバーを表示する。形式によらず全ウィンドウで共通
    pub show_toolbar: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            language: crate::i18n::SYSTEM.to_string(),
            last_tab: LastTab::default(),
            theme: Theme::System,
            show_toolbar: true,
        }
    }
}

/// 最後のタブを閉じたとき
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastTab {
    /// 空のタブを 1 つ開いたままにする
    KeepEmpty,
    /// ウィンドウを閉じる (最後のウィンドウなら Typball が終了する)
    #[default]
    CloseWindow,
}

impl LastTab {
    pub const ALL: [LastTab; 2] = [Self::KeepEmpty, Self::CloseWindow];
}

/// 行番号を表示する位置
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineNumbers {
    None,
    #[default]
    Left,
    Right,
    Both,
}

impl LineNumbers {
    /// 設定ダイアログの選択肢の並び順
    pub const ALL: [LineNumbers; 4] = [Self::None, Self::Left, Self::Right, Self::Both];

    pub fn left(self) -> bool {
        matches!(self, Self::Left | Self::Both)
    }

    pub fn right(self) -> bool {
        matches!(self, Self::Right | Self::Both)
    }
}

/// 行の折り返し
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wrap {
    /// 折り返さない (横スクロール)
    None,
    /// ウィンドウの右端で折り返す
    #[default]
    Window,
    /// 指定した文字数 (`wrap_column`) で折り返す
    Column,
}

impl Wrap {
    pub const ALL: [Wrap; 3] = [Self::None, Self::Window, Self::Column];
}

/// 自動インデント: Enter で改行したときに、新しい行の先頭へ入れる字下げの決め方 (決めるのは `indent.rs`)。
/// 決め方を足すときは、ここと `ALL`・`indent::for_new_line`・設定画面の文言 (`settings.editor.auto_indent_*`) に足す
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoIndent {
    /// 字下げを入れない
    None,
    /// 前の行 (改行した行) と同じ字下げを入れる
    #[default]
    Keep,
}

impl AutoIndent {
    /// 設定画面に並べる順
    pub const ALL: [AutoIndent; 2] = [Self::None, Self::Keep];
}

/// 保存したとき、編集した行の強調をどうするか
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedChanges {
    /// 太字をやめ、色を変えて残す (保存前の編集行と区別できる)
    #[default]
    Keep,
    /// 強調を消す
    Clear,
}

/// Backspace でキャレットの前のスペースを消すときの動作 (スペース以外はいつも 1 文字ずつ)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backspace {
    /// いつも 1 個ずつ消す
    Char,
    /// キャレットがタブ位置 (タブ幅の倍数の桁) にあり、その前がタブ幅ぶんスペースだけのときに限り、
    /// そのタブ幅ぶんをまとめて消す (Tab キーで入れた 1 区切りだけを戻す)。文字の後ろを埋めている
    /// スペース (表の桁そろえなど) は 1 個ずつ
    #[default]
    SoftTab,
    /// キャレットがタブ位置にあるときだけ、続いているスペースをタブ幅ぶんまでまとめて消す
    TabStop,
    /// 前のタブ位置からキャレットまでがスペースだけのとき、そこまでまとめて消す。途中に文字があれば
    /// (タブ位置の区切りの中にスペースがそろっていなければ) 1 個ずつ
    FullTabStop,
    /// 前のタブ位置まで、続いているスペースをまとめて消す (途中に文字があれば、その文字の後ろまで)
    ToTabStop,
    /// 行頭の字下げの中にあるときだけ、前のタブ位置までまとめて消す
    Indent,
}

impl Backspace {
    /// 設定画面の選択肢の並び
    pub const ALL: [Backspace; 6] = [
        Self::Char,
        Self::SoftTab,
        Self::TabStop,
        Self::FullTabStop,
        Self::ToTabStop,
        Self::Indent,
    ];

    /// まとめて消すスペースの数。0 ならふつうの Backspace (1 文字) にする。
    /// `col` はキャレットの桁、`spaces` はキャレットの直前に続くスペースの数、`in_indent` は
    /// 行頭からキャレットまでが空白 (スペースとタブ) だけかどうか、`tab` はタブ幅
    pub fn count(self, col: usize, spaces: usize, in_indent: bool, tab: usize) -> usize {
        let tab = tab.max(1);
        if col == 0 {
            return 0;
        }
        // 前のタブ位置までの桁数 (ちょうどタブ位置にあればタブ幅)
        let to_stop = col - (col - 1) / tab * tab;
        let count = match self {
            Backspace::Char => 0,
            Backspace::SoftTab if col % tab == 0 && spaces >= tab => tab,
            Backspace::SoftTab => 0,
            Backspace::TabStop if col % tab == 0 => spaces.min(tab),
            Backspace::TabStop => 0,
            Backspace::FullTabStop if spaces >= to_stop => to_stop,
            Backspace::FullTabStop => 0,
            Backspace::ToTabStop => spaces.min(to_stop),
            Backspace::Indent if in_indent => spaces.min(to_stop),
            Backspace::Indent => 0,
        };
        // 1 個ならふつうの Backspace と同じ
        if count < 2 {
            0
        } else {
            count
        }
    }
}

/// ルーラーでのタブ位置 (タブ幅ごとの桁) の示し方
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulerTabs {
    /// 示さない (目盛りだけ)
    None,
    /// タブ位置に小さな下向きの矢印を付ける。"bold" (目盛りを太くする) は一度作ってやめた選択肢で、
    /// 設定ファイルに残っていても読めるように、矢印として受け付ける
    #[default]
    #[serde(alias = "bold")]
    Arrow,
}

impl RulerTabs {
    /// 設定画面の選択肢の並び
    pub const ALL: [RulerTabs; 2] = [Self::None, Self::Arrow];
}

/// エディタ
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editor {
    pub font_face: String,
    pub font_size: i32,
    /// 行間: 1 行の高さに足す px (拡大率 100% のとき)。0 でフォントの行の高さのまま
    pub line_spacing: i32,
    /// タブ幅 (半角の文字数)
    pub tab_width: i32,
    /// Tab キーでタブ文字を入力する。false ならタブ位置までのスペースを入力する
    pub use_tabs: bool,
    /// Backspace でスペースを消すときの動作
    /// ("char" / "soft_tab" / "tab_stop" / "full_tab_stop" / "to_tab_stop" / "indent")
    pub backspace: Backspace,
    /// 自動インデント: Enter で改行したときの字下げ ("none" = 入れない / "keep" = 前の行に従う)
    pub auto_indent: AutoIndent,
    /// 行の折り返し ("none" / "window" / "column")
    pub wrap: Wrap,
    /// `wrap = "column"` のときの 1 行の文字数 (半角の数字の幅で数える)
    pub wrap_column: i32,
    /// 行番号の位置 ("none" / "left" / "right" / "both")
    pub line_numbers: LineNumbers,
    /// 開いてから編集した行を強調する (行番号を太字にし、端に帯を出す)。
    /// ダイアログでは `saved_changes` と合わせて 1 つの選択肢 (変更行の強調) にしている
    pub highlight_changes: bool,
    /// 保存したときの編集行の強調 ("keep" = 色を変えて残す / "clear" = 消す)。
    /// 強調しないときも値は残す (メニューで強調を入れ直したときに戻る)
    pub saved_changes: SavedChanges,
    /// エディタ上部に文字位置のルーラーを表示する
    pub show_ruler: bool,
    /// ルーラーでのタブ位置の示し方 ("none" / "arrow")
    pub ruler_tabs: RulerTabs,
    /// 改行を矢印で表示する (CRLF は折れた矢印、LF は ↓、CR は ←)。新規文書の改行コードと違うものは色を変える
    pub show_eol: bool,
    /// ファイルの終わりに [EOF] を表示する
    pub show_eof: bool,
    /// 空白・タブ・全角空白を記号で表示する
    pub show_whitespace: bool,
    /// エディタ (本文・行番号・ルーラー) の配色
    pub theme: Theme,
}

/// 既定のエディタフォント: 同梱の UDEV Gothic (日本語対応の等幅で、半角と全角が 1:2。どの OS でも同じ)。
/// 同梱の Noto Sans JP はプレビュー側の既定 (`Preview::font_face`)
pub const DEFAULT_FONT_FACE: &str = crate::fonts::EDITOR_FONT_FAMILY;

impl Editor {
    /// フォントのサイズ (pt、範囲に丸めた値)
    pub fn font_pt(&self) -> i32 {
        range::clamp(self.font_size, range::FONT_SIZE)
    }

    /// タブ幅 (半角の文字数、範囲に丸めた値)
    pub fn tab_cols(&self) -> i32 {
        range::clamp(self.tab_width, range::TAB_WIDTH)
    }

    /// タブ幅 (桁の計算用。[`Editor::tab_cols`] と同じ値)
    pub fn tab_stop(&self) -> usize {
        usize::try_from(self.tab_cols()).unwrap_or(1)
    }

    /// 行間 (px、範囲に丸めた値)
    pub fn spacing_px(&self) -> i32 {
        range::clamp(self.line_spacing, range::LINE_SPACING)
    }

    /// 折り返しの文字数 (範囲に丸めた値)
    pub fn wrap_cols(&self) -> i32 {
        range::clamp(self.wrap_column, range::WRAP_COLUMN)
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font_face: DEFAULT_FONT_FACE.to_string(),
            font_size: 12,
            line_spacing: 1,
            tab_width: 4,
            use_tabs: false,
            backspace: Backspace::SoftTab,
            auto_indent: AutoIndent::Keep,
            wrap: Wrap::Window,
            wrap_column: 80,
            line_numbers: LineNumbers::Left,
            show_eol: true,
            show_eof: true,
            show_whitespace: true,
            highlight_changes: true,
            saved_changes: SavedChanges::Keep,
            show_ruler: true,
            ruler_tabs: RulerTabs::Arrow,
            theme: Theme::System,
        }
    }
}

/// [`EditorOverride`] を作る。項目は [`Editor`] と同じ名前・同じ型で、どれも「書かれていなければ全体の設定のまま」
macro_rules! editor_override {
    ($($field:ident: $ty:ty),* $(,)?) => {
        /// 種別ごとのエディタ設定の上書き (`[filetypes.md.editor]` など)。
        ///
        /// 「設定 → エディタ」の値 ([`Editor`]) は既定値として働き、ここに書かれた項目だけが、その種別のタブで
        /// 既定値に勝つ (Markdown だけタブ幅を 2 にする、など)。配色 (`theme`) は種別ごとには変えられない。
        /// 項目を足すときは、下の `editor_override!` に 1 行足す (設定画面の欄は settings_dialog.rs の `EditorForm`)
        #[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
        #[serde(default)]
        pub struct EditorOverride {
            $(pub $field: Option<$ty>,)*
        }

        impl EditorOverride {
            /// 上書きされている項目を `editor` に入れる
            pub fn apply(&self, editor: &mut Editor) {
                $(if let Some(value) = &self.$field {
                    editor.$field = value.clone();
                })*
            }

            /// 何も上書きしていないか
            pub fn is_empty(&self) -> bool {
                true $(&& self.$field.is_none())*
            }

            /// `before` から `after` へ変わった項目を書き戻す: 上書きされている項目は上書きへ、
            /// そうでない項目は全体の設定 (`base`) へ
            fn absorb(&mut self, base: &mut Editor, before: &Editor, after: &Editor) {
                $(if after.$field != before.$field {
                    if self.$field.is_some() {
                        self.$field = Some(after.$field.clone());
                    } else {
                        base.$field = after.$field.clone();
                    }
                })*
            }
        }
    };
}

editor_override! {
    font_face: String,
    font_size: i32,
    line_spacing: i32,
    tab_width: i32,
    use_tabs: bool,
    backspace: Backspace,
    auto_indent: AutoIndent,
    wrap: Wrap,
    wrap_column: i32,
    line_numbers: LineNumbers,
    highlight_changes: bool,
    saved_changes: SavedChanges,
    show_ruler: bool,
    ruler_tabs: RulerTabs,
    show_eol: bool,
    show_eof: bool,
    show_whitespace: bool,
}

/// ファイルの開き方・保存のしかた
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    /// 新規タブ (Ctrl+N) で作る形式の拡張子 ("txt" / "md" / "typ")
    pub default_filetype: String,
    /// 開いているファイルが外部で変更されたときの動作
    pub external_change: ExternalChange,
    /// 新規文書の名前に連番を付ける ("無題-1.txt")。false なら "無題.txt"
    pub untitled_numbering: bool,
    /// 新規文書の文字コード (`fileio::Encoding::id`: "utf-8" / "utf-8-bom" / "shift_jis" ...)
    pub default_encoding: String,
    /// 新規文書 (と、改行の無いファイル) の改行コード: "auto" (この OS の標準) / "crlf" / "lf" / "cr"
    pub default_line_ending: String,
    /// UTF-8 として読めないファイルの文字コード。"auto" なら内容から推定する
    pub fallback_encoding: String,
    /// この大きさ (MB) を超えるファイルは確認してから、色分け・編集行の強調・アウトライン・
    /// プレビューを止めて開く
    pub large_file_mb: u32,
    /// この大きさ (MB) を超えるファイルは開かない (メモリを使い切って落ちるのを防ぐ)
    pub max_file_mb: u32,
    /// 文書と書き出しの保存のしかた (一時ファイルと入れ替える / 直接書き込む)
    pub save_method: SaveMethod,
    /// 未保存の文書を数秒ごとにスナップショットし、落ちたときに次の起動で復元する
    pub recovery_backup: bool,
}

impl Files {
    /// 新規文書の改行コード (`default_line_ending`。"auto" や読めない値ならこの OS の標準)
    pub fn line_ending(&self) -> crate::fileio::LineEnding {
        crate::fileio::LineEnding::parse(&self.default_line_ending)
            .unwrap_or_else(crate::fileio::LineEnding::platform)
    }

    /// 開くのを断る大きさ (バイト。`max_file_mb`)。0 = 無制限なら None
    pub fn max_file_bytes(&self) -> Option<u64> {
        mb_to_bytes(self.max_file_mb)
    }

    /// 軽量モードで開く大きさ (バイト。`large_file_mb`)。0 = 無効なら None
    pub fn large_file_bytes(&self) -> Option<u64> {
        mb_to_bytes(self.large_file_mb)
    }
}

/// MB の設定値 → バイト数 (0 は「無し」)。u64 に広げてから掛けるので、どの値でもあふれない
fn mb_to_bytes(mb: u32) -> Option<u64> {
    (mb > 0).then(|| u64::from(mb) * BYTES_PER_MB)
}

impl Default for Files {
    fn default() -> Self {
        Self {
            default_filetype: "txt".to_string(),
            external_change: ExternalChange::Ask,
            untitled_numbering: true,
            default_encoding: "utf-8".to_string(),
            default_line_ending: "auto".to_string(),
            fallback_encoding: "auto".to_string(),
            large_file_mb: 16,
            max_file_mb: 256,
            save_method: SaveMethod::Atomic,
            recovery_backup: true,
        }
    }
}

/// 開いているファイルが外部で変更されたときの動作
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalChange {
    /// 確認ダイアログを出す
    #[default]
    Ask,
    /// 黙って読み直す (未保存の編集があるときだけ確認する)
    Reload,
    /// 読み直さない (ステータスバーに知らせるだけ)
    Ignore,
}

impl ExternalChange {
    pub const ALL: [ExternalChange; 3] = [Self::Ask, Self::Reload, Self::Ignore];
}

/// 文書を保存するときの書き込み方
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SaveMethod {
    /// 同じフォルダの一時ファイルに書いてから元のファイルと入れ替える (途中で失敗しても元が残る)
    #[default]
    Atomic,
    /// 元のファイルに直接書き込む (保存先のフォルダに一時ファイルを作らない)
    Direct,
}

impl SaveMethod {
    pub const ALL: [SaveMethod; 2] = [Self::Atomic, Self::Direct];

    /// `fileio::write_with` に渡す値
    pub fn atomic(self) -> bool {
        self == Self::Atomic
    }
}

/// 種別ごとに、タブを開いたときにどのペイン・バーを出すか (解決済みの値)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Panes {
    pub show_outline: bool,
    pub show_preview: bool,
    /// コンソール (コンパイラ / 変換の出力)
    pub show_console: bool,
    /// アクションバー (太字・見出し・PDF 書き出しなどのアイコン)
    pub show_actionbar: bool,
    /// エディタをスクロールしたらプレビューも追従させる (今は Markdown のプレビューだけが対応)
    pub sync_scroll_to_preview: bool,
    /// プレビューをスクロールしたらエディタも追従させる (エディタを動かしたくないときは切る)
    pub sync_scroll_to_editor: bool,
}

/// ファイルを渡されて起動したとき (関連付けのダブルクリック、`Typball.exe ファイル`) の開き方。
/// コマンドラインの `--edit` / `--view` はこの設定より優先する
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenMode {
    /// エディタのタブで開く
    #[default]
    Editor,
    /// エディタ無しのプレビューウィンドウ (`viewer.rs`) で開く
    Viewer,
}

/// ペインの置き場の大きさ (px)。左右の置き場は幅、下は高さ。分割線を動かすと形式ごとに保存される
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneSizes {
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Default for PaneSizes {
    fn default() -> Self {
        Self {
            left: 200,
            right: 460,
            bottom: 110,
        }
    }
}

impl PaneSizes {
    /// `PanePosition::index` の順 (左 / 右 / 下)
    pub fn as_array(self) -> [i32; 3] {
        [self.left, self.right, self.bottom]
    }

    pub fn from_array(sizes: [i32; 3]) -> Self {
        Self {
            left: sizes[0],
            right: sizes[1],
            bottom: sizes[2],
        }
    }
}

/// 設定ファイル上の種別ごとの設定 (`[filetypes.typ]` など)。ペインの項目は書かれていなければ (None)
/// 種別ごとの既定値 (`FileType::default_panes`) になるので、一部だけ書いても他の既定が消えない
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanesOverride {
    pub show_outline: Option<bool>,
    pub show_preview: Option<bool>,
    pub show_console: Option<bool>,
    pub show_actionbar: Option<bool>,
    pub sync_scroll_to_preview: Option<bool>,
    pub sync_scroll_to_editor: Option<bool>,
    /// ファイルを渡されて起動したときの開き方 (エディタ / プレビューウィンドウ)。None なら形式ごとの既定
    /// (`FileType::default_open_mode`: プレビューのある形式と図はプレビューウィンドウ)
    pub open_mode: Option<OpenMode>,
    /// ペインの置き場の大きさ (分割線を動かすと保存される。ダイアログには出ない)
    pub pane_sizes: PaneSizes,
    /// 新しいファイル (Ctrl+N、起動時の新規タブ) の雛形。None なら言語ごとの既定 (`FileType::default_template`)
    pub template: Option<String>,
    /// この種別だけのエディタ設定 (`[filetypes.md.editor]`)。書かれた項目だけが全体の設定に勝つ
    #[serde(skip_serializing_if = "EditorOverride::is_empty")]
    pub editor: EditorOverride,
}

impl PanesOverride {
    pub fn resolve(self, defaults: Panes) -> Panes {
        Panes {
            show_outline: self.show_outline.unwrap_or(defaults.show_outline),
            show_preview: self.show_preview.unwrap_or(defaults.show_preview),
            show_console: self.show_console.unwrap_or(defaults.show_console),
            show_actionbar: self.show_actionbar.unwrap_or(defaults.show_actionbar),
            sync_scroll_to_preview: self
                .sync_scroll_to_preview
                .unwrap_or(defaults.sync_scroll_to_preview),
            sync_scroll_to_editor: self
                .sync_scroll_to_editor
                .unwrap_or(defaults.sync_scroll_to_editor),
        }
    }

    /// ダイアログで決めたペインの表示をすべて明示的に保存する。ダイアログに無い項目 (開き方・大きさ) は
    /// `base` (今の値) のまま
    pub fn explicit(panes: Panes, base: PanesOverride) -> Self {
        Self {
            show_outline: Some(panes.show_outline),
            show_preview: Some(panes.show_preview),
            show_console: Some(panes.show_console),
            show_actionbar: Some(panes.show_actionbar),
            sync_scroll_to_preview: Some(panes.sync_scroll_to_preview),
            sync_scroll_to_editor: Some(panes.sync_scroll_to_editor),
            ..base
        }
    }
}

/// ファイル種別ごとの設定 (拡張子名のテーブル: [filetypes.typ] など)
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTypes {
    pub txt: PanesOverride,
    pub md: PanesOverride,
    pub typ: PanesOverride,
    /// 図 (.tbdg)。ペインは無いので、使うのは開き方くらい
    pub tbdg: PanesOverride,
}

/// メインウィンドウの位置とサイズ (終了時に保存し、次回起動時に復元する。winplace.rs)
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// 幅と高さは DIP (拡大率 100% 換算)。復元時に置き先のモニターの拡大率で換算する。
    /// 未保存 (初回起動) なら None: 置き先のモニターの作業領域の縦横半分にする
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// 画面の座標 (実ピクセル)。未保存なら None (画面中央に出す)
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
}

/// 設定ファイルのパス。
/// 1. 実行ファイルと同じフォルダの `Settings.toml` があればそれ (ポータブル)
/// 2. なければ OS の設定フォルダ (`%APPDATA%\Typball`, `~/.config/Typball`,
///    `~/Library/Application Support/Typball`) の `Settings.toml`
pub fn path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let portable = dir.join(FILE_NAME);
            if portable.is_file() {
                return portable;
            }
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DIR)
        .join(FILE_NAME)
}

impl Settings {
    /// この種別のタブで有効なエディタ設定 (全体の設定に、種別ごとの上書きを重ねたもの)
    pub fn editor_for(&self, filetype: FileType) -> Editor {
        let mut editor = self.editor.clone();
        filetype.overrides(self).editor.apply(&mut editor);
        editor
    }

    /// `editor` を、この種別のタブで有効な値に入れ替えた設定。**読むためだけに使う** (これを保存したり
    /// [`set`] したりすると、上書きの値が全体の設定に入ってしまう)。2 回通しても結果は同じ
    pub fn for_filetype(mut self, filetype: FileType) -> Settings {
        self.editor = self.editor_for(filetype);
        self
    }

    /// エディタ設定を変える (表示メニューの「折り返し」など)。`filetype` のタブで有効な値を `change` に渡し、
    /// 変わった項目を、その種別で上書きされていれば上書きへ、そうでなければ全体の設定へ書く。
    /// どちらに書いても、いま見ているタブの表示は変わる
    pub fn change_editor_for(
        &mut self,
        filetype: Option<FileType>,
        change: impl FnOnce(&mut Editor),
    ) {
        let Some(filetype) = filetype else {
            change(&mut self.editor);
            return;
        };
        let before = self.editor_for(filetype);
        let mut after = before.clone();
        change(&mut after);
        let mut overrides = filetype.overrides(self).editor;
        overrides.absorb(&mut self.editor, &before, &after);
        filetype.overrides_mut(self).editor = overrides;
    }

    /// 設定ファイルの中身を読む (前の版の項目は今の形に直す)
    pub fn parse(text: &str) -> Result<Settings, toml::de::Error> {
        let mut s = toml::from_str::<Settings>(text)?;
        s.preview.migrate();
        Ok(s)
    }

    /// ファイルから読み込む。ファイルが無ければ既定値。
    /// 壊れていて読めない場合は既定値と一緒にエラーメッセージを返す (上書き保存で復旧できる)。
    /// 読めなかったファイルは [`BROKEN_FILE_NAME`] に写しておく: 型の範囲を超える数が 1 つあるだけでも
    /// 全体が既定値になり、その既定値は操作のついで (更新の確認の時刻・ウィンドウの位置) にすぐ保存されるので、
    /// 写しが無いと利用者の設定がすべて消える
    pub fn load() -> (Settings, Option<String>) {
        let path = path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match Settings::parse(&text) {
                Ok(s) => (s, None),
                Err(e) => {
                    let _ = std::fs::copy(&path, path.with_file_name(BROKEN_FILE_NAME));
                    (Settings::default(), Some(e.to_string()))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), None),
            Err(e) => (Settings::default(), Some(e.to_string())),
        }
    }

    /// ファイルに保存する (ディレクトリが無ければ作る)
    pub fn save(&self) -> Result<(), String> {
        let path = path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let text = format!(
            "# Typball settings (https://github.com/Typball/Typball)\n\
             # 無い項目は既定値になります。このファイルをコピーすれば設定を移行できます。\n\n{body}"
        );
        crate::fileio::write(&path, text.as_bytes()).map_err(|e| e.to_string())
    }
}

thread_local! {
    static CURRENT: RefCell<Settings> = RefCell::new(Settings::default());
}

/// 現在有効な設定のコピーを返す
pub fn get() -> Settings {
    CURRENT.with(|c| c.borrow().clone())
}

/// 現在有効な設定を置き換える (保存はしない)
pub fn set(s: Settings) {
    CURRENT.with(|c| *c.borrow_mut() = s);
}

/// 現在有効な設定を置き換えて、ファイルにも保存する。保存の失敗は知らせない (操作のついでに覚える
/// 項目用: ペインの配置・倍率・確認した時刻など。次に設定画面で保存すれば書かれる)
pub fn store(s: &Settings) {
    set(s.clone());
    let _ = s.save();
}

/// 現在有効な設定を `change` で書き換え、変わっていれば [`store`] する。書き換えた後の設定を返す。
/// `change` には設定のコピーを渡すので、中で [`get`] を呼んでもよい
pub fn update(change: impl FnOnce(&mut Settings)) -> Settings {
    let before = get();
    let mut after = before.clone();
    change(&mut after);
    if after != before {
        store(&after);
    }
    after
}

/// 設定ファイルのあるフォルダ (セッションやスナップショットもこの下に置く)
pub fn dir() -> PathBuf {
    path()
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手で書いた範囲外の値は、使うときに丸める (保存してある値は変えない)
    #[test]
    fn out_of_range_numbers_are_clamped_when_read() {
        let s = Settings::parse(
            "[editor]\nfont_size = -3\ntab_width = 0\nline_spacing = 9999\nwrap_column = 1\n\
             [preview]\nfont_size = 100000\ntab_width = -1\n",
        )
        .unwrap();
        assert_eq!(s.editor.font_size, -3);
        assert_eq!(s.editor.font_pt(), 6);
        assert_eq!((s.editor.tab_cols(), s.editor.tab_stop()), (1, 1));
        assert_eq!(s.editor.spacing_px(), 40);
        assert_eq!(s.editor.wrap_cols(), 10);
        assert_eq!((s.preview.font_pt(), s.preview.tab_cols()), (72, 1));
        let d = Settings::default();
        assert_eq!(d.editor.font_pt(), d.editor.font_size);
        assert_eq!(d.editor.tab_cols(), d.editor.tab_width);
        assert_eq!(d.preview.font_pt(), d.preview.font_size);
    }

    /// MB の上限はどの値でもあふれず、0 は「無し」
    #[test]
    fn file_size_limits_in_bytes() {
        let mut files = Files::default();
        assert_eq!(files.max_file_bytes(), Some(256 * 1024 * 1024));
        assert_eq!(files.large_file_bytes(), Some(16 * 1024 * 1024));
        files.max_file_mb = 0;
        files.large_file_mb = u32::MAX;
        assert_eq!(files.max_file_bytes(), None);
        assert_eq!(
            files.large_file_bytes(),
            Some(u64::from(u32::MAX) * 1024 * 1024)
        );
        // 入力欄 (i32) に入れる値: 範囲を超える値は上限に丸める (負に回り込ませない)
        assert_eq!(range::clamp_u32(u32::MAX, range::FILE_MB), 100_000);
        assert_eq!(range::clamp_u32(1 << 31, range::FILE_MB), 100_000);
        assert_eq!(range::clamp_u32(256, range::FILE_MB), 256);
        assert_eq!(range::clamp_u32(0, range::UPDATE_INTERVAL_HOURS), 1);
    }

    #[test]
    fn editor_override_wins_only_where_written() {
        let mut s = Settings::default();
        s.editor.tab_width = 4;
        s.editor.wrap_column = 100;
        s.filetypes.md.editor.tab_width = Some(2);
        assert_eq!(s.editor_for(FileType::Md).tab_width, 2);
        assert_eq!(s.editor_for(FileType::Md).wrap_column, 100);
        assert_eq!(s.editor_for(FileType::Typ).tab_width, 4);
        // 読むための設定は、2 回通しても同じ
        let once = s.clone().for_filetype(FileType::Md);
        assert_eq!(once.clone().for_filetype(FileType::Md), once);
        assert_eq!(once.editor.tab_width, 2);
    }

    #[test]
    fn editor_override_round_trips_and_is_omitted_when_empty() {
        let mut s = Settings::default();
        let plain = toml::to_string_pretty(&s).unwrap();
        assert!(!plain.contains("[filetypes.md.editor]"), "{plain}");
        s.filetypes.md.editor.tab_width = Some(2);
        s.filetypes.md.editor.use_tabs = Some(true);
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("[filetypes.md.editor]"), "{text}");
        assert!(!text.contains("[filetypes.typ.editor]"), "{text}");
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back, s);
        // 手で一部だけ書いた設定も読める
        let partial: Settings =
            toml::from_str("[filetypes.txt.editor]\nwrap = \"none\"\n").unwrap();
        assert_eq!(partial.filetypes.txt.editor.wrap, Some(Wrap::None));
        assert_eq!(partial.editor_for(FileType::Txt).wrap, Wrap::None);
        assert_eq!(
            partial.editor_for(FileType::Md).wrap,
            Settings::default().editor.wrap
        );
    }

    #[test]
    fn changing_an_editor_setting_goes_to_the_override_when_there_is_one() {
        let mut s = Settings::default();
        s.editor.show_ruler = true;
        s.editor.wrap = Wrap::Window;
        s.filetypes.md.editor.wrap = Some(Wrap::None);
        // Markdown のタブで折り返しを変える: 上書きされている項目なので、上書きが変わる
        s.change_editor_for(Some(FileType::Md), |e| e.wrap = Wrap::Column);
        assert_eq!(s.filetypes.md.editor.wrap, Some(Wrap::Column));
        assert_eq!(s.editor.wrap, Wrap::Window);
        // ルーラーは上書きされていないので、全体の設定が変わる
        s.change_editor_for(Some(FileType::Md), |e| e.show_ruler = !e.show_ruler);
        assert!(!s.editor.show_ruler);
        assert_eq!(s.filetypes.md.editor.show_ruler, None);
        // タブが無いときは全体の設定
        s.change_editor_for(None, |e| e.wrap = Wrap::None);
        assert_eq!(s.editor.wrap, Wrap::None);
    }

    #[test]
    fn backspace_modes_remove_spaces_up_to_a_tab_stop() {
        use Backspace::*;
        // (桁, 直前のスペースの数, 行頭の字下げの中か) → タブ幅 4 でまとめて消す数
        // 並びは [Char, SoftTab, TabStop, FullTabStop, ToTabStop, Indent]
        let cases = [
            // 4 桁目・スペース 4 個・字下げの中
            ((4, 4, true), [0, 4, 4, 4, 4, 4]),
            // 6 桁目・スペース 6 個・字下げの中: タブ位置ではない
            ((6, 6, true), [0, 0, 0, 2, 2, 2]),
            // 8 桁目・スペース 8 個
            ((8, 8, true), [0, 4, 4, 4, 4, 4]),
            // "ab  |": 4 桁目・スペース 2 個・行の途中。前のタブ位置 (0 桁目) までの間に文字がある
            ((4, 2, false), [0, 0, 2, 0, 2, 0]),
            // "abc   |": 6 桁目・スペース 3 個・行の途中。前のタブ位置 (4 桁目) まではスペースだけ
            ((6, 3, false), [0, 0, 0, 2, 2, 0]),
            // "ab      |": 8 桁目・スペース 6 個。前のタブ位置 (4 桁目) まではスペースだけ
            ((8, 6, false), [0, 4, 4, 4, 4, 0]),
            // "abcde   |": 8 桁目・スペース 3 個。タブ位置だが、前のタブ位置までの間に文字がある
            // (表の桁そろえ: 文字の後ろを埋めたスペース)
            ((8, 3, false), [0, 0, 3, 0, 3, 0]),
            // "abcde  |": 7 桁目・スペース 2 個。前のタブ位置 (4 桁目) までの間に文字がある
            ((7, 2, false), [0, 0, 0, 0, 2, 0]),
            // スペース 1 個・スペース無し・行頭はふつうの Backspace
            ((4, 1, false), [0, 0, 0, 0, 0, 0]),
            ((4, 0, false), [0, 0, 0, 0, 0, 0]),
            ((0, 0, true), [0, 0, 0, 0, 0, 0]),
            // 5 桁目・スペース 5 個: 前のタブ位置までは 1 個だけ
            ((5, 5, true), [0, 0, 0, 0, 0, 0]),
        ];
        for ((col, spaces, in_indent), wanted) in cases {
            for (mode, wanted) in Backspace::ALL.into_iter().zip(wanted) {
                assert_eq!(
                    mode.count(col, spaces, in_indent, 4),
                    wanted,
                    "{mode:?} at column {col} after {spaces} spaces"
                );
            }
        }
        assert_eq!(
            Backspace::ALL,
            [Char, SoftTab, TabStop, FullTabStop, ToTabStop, Indent]
        );
        // 設定ファイルの名前
        let s: Settings = toml::from_str("[editor]\nbackspace = \"tab_stop\"\n").unwrap();
        assert_eq!(s.editor.backspace, TabStop);
        let s: Settings = toml::from_str("[editor]\nbackspace = \"full_tab_stop\"\n").unwrap();
        assert_eq!(s.editor.backspace, FullTabStop);
        assert_eq!(Settings::default().editor.backspace, SoftTab);
        // やめた選択肢 "bold" が設定ファイルに残っていても読める
        let s: Settings = toml::from_str("[editor]\nruler_tabs = \"bold\"\n").unwrap();
        assert_eq!(s.editor.ruler_tabs, RulerTabs::Arrow);
    }

    #[test]
    fn missing_and_unknown_keys_are_tolerated() {
        let s: Settings = toml::from_str("[editor]\nfont_size = 14\n[future]\nx = 1\n").unwrap();
        assert_eq!(s.editor.font_size, 14);
        assert_eq!(s.editor.tab_width, 4);
        assert!(!s.editor.use_tabs);
        assert_eq!(s.general.language, "system");
        assert_eq!(s.editor.line_numbers, LineNumbers::Left);
    }

    #[test]
    fn filetype_tables_and_files_section() {
        let s: Settings = toml::from_str(
            "[files]\nexternal_change = \"reload\"\n[filetypes.typ]\nshow_preview = false\n",
        )
        .unwrap();
        assert_eq!(s.files.external_change, ExternalChange::Reload);
        assert_eq!(s.files.default_filetype, "txt");
        assert!(s.files.untitled_numbering);
        assert_eq!(s.filetypes.typ.show_preview, Some(false));
        // 書かれていない項目は種別の既定値のまま
        assert_eq!(s.filetypes.typ.show_outline, None);
        let typ = crate::filetype::FileType::Typ.panes(&s);
        assert!(typ.show_outline && !typ.show_preview && typ.show_actionbar);
        assert!(typ.sync_scroll_to_preview && typ.sync_scroll_to_editor);
        let s2: Settings =
            toml::from_str("[filetypes.md]\nsync_scroll_to_editor = false\n").unwrap();
        let md = crate::filetype::FileType::Md.panes(&s2);
        assert!(md.sync_scroll_to_preview && !md.sync_scroll_to_editor);
        // None はファイルに書き出さない
        let text = toml::to_string(&s).unwrap();
        assert!(text.contains("show_preview = false"), "{text}");
        assert!(!text.contains("show_outline"), "{text}");
    }

    #[test]
    fn line_numbers_are_lowercase_strings() {
        let s: Settings = toml::from_str(
            "[editor]
line_numbers = \"both\"
",
        )
        .unwrap();
        assert_eq!(s.editor.line_numbers, LineNumbers::Both);
        assert!(s.editor.line_numbers.left() && s.editor.line_numbers.right());
        let text = toml::to_string(&s).unwrap();
        assert!(text.contains("line_numbers = \"both\""), "{text}");
    }

    #[test]
    fn wrap_and_saved_changes_are_lowercase_strings() {
        let s: Settings =
            toml::from_str("[editor]\nwrap = \"column\"\nsaved_changes = \"clear\"\n").unwrap();
        assert_eq!(s.editor.wrap, Wrap::Column);
        assert_eq!(s.editor.wrap_column, 80);
        assert_eq!(s.editor.saved_changes, SavedChanges::Clear);
        let text = toml::to_string(&Settings::default()).unwrap();
        assert!(text.contains("wrap = \"window\""), "{text}");
        assert!(text.contains("saved_changes = \"keep\""), "{text}");
    }

    #[test]
    fn pane_positions_are_lowercase_strings() {
        let s: Settings = toml::from_str("[panes]\npreview = \"bottom\"\n").unwrap();
        assert_eq!(s.panes.preview, PanePosition::Bottom);
        assert_eq!(s.panes.outline, PanePosition::Left);
        assert!(toml::to_string(&s)
            .unwrap()
            .contains("preview = \"bottom\""));
    }

    #[test]
    fn bottom_width_and_open_mode() {
        let s: Settings = toml::from_str(
            "[panes]\nbottom_width = \"window\"\n[filetypes.typ]\nopen_mode = \"viewer\"\n",
        )
        .unwrap();
        assert_eq!(s.panes.bottom_width, BottomWidth::Window);
        assert_eq!(s.panes.console, PanePosition::Bottom);
        let typ = crate::filetype::FileType::Typ;
        assert_eq!(typ.open_mode(&s), OpenMode::Viewer);
        // open_mode だけ書いてもペインの既定は残る
        assert!(typ.panes(&s).show_preview);
        let text = toml::to_string(&Settings::default()).unwrap();
        assert!(text.contains("bottom_width = \"editor\""), "{text}");
        // 開き方は、既定のままなら書き出さない (形式ごとの既定が効く)
        assert!(!text.contains("open_mode"), "{text}");

        // 書かれていなければ形式ごとの既定: プレビューのある形式と図はプレビューウィンドウ、テキストはエディタ
        let none = Settings::default();
        use crate::filetype::FileType;
        assert_eq!(FileType::Md.open_mode(&none), OpenMode::Viewer);
        assert_eq!(FileType::Typ.open_mode(&none), OpenMode::Viewer);
        assert_eq!(FileType::Tbdg.open_mode(&none), OpenMode::Viewer);
        assert_eq!(FileType::Txt.open_mode(&none), OpenMode::Editor);
        // 書かれていれば、そのとおり (前の版が書いた "editor" も、選んだものとして残る)
        let chosen: Settings = toml::from_str("[filetypes.md]\nopen_mode = \"editor\"\n").unwrap();
        assert_eq!(FileType::Md.open_mode(&chosen), OpenMode::Editor);
    }

    #[test]
    fn pane_sizes_are_per_filetype() {
        let s: Settings = toml::from_str(
            "[filetypes.md.pane_sizes]\nleft = 240\n[filetypes.typ]\nshow_console = true\n",
        )
        .unwrap();
        let md = crate::filetype::FileType::Md.pane_sizes(&s);
        assert_eq!(md.as_array(), [240, 460, 110]);
        assert_eq!(
            crate::filetype::FileType::Typ.pane_sizes(&s),
            PaneSizes::default()
        );
        // ダイアログの保存は大きさと開き方を保つ
        let kept = PanesOverride::explicit(Panes::default(), s.filetypes.md.clone());
        assert_eq!(kept.pane_sizes.left, 240);
        assert_eq!(kept.show_outline, Some(false));
    }

    #[test]
    fn instance_mode_is_lowercase_string() {
        let s: Settings = toml::from_str("[instance]\nmode = \"multiple\"\n").unwrap();
        assert_eq!(s.instance.mode, InstanceMode::Multiple);
        assert_eq!(Settings::default().instance.mode, InstanceMode::Single);
        let text = toml::to_string(&Settings::default()).unwrap();
        assert!(text.contains("mode = \"single\""), "{text}");
    }

    #[test]
    fn template_is_optional_and_multiline() {
        let s: Settings =
            toml::from_str("[filetypes.typ]\ntemplate = \"\"\"= 題名\n\n本文\"\"\"\n").unwrap();
        assert_eq!(s.filetypes.typ.template.as_deref(), Some("= 題名\n\n本文"));
        assert_eq!(s.filetypes.md.template, None);
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.filetypes.typ.template, s.filetypes.typ.template);
        // None は書き出さない
        assert!(!toml::to_string(&Settings::default())
            .unwrap()
            .contains("template"));
    }

    #[test]
    fn generators_are_tables_under_preview() {
        // 既定のままなら何も書き出さない (前の版の項目も書き出さない)
        let plain = toml::to_string_pretty(&Settings::default()).unwrap();
        assert!(!plain.contains("generators"), "{plain}");
        assert!(!plain.contains("site_command"), "{plain}");

        let mut s = Settings::default();
        s.preview.generators.insert(
            "jekyll".to_string(),
            GeneratorOverride {
                command: Some("jekyll serve --port {port}".to_string()),
                ..Default::default()
            },
        );
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("[preview.generators.jekyll]"), "{text}");
        assert!(!text.contains("enabled"), "{text}");
        assert_eq!(Settings::parse(&text).unwrap(), s);
    }

    #[test]
    fn old_site_command_moves_to_the_hugo_generator() {
        // 既定のままの値は捨てる
        let s = Settings::parse(concat!(
            "[preview]\nsite_command = \"hugo server -D -N -M --port {port} -s {root}\"\n",
            "site_url = \"http://localhost:{port}/\"\n",
        ))
        .unwrap();
        assert!(s.preview.generators.is_empty());
        assert_eq!(s.preview.site_command, None);

        // 変えてあった値は Hugo の定義へ
        let s =
            Settings::parse("[preview]\nsite_command = \"hugo server --port {port}\"\n").unwrap();
        let hugo = &s.preview.generators["hugo"];
        assert_eq!(hugo.command.as_deref(), Some("hugo server --port {port}"));
        assert_eq!(hugo.url, None);
        // 保存して読み直しても同じ
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(!text.contains("site_command"), "{text}");
        assert_eq!(Settings::parse(&text).unwrap(), s);

        // 新しい形で書いてあれば、そちらが勝つ
        let s = Settings::parse(concat!(
            "[preview]\nsite_command = \"old {port}\"\n",
            "[preview.generators.hugo]\ncommand = \"new {port}\"\n",
        ))
        .unwrap();
        assert_eq!(
            s.preview.generators["hugo"].command.as_deref(),
            Some("new {port}")
        );
    }

    #[test]
    fn roundtrip() {
        let mut s = Settings::default();
        s.general.language = "ja".into();
        s.window.x = Some(10);
        let text = toml::to_string_pretty(&s).unwrap();
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(s, back);
    }
}
