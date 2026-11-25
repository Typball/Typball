//! エディタ (wxStyledTextCtrl) の見た目と Typst シンタックスハイライト
//!
//! Scintilla のレクサは使わず、Typst 本体と同じ `typst-syntax` で構文木を作り、
//! `highlight()` が返すタグを Scintilla のスタイル番号に割り当てる。
//!
//! 左側のマージンは左から順に
//! 0. 編集した行のマーカー (帯。オレンジ = まだ保存していない編集、青 = 編集して保存した行。
//!    設定 `highlight_changes`、保存後の扱いは `saved_changes`)
//! 1. 行番号 (テキストマージン。Number マージンと違って行ごとにスタイルを変えられるので、
//!    編集した行だけ太字にできる。設定 `line_numbers`)
//! 2. 本文との境目の 1px の黒線 (MarginType::Fore は STYLE_DEFAULT の前景色で塗られる)
//!
//! 右側の行番号と上部のルーラーは Scintilla のマージンでは作れないので `gutter.rs` で自前描画する。
//! 「編集した行」は [`ChangeTracker`] が変更のたびに前回との行差分を取ってマーカーを付ける
//! (この wxWidgets が同梱する Scintilla 5.0 には変更履歴機能 SCI_SETCHANGEHISTORY が無い)。
//! 保存すると未保存のマーカーは「保存済み」のマーカーに替わる (または消える)。
//! 「指定文字数で折り返し」は Scintilla に無いので、本文の右余白を広げて折り返し幅を文字数ぶんにする。

use std::hash::{DefaultHasher, Hash, Hasher};

use typst_syntax::Tag;
use wxdragon::prelude::*;

use crate::filetype::FileType;
use crate::mdstyle::Style;
use crate::scintilla;
use crate::settings::{self, SavedChanges, Settings, Wrap};

// Scintilla の予約スタイル番号
pub const STYLE_DEFAULT: i32 = 32;
const STYLE_LINENUMBER: i32 = 33;
const STYLE_BRACELIGHT: i32 = 34;
const STYLE_BRACEBAD: i32 = 35;
/// 行番号マージン用のスタイル (STYLE_LASTPREDEFINED = 39 より後ろの空き番号)
const STYLE_MARGIN: i32 = 40;
const STYLE_MARGIN_MODIFIED: i32 = 41;
const STYLE_MARGIN_SAVED: i32 = 42;
/// Markdown のコードブロックの中のコード用 (ここから 1 + タグの数だけ使う。[`code_style_of`])
const STYLE_CODE: i32 = 64;

const MARGIN_CHANGES: i32 = 0;
const MARGIN_LINENUMBERS: i32 = 1;
const MARGIN_SEPARATOR: i32 = 2;

/// 「開いてから編集した行」のマーカー番号 (0..=24 のうち折りたたみ用 25..=31 以外)
const MARKER_MODIFIED: i32 = 1;
const MARKER_MODIFIED_MASK: i32 = 1 << MARKER_MODIFIED;
/// 「編集してから保存した行」のマーカー番号
const MARKER_SAVED: i32 = 2;
const MARKER_SAVED_MASK: i32 = 1 << MARKER_SAVED;

/// 編集した行の帯の幅 (px)。右側の行番号 (`gutter.rs`) も同じ幅で描く
pub const CHANGE_STRIP_WIDTH: i32 = 4;
/// 境界線と本文の間の余白 (DIP)
const TEXT_GAP: i32 = 3;
/// キャレットの太さ (DIP)
const CARET_WIDTH: i32 = 2;

thread_local! {
    /// エディタごとのファイル種別 (種別ごとのエディタ設定を引くため)。`Tab` が作るときと種別が変わったときに入れる
    static FILETYPES: std::cell::RefCell<std::collections::HashMap<usize, FileType>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// エディタごとの、編集行のマーカーの今の定義 (帯を描くか, 未保存の色, 保存済みの色)。
    /// 同じ定義を送り直さないために覚えておく ([`update_margins`])
    static MARKERS: std::cell::RefCell<std::collections::HashMap<usize, (bool, u32, u32)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// エディタごとの、対応括弧の強調を掛けてある 2 つの位置 (無ければ -1) と、それを求めたときの
    /// (キャレットの位置, 文書の版)。[`update_brace_highlight`] / [`brace_positions`]
    static BRACES: std::cell::RefCell<std::collections::HashMap<usize, ([i32; 2], (i32, u64))>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// エディタごとの文書の版 ([`note_change`] / [`revision`])
    static REVISIONS: std::cell::RefCell<std::collections::HashMap<usize, u64>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// エディタごとの、左側マージンに行番号を付けてある行の範囲 [先頭, 末尾)。無ければどの行も付け直しが要る
    /// ([`refresh_line_numbers`] / [`ensure_line_numbers`])
    static NUMBERED: std::cell::RefCell<std::collections::HashMap<usize, (i32, i32)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// このエディタのファイル種別を覚える (種別ごとのエディタ設定 `[filetypes.*.editor]` を当てるため)
pub fn set_filetype(stc: &StyledTextCtrl, filetype: FileType) {
    FILETYPES.with(|m| m.borrow_mut().insert(stc.handle_ptr() as usize, filetype));
}

/// エディタを捨てるときに呼ぶ (同じアドレスに別のエディタが作られても、前の種別を引かないように)
pub fn forget(stc: &StyledTextCtrl) {
    FILETYPES.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
    MARKERS.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
    NUMBERED.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
    BRACES.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
    REVISIONS.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
}

/// 文書の中身かスタイルが変わったことを記録する (`Tab` が変更の通知と色分けの後に呼ぶ)。
/// 文書の全体を見ないと分からない結果を覚えておく所 (対応括弧・記号の位置) が、[`revision`] と比べて
/// 作り直すかどうかを決める
pub fn note_change(stc: &StyledTextCtrl) {
    REVISIONS.with(|m| *m.borrow_mut().entry(stc.handle_ptr() as usize).or_insert(0) += 1);
}

/// 文書の版。中身かスタイルが変わるたびに増える ([`note_change`])
pub fn revision(stc: &StyledTextCtrl) -> u64 {
    REVISIONS.with(|m| {
        m.borrow()
            .get(&(stc.handle_ptr() as usize))
            .copied()
            .unwrap_or(0)
    })
}

/// `settings` を、このエディタのファイル種別で有効なエディタ設定に入れ替えたもの (読むためだけに使う)。
/// このモジュールの関数は、渡された設定を必ずこれに通してから使う。通し済みの設定を渡しても結果は同じ
pub fn resolved(stc: &StyledTextCtrl, settings: &Settings) -> Settings {
    let filetype = FILETYPES.with(|m| m.borrow().get(&(stc.handle_ptr() as usize)).copied());
    match filetype {
        Some(filetype) => settings.clone().for_filetype(filetype),
        None => settings.clone(),
    }
}

/// このエディタで有効な、今の設定 ([`resolved`] に今の設定を通したもの)
pub fn settings_for(stc: &StyledTextCtrl) -> Settings {
    resolved(stc, &settings::get())
}

/// 編集行の帯の幅 (実ピクセル。強調オフなら 0)
pub fn change_strip_width(stc: &StyledTextCtrl, settings: &Settings) -> i32 {
    let settings = &resolved(stc, settings);
    if settings.editor.highlight_changes {
        stc.from_dip_int(CHANGE_STRIP_WIDTH)
    } else {
        0
    }
}

/// エディタの配色 (本文・行番号・ルーラー。設定 `editor.theme` で明暗を選ぶ)
pub struct EditorColors {
    /// 本文の背景
    pub bg: u32,
    /// 本文 (タグの無いテキスト)
    pub text: u32,
    /// 行番号まわり (左マージンと右側の自前描画で共通) の地
    pub gutter_bg: u32,
    pub gutter_fg: u32,
    pub gutter_fg_modified: u32,
    pub gutter_fg_saved: u32,
    /// 編集行の帯 (未保存 / 保存済み)
    pub modified: u32,
    pub saved: u32,
    /// 行番号と本文の境界線、ルーラーのキャレット位置
    pub separator: u32,
    /// ルーラーの目盛りと下線
    pub ruler_tick: u32,
    pub ruler_line: u32,
    pub caret: u32,
    pub caret_line: u32,
    pub selection: u32,
    /// raw ブロックの背景
    pub raw_bg: u32,
    /// 対応括弧の強調
    pub brace_bg: u32,
    pub brace_fg: u32,
    pub brace_bad: u32,
    /// 不可視文字の記号 (改行・EOF・空白・タブ・全角空白の枠)
    pub mark: u32,
    /// 新規文書の改行コード (設定) と違う改行の記号。種類ごとに色を変える
    pub mark_crlf: u32,
    pub mark_lf: u32,
    pub mark_cr: u32,
}

const LIGHT: EditorColors = EditorColors {
    bg: 0xffffff,
    text: 0x1a1a1a,
    gutter_bg: 0xf5f5f5,
    gutter_fg: 0x8a8a8a,
    gutter_fg_modified: 0x1a1a1a,
    gutter_fg_saved: 0x2f6db5,
    modified: 0xf0a030,
    saved: 0x5aa0e0,
    separator: 0x000000,
    ruler_tick: 0x6a6a6a,
    ruler_line: 0x9e9e9e,
    caret: 0x000000,
    caret_line: 0xf3f3f3,
    selection: 0xc0c0c0,
    raw_bg: 0xf2f2f2,
    brace_bg: 0xffe97a,
    brace_fg: 0x1a1a1a,
    brace_bad: 0xff0000,
    mark: 0x5b9bd5,
    mark_crlf: 0x7b3fe4,
    mark_lf: 0xd9600a,
    mark_cr: 0xd0105a,
};

/// VS Code Dark+ 風
const DARK: EditorColors = EditorColors {
    bg: 0x1e1e1e,
    text: 0xd4d4d4,
    gutter_bg: 0x252526,
    gutter_fg: 0x858585,
    gutter_fg_modified: 0xe6e6e6,
    gutter_fg_saved: 0x6aa7ff,
    modified: 0xd7962c,
    saved: 0x3d7fc8,
    separator: 0x9a9a9a,
    ruler_tick: 0x8a8a8a,
    ruler_line: 0x4a4a4a,
    caret: 0xaeafad,
    caret_line: 0x2a2d2e,
    selection: 0x264f78,
    raw_bg: 0x2a2a2a,
    brace_bg: 0x515c6a,
    brace_fg: 0xffffff,
    brace_bad: 0xf44747,
    mark: 0x4f7fb0,
    mark_crlf: 0xb388ff,
    mark_lf: 0xffa040,
    mark_cr: 0xff5c8a,
};

/// 今のエディタの配色
pub fn colors() -> &'static EditorColors {
    if crate::theme::editor_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn rgb(hex: u32) -> Colour {
    Colour::new(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        255,
    )
}

/// typst-syntax の Tag → Scintilla スタイル番号 (0 は既定スタイル、1.. が各タグ)
fn style_of(tag: Tag) -> i32 {
    tag as i32 + 1
}

/// Markdown のコードブロックの中のコードのスタイル番号: 字句の種類が無ければ STYLE_CODE、あればその次から
fn code_style_of(tag: Option<Tag>) -> i32 {
    STYLE_CODE + tag.map_or(0, style_of)
}

/// 各タグの配色 (ライトは VS Code Light+ 風、ダークは Dark+ 風)。(前景色, 太字, 斜体, 下線)
fn tag_appearance(tag: Tag, dark: bool) -> (u32, bool, bool, bool) {
    let (light, dark_fg, bold, italic, underline) = match tag {
        Tag::Comment => (0x008000, 0x6a9955, false, true, false),
        Tag::Punctuation => (0x5a5a5a, 0x9a9a9a, false, false, false),
        Tag::Escape => (0xee0000, 0xd7ba7d, false, false, false),
        Tag::Strong => (0x1a1a1a, 0xe6e6e6, true, false, false),
        Tag::Emph => (0x1a1a1a, 0xe6e6e6, false, true, false),
        Tag::Link => (0x0066cc, 0x4daafc, false, false, true),
        Tag::Raw => (0x6a3e3e, 0xce9178, false, false, false),
        Tag::Label => (0x8b008b, 0xc586c0, false, false, false),
        Tag::Ref => (0x8b008b, 0xc586c0, false, false, false),
        Tag::Heading => (0x0033aa, 0x569cd6, true, false, false),
        Tag::ListMarker => (0x8b008b, 0xc586c0, true, false, false),
        Tag::ListTerm => (0x1a1a1a, 0xe6e6e6, true, false, false),
        Tag::MathDelimiter => (0x1a6e9a, 0x4ec9b0, false, false, false),
        Tag::MathOperator => (0x1a6e9a, 0x4ec9b0, false, false, false),
        Tag::MathGroupingParens => (0x1a6e9a, 0x4ec9b0, false, false, false),
        Tag::Keyword => (0xaf00db, 0xc586c0, false, false, false),
        Tag::Operator => (0x4a4a4a, 0xb4b4b4, false, false, false),
        Tag::Number => (0x098658, 0xb5cea8, false, false, false),
        Tag::String => (0xa31515, 0xce9178, false, false, false),
        Tag::Function => (0x795e26, 0xdcdcaa, false, false, false),
        Tag::Interpolated => (0x0070c1, 0x9cdcfe, false, false, false),
        Tag::Error => (0xff0000, 0xf44747, false, false, true),
    };
    (if dark { dark_fg } else { light }, bold, italic, underline)
}

const ALL_TAGS: [Tag; 22] = [
    Tag::Comment,
    Tag::Punctuation,
    Tag::Escape,
    Tag::Strong,
    Tag::Emph,
    Tag::Link,
    Tag::Raw,
    Tag::Label,
    Tag::Ref,
    Tag::Heading,
    Tag::ListMarker,
    Tag::ListTerm,
    Tag::MathDelimiter,
    Tag::MathOperator,
    Tag::MathGroupingParens,
    Tag::Keyword,
    Tag::Operator,
    Tag::Number,
    Tag::String,
    Tag::Function,
    Tag::Interpolated,
    Tag::Error,
];

/// 設定からエディタ用フォントを作る。`extra_pt` はポイント数の増減 (ズームや小さめの表示用)
pub fn font(settings: &Settings, extra_pt: i32, bold: bool) -> Option<Font> {
    let face = if settings.editor.font_face.trim().is_empty() {
        crate::settings::DEFAULT_FONT_FACE
    } else {
        settings.editor.font_face.as_str()
    };
    Font::builder()
        .with_face_name(face)
        .with_point_size((settings.editor.font_pt() + extra_pt).clamp(4, 96))
        .with_weight(if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        })
        .build()
}

/// エディタの見た目 (フォント・マージン・配色) を初期化する
pub fn setup_editor(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    // 新しいエディタには、マーカーの定義も行番号もまだ無い。前のエディタと同じアドレスに作られても、
    // その控えを引き継がない ([`forget`] を通らずに捨てられたエディタがあっても困らないように)
    let key = stc.handle_ptr() as usize;
    MARKERS.with(|m| m.borrow_mut().remove(&key));
    NUMBERED.with(|m| m.borrow_mut().remove(&key));
    // レクサは使わず、アプリ側で全文にスタイルを付ける (wxSTC_LEX_CONTAINER = 0)。
    // wxDragon 0.9.24 の `Lexer::Container` は使わないこと: 値が 2 で、Scintilla では Python のレクサになる。
    // その状態だと、スタイルがまだ付いていない所を描くたびに Scintilla が Python として色を付ける
    // (変更の直後に全文を付け直している間は上書きされて見えなかったが、付け直しを描く直前に回したり、
    // 軽量モードで付け直さなかったりすると、編集した所から下が Python の色になる)
    const LEX_CONTAINER: i32 = 0;
    stc.set_lexer(LEX_CONTAINER);

    // 変更イベントはテキストの挿入・削除 (が終わった後) だけにする。
    // - 既定ではマーカーやマージン文字列の変更でも EVT_STC_CHANGE が飛ぶので、変更ハンドラで
    //   行番号を付け直すと無限ループになる
    // - SC_PERFORMED_USER などをマスクに含めると、挿入・削除の「直前」の通知 (SC_MOD_BEFOREINSERT /
    //   BEFOREDELETE にも SC_PERFORMED_USER が立っている) まで届き、まだ変わっていないテキストで
    //   変更行を推定してしまう
    scintilla::set_mod_event_mask(
        stc,
        scintilla::SC_MOD_INSERTTEXT | scintilla::SC_MOD_DELETETEXT,
    );

    stc.set_margin_type_typed(MARGIN_CHANGES, MarginType::Symbol);
    scintilla::set_margin_mask(
        stc,
        MARGIN_CHANGES,
        MARKER_MODIFIED_MASK | MARKER_SAVED_MASK,
    );
    stc.set_margin_type_typed(MARGIN_LINENUMBERS, MarginType::RText);
    scintilla::set_margin_mask(stc, MARGIN_LINENUMBERS, 0);
    stc.set_margin_type_typed(MARGIN_SEPARATOR, MarginType::Fore);
    scintilla::set_margin_mask(stc, MARGIN_SEPARATOR, 0);

    apply_colors(stc, settings);

    // 現在行の強調 (色は apply_colors)
    stc.set_caret_line_visible(true);
    // 横スクロールバーの範囲を、長い行に合わせて広げる
    scintilla::track_scroll_width(stc);

    apply_settings(stc, settings);
}

/// 配色をセットする。フォント変更後は style_clear_all で全スタイルが既定に戻るので
/// そのたびに呼び直す。
fn apply_colors(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    if let Some(f) = font(settings, 0, false) {
        stc.style_set_font(STYLE_DEFAULT, &f);
    }
    let c = colors();
    // 既定スタイルの前景色は境界線マージン (MarginType::Fore) の色にもなるので境界線の色にし、
    // 本文 (タグの無いテキスト = スタイル 0) は style_clear_all の後で少し柔らかい色にする
    stc.style_set_foreground(STYLE_DEFAULT, rgb(c.separator));
    stc.style_set_background(STYLE_DEFAULT, rgb(c.bg));
    // 既定スタイルを全スタイルにコピーしてから個別に上書き
    stc.style_clear_all();
    stc.style_set_foreground(0, rgb(c.text));

    let dark = crate::theme::editor_dark();
    for tag in ALL_TAGS {
        let (fg, bold, italic, underline) = tag_appearance(tag, dark);
        let s = style_of(tag);
        stc.style_set_foreground(s, rgb(fg));
        stc.style_set_bold(s, bold);
        stc.style_set_italic(s, italic);
        stc.style_set_underline(s, underline);
    }
    // raw ブロックは背景を薄く
    stc.style_set_background(style_of(Tag::Raw), rgb(c.raw_bg));
    // Markdown のコードブロックの中のコード: 同じ背景の上に、字句の種類ごとの色 (種類の無い字句は本文の色)
    stc.style_set_foreground(STYLE_CODE, rgb(c.text));
    stc.style_set_background(STYLE_CODE, rgb(c.raw_bg));
    for tag in ALL_TAGS {
        let (fg, bold, italic, underline) = tag_appearance(tag, dark);
        let s = code_style_of(Some(tag));
        stc.style_set_foreground(s, rgb(fg));
        stc.style_set_background(s, rgb(c.raw_bg));
        stc.style_set_bold(s, bold);
        stc.style_set_italic(s, italic);
        stc.style_set_underline(s, underline);
    }

    // 行番号マージン。STYLE_LINENUMBER の背景色がマージン全体の地になり、
    // 文字は行ごとに STYLE_MARGIN / STYLE_MARGIN_MODIFIED (太字) / STYLE_MARGIN_SAVED で描かれる
    stc.style_set_foreground(STYLE_LINENUMBER, rgb(c.gutter_fg));
    stc.style_set_background(STYLE_LINENUMBER, rgb(c.gutter_bg));
    for (style, fg, bold) in [
        (STYLE_MARGIN, c.gutter_fg, false),
        (STYLE_MARGIN_MODIFIED, c.gutter_fg_modified, true),
        (STYLE_MARGIN_SAVED, c.gutter_fg_saved, false),
    ] {
        stc.style_set_foreground(style, rgb(fg));
        stc.style_set_background(style, rgb(c.gutter_bg));
        stc.style_set_bold(style, bold);
    }

    // 対応括弧の強調 (黄色背景 + 太字) / 不一致 (赤)
    stc.style_set_background(STYLE_BRACELIGHT, rgb(c.brace_bg));
    stc.style_set_foreground(STYLE_BRACELIGHT, rgb(c.brace_fg));
    stc.style_set_bold(STYLE_BRACELIGHT, true);
    stc.style_set_foreground(STYLE_BRACEBAD, rgb(c.brace_bad));
    stc.style_set_bold(STYLE_BRACEBAD, true);

    // キャレット・現在行・選択範囲
    scintilla::set_caret_fore(stc, c.caret);
    stc.set_caret_line_background(rgb(c.caret_line));
    scintilla::set_sel_back(stc, c.selection);
}

/// 行間 (設定 `editor.line_spacing`) で行の上と下に足す高さ (px)。上を多めに分ける
pub fn line_extra(stc: &StyledTextCtrl, settings: &Settings) -> (i32, i32) {
    let settings = &resolved(stc, settings);
    let extra = stc.from_dip_int(settings.editor.spacing_px());
    (extra - extra / 2, extra / 2)
}

/// 設定ダイアログで変えられる項目を既存のエディタに反映する
pub fn apply_settings(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    apply_colors(stc, settings);
    stc.set_wrap_mode(match settings.editor.wrap {
        Wrap::None => WrapMode::None,
        Wrap::Window | Wrap::Column => WrapMode::Word,
    });
    let tab = settings.editor.tab_cols();
    stc.set_tab_width(tab);
    stc.set_use_tabs(settings.editor.use_tabs);
    stc.set_indent(tab);
    crate::marks::apply_settings(stc);
    // 行間: 行の上下に足す高さ
    let (top, bottom) = line_extra(stc, settings);
    scintilla::send(stc, scintilla::SCI_SETEXTRAASCENT, top as usize, 0);
    scintilla::send(stc, scintilla::SCI_SETEXTRADESCENT, bottom as usize, 0);
    update_margins(stc, settings);
    refresh_line_numbers(stc, settings);
}

/// 行番号の桁数 (最低 2 桁)
pub fn digits(stc: &StyledTextCtrl) -> i32 {
    stc.get_line_count().max(1).to_string().len().max(2) as i32
}

/// 太字の行番号 1 桁ぶんの幅 (px、ズーム込み)。左右の行番号の幅を同じ基準でそろえる
pub fn digit_width(stc: &StyledTextCtrl) -> i32 {
    scintilla::text_width(stc, STYLE_MARGIN_MODIFIED, "0").max(4)
}

/// 左側マージンの幅を設定・行数・ズームに合わせる (変更が無ければ Scintilla 側で no-op)
pub fn update_margins(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    // 寸法は DIP で決めて、エディタのある画面の拡大率で実ピクセルにする。ウィンドウが拡大率の
    // 違うモニターへ移ったときは wx がマージン幅を比例で直す (wxStyledTextCtrl::OnDPIChanged) が、
    // 余白とキャレットは直さないので、ここで毎回合わせる (値が同じなら何もしない)
    let gap = stc.from_dip_int(TEXT_GAP);
    if scintilla::margin_left(stc) != gap {
        // 境界線と本文の間を少し空ける
        scintilla::set_margin_left(stc, gap);
    }
    let caret = stc.from_dip_int(CARET_WIDTH);
    if stc.get_caret_width() != caret {
        stc.set_caret_width(caret);
    }
    let strip = change_strip_width(stc, settings);
    let numbers = if settings.editor.line_numbers.left() {
        // RText マージンは右端に 3px の余白を取る。左にも少し足す
        digits(stc) * digit_width(stc) + stc.from_dip_int(7)
    } else {
        0
    };
    // 左に何も無いときは境界線も出さない
    let separator = if strip + numbers > 0 { 1 } else { 0 };
    stc.set_margin_width(MARGIN_CHANGES, strip);
    stc.set_margin_width(MARGIN_LINENUMBERS, numbers);
    stc.set_margin_width(MARGIN_SEPARATOR, separator);
    // 強調オフのときはマーカーを描かない記号にする。幅 0 のマージンにしか割り当てられていない
    // マーカーは Scintilla が行全体の背景色として描いてしまうため、幅 0 にするだけでは足りない
    let symbol = if strip > 0 {
        MarkerSymbol::FullRect
    } else {
        MarkerSymbol::Empty
    };
    // マーカーの定義は、変わったときだけ送る。この関数はスクロールやキャレット移動のたびに呼ばれるが、
    // SCI_MARKERDEFINE (と色の設定) は値が同じでも Scintilla のスタイル情報を無効にし、次の描画で
    // 全スタイルのフォントを作り直させる (1 回の描画が数十 ms になる)
    let markers = (strip > 0, colors().modified, colors().saved);
    let key = stc.handle_ptr() as usize;
    let changed = MARKERS.with(|m| m.borrow_mut().insert(key, markers) != Some(markers));
    if changed {
        for (marker, colour) in [(MARKER_MODIFIED, markers.1), (MARKER_SAVED, markers.2)] {
            stc.marker_define_symbol(marker, symbol, rgb(colour), rgb(colour));
        }
    }
    update_wrap_margin(stc, settings);
}

/// 「指定文字数で折り返し」のために本文の右余白を調整する。Scintilla は本文領域の幅で
/// 折り返すので、エディタの幅から文字数ぶんを引いた残りを右余白にする (幅が足りなければ
/// そのままエディタの右端で折り返す)。文字幅は数字 "0" の幅 (プロポーショナルフォントでは目安)。
/// エディタの幅・マージン幅・ズームが変わるたびに呼ぶ
fn update_wrap_margin(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    let right = if settings.editor.wrap == Wrap::Column {
        let unit = scintilla::text_width(stc, STYLE_DEFAULT, "0").max(1);
        let text_start: i32 = (MARGIN_CHANGES..=MARGIN_SEPARATOR)
            .map(|m| scintilla::margin_width(stc, m))
            .sum::<i32>()
            + scintilla::margin_left(stc);
        // 半文字ぶんの余裕: Scintilla は文字の右端が幅に達すると手前で折り返す
        let want = unit * settings.editor.wrap_cols() + unit / 2;
        (stc.get_client_size().width - text_start - want).max(1)
    } else {
        1
    };
    // 変わったときだけ送る。SCI_SETMARGINRIGHT は値が同じでも、スタイル情報を無効にしたうえで文書全体の
    // 折り返しをやり直させる。スクロールのたびに送ると、大きな文書ではそのたびに全体を折り返し直し、
    // 次のクリックやキー入力でその残りをまとめて片付けるので、数秒固まる
    if scintilla::margin_right(stc) != right {
        scintilla::set_margin_right(stc, right);
    }
}

/// 画面の上下に、余分に行番号を付けておく行数。この行数ぶんスクロールするまでは付け直さない
const NUMBER_PAD: i32 = 100;

/// 左側マージンの行番号文字列を付け直す (編集した行は太字)。
/// テキストマージンの文字列は行の挿入・削除でずれ、太字かどうかは編集行の印で決まるので、
/// テキストか印が変わるたびに呼ぶ。
///
/// 付けるのは画面に出ている行とその上下 ([`NUMBER_PAD`]) だけ。全行に付けると、行数に比例した時間が
/// 変更のたびにかかる (13 万行で 1 秒)。画面の外の行は、見えるようになる前に [`ensure_line_numbers`] が付ける
pub fn refresh_line_numbers(stc: &StyledTextCtrl, settings: &Settings) {
    NUMBERED.with(|m| m.borrow_mut().remove(&(stc.handle_ptr() as usize)));
    if resolved(stc, settings).editor.line_numbers.left() {
        ensure_line_numbers(stc);
    }
}

/// 画面に出ている行に、左側マージンの行番号が付いているようにする (付いていれば何もしない)。
/// 見える行が変わるとき (スクロール・大きさの変更) と、エディタを描いた後に呼ぶ。
///
/// スクロールでは、Scintilla が描く直前に出す通知 (UpdateUI) の中で付くので、番号の無い行が見えることは
/// 無い。折り返しのやり直しで見える行が増えたときなど、通知の出ない変化は、描いた後の呼び出しで拾う
/// (そのときは描き直しがもう 1 回走る)
pub fn ensure_line_numbers(stc: &StyledTextCtrl) {
    // 行番号を出していない / 大きなファイルで Scintilla 自身の行番号マージンにしてある
    if scintilla::margin_width(stc, MARGIN_LINENUMBERS) <= 0
        || scintilla::margin_type(stc, MARGIN_LINENUMBERS) == scintilla::SC_MARGIN_NUMBER
    {
        return;
    }
    let count = stc.get_line_count();
    if count <= 0 {
        return;
    }
    let top = scintilla::first_visible_line(stc);
    let first = scintilla::doc_line_from_visible(stc, top).clamp(0, count - 1);
    let last = scintilla::doc_line_from_visible(stc, top + scintilla::lines_on_screen(stc) + 1)
        .clamp(first, count - 1);
    let key = stc.handle_ptr() as usize;
    let covered = NUMBERED.with(|m| {
        m.borrow()
            .get(&key)
            .is_some_and(|(start, end)| *start <= first && last < *end)
    });
    if covered {
        return;
    }
    let start = (first - NUMBER_PAD).max(0);
    let end = last.saturating_add(1 + NUMBER_PAD).min(count);
    let highlight = settings_for(stc).editor.highlight_changes;
    for line in start..end {
        let style = match line_change(stc, line) {
            LineChange::Modified if highlight => STYLE_MARGIN_MODIFIED,
            LineChange::Saved if highlight => STYLE_MARGIN_SAVED,
            _ => STYLE_MARGIN,
        };
        // 違うときだけ付け直す。マージンを書き換えると Scintilla はその行を描き直す。変更の後始末は
        // 描画の途中 (UpdateUI 通知) で走るので、同じ内容を書くだけでも描画が最初からやり直しになる
        let label = (line + 1).to_string();
        if !scintilla::margin_text_is(stc, line, &label) {
            scintilla::margin_set_text(stc, line, &label);
        }
        if scintilla::margin_style(stc, line) != style {
            scintilla::margin_set_style(stc, line, style);
        }
    }
    NUMBERED.with(|m| m.borrow_mut().insert(key, (start, end)));
}

/// 大きなファイル向けの表示に切り替える: 行番号は Scintilla 自身の Number マージンで描く
/// (行ごとの文字列・スタイルを付け直す O(行数) の処理をしない)。編集行の強調は付かない
pub fn set_large_mode(stc: &StyledTextCtrl, large: bool) {
    let want = if large {
        MarginType::Number
    } else {
        MarginType::RText
    };
    let is_number = scintilla::margin_type(stc, MARGIN_LINENUMBERS) == scintilla::SC_MARGIN_NUMBER;
    if is_number != large {
        stc.set_margin_type_typed(MARGIN_LINENUMBERS, want);
    }
}

/// 行の編集状態
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineChange {
    Unchanged,
    /// 編集してから保存した
    Saved,
    /// 編集して、まだ保存していない (保存済みの印より優先)
    Modified,
}

pub fn line_change(stc: &StyledTextCtrl, line: i32) -> LineChange {
    let markers = stc.marker_get(line);
    if markers & MARKER_MODIFIED_MASK != 0 {
        LineChange::Modified
    } else if markers & MARKER_SAVED_MASK != 0 {
        LineChange::Saved
    } else {
        LineChange::Unchanged
    }
}

/// 開いてから編集して、まだ保存していない行か
pub fn is_modified(stc: &StyledTextCtrl, line: i32) -> bool {
    stc.marker_get(line) & MARKER_MODIFIED_MASK != 0
}

/// 保存した: 未保存の編集行の印を、設定に従って「保存済み」の印に替えるか消す
pub fn mark_changes_saved(stc: &StyledTextCtrl, settings: &Settings) {
    let settings = &resolved(stc, settings);
    let keep = settings.editor.saved_changes == SavedChanges::Keep;
    let mut line = stc.marker_next(0, MARKER_MODIFIED_MASK);
    while line >= 0 {
        stc.marker_delete(line, MARKER_MODIFIED);
        if keep {
            stc.marker_add(line, MARKER_SAVED);
        }
        line = stc.marker_next(line + 1, MARKER_MODIFIED_MASK);
    }
}

/// 編集行の印を消す。`unsaved` で未保存の編集行の印、`saved` で保存済みの印
pub fn clear_change_marks(stc: &StyledTextCtrl, unsaved: bool, saved: bool) {
    if unsaved {
        stc.marker_delete_all(MARKER_MODIFIED);
    }
    if saved {
        stc.marker_delete_all(MARKER_SAVED);
    }
}

/// 編集した行の追跡
///
/// 変更イベントには位置情報が付いてこない (wxDragon が公開していない) ので、次のように推定する。
///
/// - 挿入 (全文が長くなった): Scintilla は挿入の通知をキャレットを動かす前に出すので、
///   通知時点のキャレット位置が挿入位置。そこから増えたバイト数ぶん進んだ位置までの行に
///   マーカーを付ける。ただし挿入が改行で終わるとき (Enter など) は、その次の行は
///   「改行でできただけ」なので含めない。
/// - 削除 (全文が短くなった): 前回の全文と行単位のハッシュで比べ、共通の先頭・末尾を除いた
///   範囲 (行が減っただけならつなぎ目の行) にマーカーを付ける。
///
/// マーカーは Scintilla が行の挿入・削除に合わせて動かしてくれる。
/// 全文が開いた (または最後に保存した) ときの内容に戻ったら未保存のマーカーをすべて消す。
pub struct ChangeTracker {
    original: u64,
    lines: Vec<u64>,
    len: usize,
}

impl ChangeTracker {
    pub fn new(text: &str) -> Self {
        Self {
            original: hash_of(text),
            lines: line_hashes(text),
            len: text.len(),
        }
    }

    /// 保存した: 今の全文を「元の状態」にする (ここへ戻れば未保存の編集行の印が消える)
    pub fn rebase(&mut self, text: &str) {
        self.original = hash_of(text);
        self.lines = line_hashes(text);
        self.len = text.len();
    }

    /// 編集後の全文を渡し、変わった行にマーカーを付ける。`caret_pos` と `caret_line` は、変更の通知が
    /// 来たとき (何度も来たなら最初) のキャレットの位置と行。`single` は、前に呼んでからの変化が
    /// 1 回の挿入か 1 回の削除だけのとき true
    pub fn update(
        &mut self,
        stc: &StyledTextCtrl,
        text: &str,
        caret_pos: i32,
        caret_line: i32,
        single: bool,
    ) {
        let new = line_hashes(text);
        if hash_of(text) == self.original {
            stc.marker_delete_all(MARKER_MODIFIED);
            self.lines = new;
            self.len = text.len();
            return;
        }
        if text.len() == self.len && new == self.lines {
            // 中身の変わらない通知 (念のため)。何も付けない
            return;
        }
        let caret_pos = scintilla::offset(caret_pos);
        let caret_line = scintilla::offset(caret_line);
        let grown = text.len().saturating_sub(self.len);
        let lines: Vec<usize> = if !single {
            // すべて置換・複数行の字下げ・それらを元に戻す操作など: あちこちが変わっている
            changed_lines(&self.lines, &new)
        } else if grown > 0 && inserted_at(&self.lines, &new, text, caret_pos, grown) {
            let (first, last) = inserted_range(text, caret_pos, grown);
            (first..last).collect()
        } else {
            let (first, last) = changed_range(&self.lines, &new, caret_line);
            (first..last).collect()
        };
        for line in lines {
            let line = scintilla::pos(line);
            if !is_modified(stc, line) {
                stc.marker_add(line, MARKER_MODIFIED);
            }
        }
        self.lines = new;
        self.len = text.len();
    }
}

/// 「`old` の行の並びだった文書の位置 `start` に `len` バイト挿入したら `text` (行の並びは `new`) になった」
/// という見立てが成り立つか。
///
/// 挿入位置はキャレットから推定しているだけなので、キャレットと別の場所に挿入する操作 (リスト / 引用の
/// ボタンは行頭に入れる、すべて置換、キャレットを動かした後の元に戻す、ドラッグでの移動など) では外れる。
/// 外れた位置は文字の途中のこともあり、そのまま [`inserted_range`] に渡すと無関係な行に印が付くか、
/// 文字列を文字の途中で切って止まる (パニックは wxDragon が握りつぶすので、その変更の後始末が黙って
/// 飛ぶ)。成り立たないときは、呼ぶ側が行の差分 ([`changed_range`]) で決める
fn inserted_at(old: &[u64], new: &[u64], text: &str, start: usize, len: usize) -> bool {
    let Some(end) = start.checked_add(len).filter(|end| *end <= text.len()) else {
        return false;
    };
    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return false;
    }
    // 挿入した範囲の外の行は、前と同じ内容のはず
    let first = line_of(text, start);
    let last = line_of(text, end);
    if new.len() != old.len() + (last - first) || old[..first] != new[..first] {
        return false;
    }
    if old[first + 1..] != new[last + 1..] {
        return false;
    }
    // 挿入した範囲を抜いてつないだ 1 行が、前のその行のはず
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let joined = format!("{}{}", &text[line_start..start], &text[end..line_end]);
    old[first] == line_hash(&joined)
}

/// 位置 `start` に `len` バイト挿入した後のテキスト `text` で、マーカーを付ける行の範囲
/// [first, last) を返す。`start` と `start + len` は文字の境界であること ([`inserted_at`] で確かめる)
///
/// 規則は「挿入前と比べて内容 (改行文字を除く) が変わった行、または新しくできた行」。
/// EmEditor と同じで、改行文字そのものを入れたことは変更に数えない:
/// - 行末で Enter: 元の行はそのまま (印なし)、新しくできた次の行に印
/// - 行頭で Enter: 新しくできた空行に印。下に送られた元の行はそのまま
/// - 行の途中で Enter: 前半も後半も元の行とは内容が違うので両方に印
/// - 空行で Enter: どちらの空行が新しいかは決められないので、キャレットが移る下の行に印
/// - 文字を入力・貼り付け: 内容が入った行すべて
fn inserted_range(text: &str, start: usize, len: usize) -> (usize, usize) {
    let end = (start + len).min(text.len());
    let start = start.min(end);
    let first = line_of(text, start);
    let last = line_of(text, end);
    if first == last {
        return (first, first + 1);
    }
    // 挿入前にこの位置にあった行 (挿入範囲を抜いた 1 行) の内容
    let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = text[end..]
        .find('\n')
        .map(|i| end + i)
        .unwrap_or(text.len());
    let old_line = format!("{}{}", &text[line_start..start], &text[end..line_end]);
    let old_line = old_line.trim_end_matches('\r');
    // 挿入後の最初の行 (挿入した文字列の最初の改行まで) と最後の行 (最後の改行から行末まで)
    let first_nl = start + text[start..end].find('\n').unwrap_or(0);
    let first_line = text[line_start..first_nl].trim_end_matches('\r');
    let last_start = text[..end].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let last_line = text[last_start..line_end].trim_end_matches('\r');
    let first_changed = first_line != old_line;
    let last_changed = last_line != old_line;

    let mut lo = if first_changed { first } else { first + 1 };
    let mut hi = if last_changed { last + 1 } else { last };
    if lo >= hi {
        // 空行で Enter など、どの行も内容は変わっていない: キャレットが移る行に印
        lo = last;
        hi = last + 1;
    }
    (lo, hi)
}

/// バイトオフセットが属する 0 始まりの行番号
fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset.min(text.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}

pub fn hash_of<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// 行ごとのハッシュ。Scintilla と同じく "\n" で行を数え、CRLF の "\r" は無視する
fn line_hashes(text: &str) -> Vec<u64> {
    text.split('\n').map(line_hash).collect()
}

/// 1 行 (改行の "\n" を除いたもの) のハッシュ。CRLF の "\r" は無視する
fn line_hash(line: &str) -> u64 {
    hash_of(line.strip_suffix('\r').unwrap_or(line))
}

/// 何回もの挿入・削除をまとめて見たときの、変わった行 (新しい行番号)。旧→新の行のハッシュを比べる。
///
/// [`changed_range`] のように「最初に変わった行から最後に変わった行まで」とすると、文書のあちこちを
/// 置き換えたとき (すべて置換) に、間の変わっていない行にまで印が付く。
/// - 行数が同じなら、同じ番号の行どうしを比べる (行の中だけの置換はこれで済む)
/// - 行数が違うなら、前から順に突き合わせる: 新しい行が旧側の少し先にあれば、間の旧い行は消えたとみなして
///   つなぎ目のその行に印を付ける。無ければ、新しくできた行か書き換えた行
fn changed_lines(old: &[u64], new: &[u64]) -> Vec<usize> {
    /// 突き合わせるときに先を探す行数
    const LOOKAHEAD: usize = 256;
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let rest = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(rest)
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    if new_mid.is_empty() {
        // 行が減っただけ: つなぎ目の行
        return if old_mid.is_empty() {
            Vec::new()
        } else {
            vec![prefix.min(new.len().saturating_sub(1))]
        };
    }
    if old_mid.len() == new_mid.len() {
        return std::iter::zip(old_mid, new_mid)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| prefix + i)
            .collect();
    }
    let mut out = Vec::new();
    // 旧側の、まだ突き合わせていない先頭
    let mut j = 0;
    for (i, line) in new_mid.iter().enumerate() {
        let ahead = old_mid[j.min(old_mid.len())..]
            .iter()
            .take(LOOKAHEAD)
            .position(|o| o == line);
        match ahead {
            // 旧側にそのままある行。間の行が消えていれば、ここがつなぎ目
            Some(skipped) => {
                if skipped > 0 {
                    out.push(prefix + i);
                }
                j += skipped + 1;
            }
            // 新しくできた行か、書き換えた行。旧側の先頭の行がこの先の新側に無ければ、それが書き換える前の
            // 行 (か消えた行) なので、突き合わせ済みにする
            None => {
                out.push(prefix + i);
                let gone = old_mid
                    .get(j)
                    .is_some_and(|o| !new_mid[i + 1..].iter().take(LOOKAHEAD).any(|n| n == o));
                if gone {
                    j += 1;
                }
            }
        }
    }
    // 旧側の残りは末尾で消えた行: つなぎ目は最後の行
    let last = prefix + new_mid.len() - 1;
    if j < old_mid.len() && out.last() != Some(&last) {
        out.push(last);
    }
    out
}

/// 旧→新で変わった行の範囲 [first, last) を新しい行番号で返す。
/// 行が減っただけのときはつなぎ目の 1 行を返す。
///
/// 同じ内容の行 (空行など) が並んでいると、どの行が挿入・削除されたかは差分からは決まらない。
/// 共通の先頭を貪欲に取ると変更範囲が実際より下に寄るので、範囲を同じ内容の行の上でずらして
/// キャレットのある行 (= 編集した場所) に近づける。
fn changed_range(old: &[u64], new: &[u64], caret: usize) -> (usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    let mut first = prefix;
    let mut last = new.len() - suffix;
    // 旧側の範囲は [first, old_last)。新旧の範囲を同時に 1 行ずらせるのは、
    // 範囲の直前の行と範囲の最後の行が新旧とも同じ内容のとき
    let mut old_last = old.len() - suffix;
    while first > 0 && first > caret {
        let same_new = last <= first || new[first - 1] == new[last - 1];
        let same_old = old_last <= first || old[first - 1] == old[old_last - 1];
        if !(same_new && same_old) {
            break;
        }
        first -= 1;
        last -= 1;
        old_last -= 1;
    }
    // 範囲が空 (削除のみ) のときはつなぎ目 first の 1 行とみなす
    while caret >= last.max(first + 1) && last < new.len() && old_last < old.len() {
        let same_new = last <= first || new[first] == new[last];
        let same_old = old_last <= first || old[first] == old[old_last];
        if !(same_new && same_old) {
            break;
        }
        first += 1;
        last += 1;
        old_last += 1;
    }
    if first >= last {
        let line = first.min(new.len().saturating_sub(1));
        (line, line + 1)
    } else {
        (first, last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(lines: &[&str]) -> Vec<u64> {
        lines.iter().map(|l| hash_of(*l)).collect()
    }

    #[test]
    fn scattered_changes_mark_only_the_changed_lines() {
        // すべて置換: 行数は同じで、あちこちの行が変わる。間の行には印を付けない
        let old = h(&["a", "x", "b", "x", "c", "x"]);
        let new = h(&["a", "y", "b", "y", "c", "y"]);
        assert_eq!(changed_lines(&old, &new), vec![1, 3, 5]);
        assert_eq!(changed_lines(&old, &old), Vec::<usize>::new());
        // 行が増える置換 (1 行を 2 行に): 新しくできた行だけ
        let new = h(&["a", "y", "z", "b", "y", "z", "c", "x"]);
        assert_eq!(changed_lines(&old, &new), vec![1, 2, 4, 5]);
        // 行が減る置換 (あちこちの行を消す): つなぎ目の行 (消えた行に挟まれた行)
        let old = h(&["a", "x", "b", "x", "c", "d"]);
        let new = h(&["a", "b", "c", "d"]);
        assert_eq!(changed_lines(&old, &new), vec![1]);
        let old = h(&["a", "x", "b", "c", "x", "d", "e"]);
        let new = h(&["a", "b", "c", "d", "e"]);
        assert_eq!(changed_lines(&old, &new), vec![1, 2]);
        // 書き換えと挿入が混ざる
        let old = h(&["a", "b", "c", "d", "e"]);
        let new = h(&["a", "B", "c", "new", "d", "e2"]);
        assert_eq!(changed_lines(&old, &new), vec![1, 3, 5]);
        // 末尾の行を消しただけ
        let old = h(&["a", "b", "c"]);
        let new = h(&["a"]);
        assert_eq!(changed_lines(&old, &new), vec![0]);
        // 先頭に足しただけ
        let new = h(&["n1", "n2", "a", "b", "c"]);
        assert_eq!(changed_lines(&old, &new), vec![0, 1]);
    }

    #[test]
    fn single_line_edit() {
        assert_eq!(
            changed_range(&h(&["a", "b", "c"]), &h(&["a", "B", "c"]), 1),
            (1, 2)
        );
    }

    #[test]
    fn split_line_marks_both_halves() {
        assert_eq!(
            changed_range(&h(&["ab", "c"]), &h(&["a", "b", "c"]), 0),
            (0, 2)
        );
    }

    #[test]
    fn pure_deletion_marks_join_line() {
        assert_eq!(
            changed_range(&h(&["a", "b", "c"]), &h(&["a", "c"]), 1),
            (1, 2)
        );
        assert_eq!(changed_range(&h(&["a", "b"]), &h(&["a"]), 0), (0, 1));
    }

    #[test]
    fn append_at_end() {
        assert_eq!(
            changed_range(&h(&["a", ""]), &h(&["a", "x", ""]), 1),
            (1, 2)
        );
    }

    #[test]
    fn inserted_blank_line_is_attributed_to_the_caret() {
        // 空行の直後で Enter: 貪欲な共通接頭辞では 2 行目 (idx 2) が新しい行に見えるが、
        // 実際に挿入されたのはキャレット (idx 0) の直後の idx 1
        let old = h(&["text", "", "next"]);
        let new = h(&["text", "", "", "next"]);
        assert_eq!(changed_range(&old, &new, 0), (1, 2));
        // キャレットが下にあれば下の空行
        assert_eq!(changed_range(&old, &new, 2), (2, 3));
    }

    #[test]
    fn enter_at_end_of_line_marks_the_new_line() {
        // "abc" の末尾で Enter (CRLF): "abc" はそのまま、新しくできた 1 行目に印
        let text = "abc\r\n";
        assert_eq!(inserted_range(text, 3, 2), (1, 2));
        // 続けて空行で Enter: 空行同士は区別できないのでキャレットが移る 2 行目
        let text = "abc\r\n\r\n";
        assert_eq!(inserted_range(text, 5, 2), (2, 3));
        // 最終行 (改行無し) の末尾で Enter
        let text = "a\nbc\n";
        assert_eq!(inserted_range(text, 4, 1), (2, 3));
    }

    #[test]
    fn enter_in_the_middle_marks_both_halves() {
        // "abcd" の 2 文字目で Enter → "ab" と "cd" の両方が元の行とは違う
        let text = "ab\r\ncd";
        assert_eq!(inserted_range(text, 2, 2), (0, 2));
        // 行頭で Enter → 新しい空行 (0 行目) に印。下に送られた "abc" はそのまま
        let text = "\r\nabc";
        assert_eq!(inserted_range(text, 0, 2), (0, 1));
        // 2 行目の行頭で Enter
        let text = "x\n\nabc";
        assert_eq!(inserted_range(text, 2, 1), (1, 2));
    }

    #[test]
    fn typing_and_pasting() {
        assert_eq!(inserted_range("hello", 4, 1), (0, 1));
        // "a\nz" の 1 行目末尾に "x\ny" を貼り付け: 2 行とも内容が入った
        assert_eq!(inserted_range("ax\ny\nz", 1, 3), (0, 2));
        // "a\nz" の 1 行目末尾に "x\n" を貼り付け: "ax" が変わり、次の空行は新しくできた行
        assert_eq!(inserted_range("ax\n\nz", 1, 2), (0, 2));
        // "a\nz" の 1 行目末尾に "\ny" を貼り付け: "a" はそのまま、"y" が新しい行
        assert_eq!(inserted_range("a\ny\nz", 1, 2), (1, 2));
        // 行頭に 2 行をまるごと貼り付け: その 2 行だけ ("old" は下に送られただけ)
        assert_eq!(inserted_range("p\nq\nold", 0, 4), (0, 2));
    }

    #[test]
    fn deleted_blank_line_is_attributed_to_the_caret() {
        let old = h(&["text", "", "", "", "next"]);
        let new = h(&["text", "", "", "next"]);
        assert_eq!(changed_range(&old, &new, 1), (1, 2));
        assert_eq!(changed_range(&old, &new, 2), (2, 3));
    }

    #[test]
    fn crlf_is_ignored() {
        assert_eq!(line_hashes("a\r\nb"), line_hashes("a\nb"));
        assert_eq!(line_hashes("a\n").len(), 2);
    }

    /// `old` の文書の位置 `start` に `inserted` を入れた結果で、見立て (位置 `guess` に同じ長さ) を確かめる
    fn guess_holds(old: &str, start: usize, inserted: &str, guess: usize) -> bool {
        let text = format!("{}{inserted}{}", &old[..start], &old[start..]);
        inserted_at(
            &line_hashes(old),
            &line_hashes(&text),
            &text,
            guess,
            inserted.len(),
        )
    }

    #[test]
    fn an_insertion_at_the_caret_is_recognised() {
        assert!(guess_holds("hello", 4, "x", 4));
        assert!(guess_holds("abc", 3, "\r\n", 3));
        assert!(guess_holds("a\nz", 1, "x\ny", 1));
        assert!(guess_holds("あい\r\nう", 3, "かな\r\n", 3));
        // 文書の末尾 (行の並びの最後) でも添字がはみ出さない
        assert!(guess_holds("a\nb", 3, "\nc", 3));
        assert!(guess_holds("", 0, "あ", 0));
    }

    #[test]
    fn an_insertion_away_from_the_caret_is_not_taken_for_one_at_the_caret() {
        // リストのボタン: 行頭に "- " を入れるが、キャレットは行末 (位置 1) のまま。見立ての終わり
        // (位置 3 + 2 = 5) は「あ」の途中で、そのまま切ると止まる
        assert!(!guess_holds("a\nあ", 0, "- ", 3));
        // 文字の境界に乗っていても、別の行への挿入は見立てと合わない
        assert!(!guess_holds("ab\ncd\nef", 0, "x\n", 6));
        assert!(!guess_holds("ab\ncd", 3, "xy", 0));
        // 文書の外
        assert!(!guess_holds("ab", 0, "x", 9));
        assert!(!guess_holds("ab", 0, "x", usize::MAX));
    }
}

/// 全文にスタイルを付ける。Typst は typst-syntax で解析して葉ノードごとに色分けし、Markdown は
/// pulldown-cmark で解析して要素ごとに色分けする (`mdstyle`。色は Typst と同じタグのもの)。
/// それ以外の種別は既定スタイルに戻す。
/// Scintilla の位置は UTF-8 バイト単位、どちらの解析結果もバイト単位なので一致する。
pub fn restyle(stc: &StyledTextCtrl, text: &str, filetype: FileType) {
    if filetype == FileType::Md {
        stc.start_styling(0);
        for (len, style) in crate::mdstyle::runs(text) {
            let style = match style {
                Style::Plain => 0,
                Style::Tag(tag) => style_of(tag),
                Style::Code(tag) => code_style_of(tag),
            };
            stc.set_styling(scintilla::pos(len), style);
        }
        return;
    }
    if filetype != FileType::Typ {
        stc.start_styling(0);
        stc.set_styling(scintilla::pos(text.len()), 0);
        return;
    }
    // Typst はふつう `Tab` が持つ `TypstStyler` で付ける (構文木を使い回す)。ここは全文を付けるだけ
    crate::typstyle::TypstStyler::new(stc, text);
}

/// キャレット前後の括弧を探し、対応する括弧を強調する。
///
/// スクロールのたびにも呼ばれるので、キャレットも文書も前と同じなら何もしない: 対応する括弧は文書の
/// 終わりまで探すことがあり (改行の無い数 MB の JSON の先頭の `{` など)、毎回探すとスクロールが重くなる
pub fn update_brace_highlight(stc: &StyledTextCtrl) {
    fn is_brace(c: i32) -> bool {
        matches!(c, 0x28 | 0x29 | 0x5b | 0x5d | 0x7b | 0x7d) // ( ) [ ] { }
    }
    let pos = stc.get_current_pos();
    let key = stc.handle_ptr() as usize;
    let at = (pos, revision(stc));
    if BRACES.with(|m| m.borrow().get(&key).is_some_and(|(_, known)| *known == at)) {
        return;
    }
    let brace_pos = if pos > 0 && is_brace(stc.get_char_at(pos - 1)) {
        Some(pos - 1)
    } else if is_brace(stc.get_char_at(pos)) {
        Some(pos)
    } else {
        None
    };
    let positions = match brace_pos {
        Some(p) => {
            let m = stc.brace_match(p);
            if m >= 0 {
                stc.brace_highlight(p, m);
                [p, m]
            } else {
                stc.brace_bad_light(p);
                [p, -1]
            }
        }
        None => {
            stc.brace_highlight(-1, -1);
            [-1, -1]
        }
    };
    BRACES.with(|m| m.borrow_mut().insert(key, (positions, at)));
}

/// 対応括弧の強調を掛けてある位置 (2 つ。無ければ -1)。強調は描くときだけ掛かり、文書のスタイルには
/// 出ないので、スタイルから文字の幅を見積もる所 (`marks.rs`) はここで確かめる
pub fn brace_positions(stc: &StyledTextCtrl) -> [i32; 2] {
    BRACES.with(|m| {
        m.borrow()
            .get(&(stc.handle_ptr() as usize))
            .map_or([-1, -1], |(positions, _)| *positions)
    })
}
