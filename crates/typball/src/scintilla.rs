//! wxDragon が公開していない Scintilla メッセージを送る
//!
//! wxDragon の `StyledTextCtrl` は wxStyledTextCtrl のメソッドの一部しか包んでいない。
//! ルーラーや右側の行番号を自前で描くには「先頭の表示行」「行の高さ」「文書位置 → 画面座標」
//! などが必要なので、`wxStyledTextCtrl::SendMsg` (Scintilla の生メッセージ) を C++ の
//! シンボル名で直接呼ぶ。非仮想メンバ関数なので `this` を第 1 引数に取る C 関数として呼べる。
//!
//! シンボル名は ABI ごとに異なる。Itanium ABI では引数型 (int, wxUIntPtr, wxIntPtr) が
//! Win64 では `unsigned long long` / `long long` (= "yx")、LP64 (Linux / macOS) では
//! `unsigned long` / `long` (= "ml") になる。MSVC は独自の装飾名。
//! wxDragon 側に SendMsg が追加されたらこのモジュールはそれに置き換える。

use std::ffi::{c_void, CString};

use wxdragon::prelude::*;

extern "C" {
    #[cfg_attr(
        all(windows, target_env = "gnu"),
        link_name = "_ZNK16wxStyledTextCtrl7SendMsgEiyx"
    )]
    #[cfg_attr(
        all(windows, target_env = "msvc"),
        link_name = "?SendMsg@wxStyledTextCtrl@@QEBA_JH_K_J@Z"
    )]
    #[cfg_attr(not(windows), link_name = "_ZNK16wxStyledTextCtrl7SendMsgEiml")]
    fn wx_stc_send_msg(this: *const c_void, msg: i32, wp: usize, lp: isize) -> isize;
}

// Scintilla.h の定数 (使うものだけ)
pub const SCI_GETFIRSTVISIBLELINE: i32 = 2152;
pub const SCI_CONVERTEOLS: i32 = 2029;
pub const SCI_GETEOLMODE: i32 = 2030;
pub const SCI_SETEOLMODE: i32 = 2031;
pub const SCI_BEGINUNDOACTION: i32 = 2078;
pub const SCI_ENDUNDOACTION: i32 = 2079;
pub const SCI_GETLINEENDPOSITION: i32 = 2136;
pub const SCI_GETLINE: i32 = 2153;
pub const SCI_LINELENGTH: i32 = 2350;
pub const SCI_SETMARGINLEFT: i32 = 2155;
pub const SCI_GETMARGINLEFT: i32 = 2156;
pub const SCI_SETMARGINRIGHT: i32 = 2157;
pub const SCI_POINTXFROMPOSITION: i32 = 2164;
pub const SCI_VISIBLEFROMDOCLINE: i32 = 2220;
pub const SCI_DOCLINEFROMVISIBLE: i32 = 2221;
pub const SCI_SETFIRSTVISIBLELINE: i32 = 2613;
pub const SCI_WRAPCOUNT: i32 = 2235;
pub const SCI_GETMARGINTYPEN: i32 = 2241;
pub const SCI_GETMARGINWIDTHN: i32 = 2243;
/// SC_MARGIN_NUMBER (Scintilla 自身が行番号を描くマージン)
pub const SC_MARGIN_NUMBER: isize = 1;
pub const SCI_SETMARGINMASKN: i32 = 2244;
pub const SCI_TEXTWIDTH: i32 = 2276;
pub const SCI_TEXTHEIGHT: i32 = 2279;
pub const SCI_SETMODEVENTMASK: i32 = 2359;
pub const SCI_LINESONSCREEN: i32 = 2370;
pub const SCI_SETEXTRAASCENT: i32 = 2525;
pub const SCI_GETSELECTIONS: i32 = 2570;
pub const SCI_SETEXTRADESCENT: i32 = 2527;
pub const SCI_MARGINSETTEXT: i32 = 2530;
pub const SCI_MARGINSETSTYLE: i32 = 2532;
pub const SCI_COUNTCHARACTERS: i32 = 2633;
pub const SCI_CANPASTE: i32 = 2173;
pub const SCI_CLEAR: i32 = 2180;
pub const SCI_REPLACETARGET: i32 = 2194;
pub const SCI_REPLACETARGETRE: i32 = 2195;
pub const SCI_SEARCHINTARGET: i32 = 2197;
pub const SCI_SETSEARCHFLAGS: i32 = 2198;
pub const SCI_USEPOPUP: i32 = 2371;
pub const SC_POPUP_NEVER: usize = 0;
pub const SCFIND_WHOLEWORD: i32 = 0x2;
pub const SCFIND_MATCHCASE: i32 = 0x4;
pub const SCFIND_REGEXP: i32 = 0x0020_0000;
pub const SCFIND_POSIX: i32 = 0x0040_0000;

pub const SC_MOD_INSERTTEXT: i32 = 0x1;
pub const SC_MOD_DELETETEXT: i32 = 0x2;

/// Enter で入る改行コードを決める (既にある改行は変えない)
pub fn set_eol_mode(stc: &StyledTextCtrl, eol: crate::fileio::LineEnding) {
    use crate::fileio::LineEnding;
    // SC_EOL_CRLF / SC_EOL_CR / SC_EOL_LF
    let mode = match eol {
        LineEnding::Crlf => 0,
        LineEnding::Cr => 1,
        LineEnding::Lf => 2,
    };
    send(stc, SCI_SETEOLMODE, mode, 0);
}

/// Enter で入る改行コード
pub fn eol_mode(stc: &StyledTextCtrl) -> crate::fileio::LineEnding {
    use crate::fileio::LineEnding;
    match send(stc, SCI_GETEOLMODE, 0, 0) {
        0 => LineEnding::Crlf,
        1 => LineEnding::Cr,
        _ => LineEnding::Lf,
    }
}

/// 文書のすべての改行を `eol` に変える (1 回の Undo で戻せる。Enter で入る改行は変えない)
pub fn convert_eols(stc: &StyledTextCtrl, eol: crate::fileio::LineEnding) {
    use crate::fileio::LineEnding;
    let mode = match eol {
        LineEnding::Crlf => 0,
        LineEnding::Cr => 1,
        LineEnding::Lf => 2,
    };
    send(stc, SCI_CONVERTEOLS, mode, 0);
}

/// バイト数・行の番号 (usize) を、wxStyledTextCtrl のメソッドに渡す位置・行・長さ (C++ の `int`) にする。
///
/// エディタに入るテキストは `document::MAX_TEXT_BYTES` (= `i32::MAX`) までなので、文書の中の値なら必ず収まる。
/// 収まらない値は上限に丸める (`as i32` だと負に回り込んで、別の場所を指す)
pub fn pos(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// wxStyledTextCtrl から受け取った位置・行・長さを、文字列の添字 (usize) にする。
/// 無効を表す負の値 (-1) は 0 にする
pub fn offset(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

/// Scintilla メッセージを送る。エディタが破棄済みなら 0。
pub fn send(stc: &StyledTextCtrl, msg: i32, wp: usize, lp: isize) -> isize {
    let ptr = stc.handle_ptr();
    if ptr.is_null() {
        return 0;
    }
    // SAFETY: ptr は wxdragon が `new wxStyledTextCtrl` で作ったオブジェクトそのもので
    // (wxWindow は第 1 基底クラスなのでアドレスは一致する)、同じ UI スレッドから呼んでいる。
    unsafe { wx_stc_send_msg(ptr as *const c_void, msg, wp, lp) }
}

/// マージンの種類 (SC_MARGIN_*)
pub fn margin_type(stc: &StyledTextCtrl, margin: i32) -> isize {
    send(stc, SCI_GETMARGINTYPEN, margin as usize, 0)
}

/// 文字列を lParam で渡すメッセージ
fn send_str(stc: &StyledTextCtrl, msg: i32, wp: usize, text: &str) -> isize {
    let Ok(c) = CString::new(text) else {
        return 0;
    };
    send(stc, msg, wp, c.as_ptr() as isize)
}

const SCI_SETSELFORE: i32 = 2067;
const SCI_SETSELBACK: i32 = 2068;
const SCI_SETCARETFORE: i32 = 2069;

/// 0xRRGGBB → Scintilla の色 (0xBBGGRR)
fn sci_colour(rgb: u32) -> isize {
    (((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)) as isize
}

/// キャレットの色
pub fn set_caret_fore(stc: &StyledTextCtrl, rgb: u32) {
    send(stc, SCI_SETCARETFORE, sci_colour(rgb) as usize, 0);
}

/// 選択範囲の背景色。文字色は各スタイルのまま (SETSELFORE を使わない)
pub fn set_sel_back(stc: &StyledTextCtrl, rgb: u32) {
    send(stc, SCI_SETSELFORE, 0, 0);
    send(stc, SCI_SETSELBACK, 1, sci_colour(rgb));
}

/// Scintilla 自身の右クリックメニュー (英語の Undo / Cut / Copy ...) を出さないようにする。
/// 代わりに wx の wxEVT_CONTEXT_MENU が親へ伝わるので、そこで自前のメニューを出す (tab.rs)
pub fn disable_popup(stc: &StyledTextCtrl) {
    send(stc, SCI_USEPOPUP, SC_POPUP_NEVER, 0);
}

/// 選択範囲を削除する (選択が無ければ何もしない)
pub fn clear_selection(stc: &StyledTextCtrl) {
    send(stc, SCI_CLEAR, 0, 0);
}

/// クリップボードに貼り付けられる内容があるか
pub fn can_paste(stc: &StyledTextCtrl) -> bool {
    send(stc, SCI_CANPASTE, 0, 0) != 0
}

/// 検索範囲 (target) を `start`..`end` にして検索する。`start > end` なら後ろ向きに探す。
/// 見つかれば一致範囲の (先頭, 末尾) を返す (正規表現や大文字小文字の無視でも一致の長さが分かる)。
/// `flags` は SCFIND_* の組み合わせ
pub fn search(
    stc: &StyledTextCtrl,
    start: i32,
    end: i32,
    text: &str,
    flags: i32,
) -> Option<(i32, i32)> {
    if text.is_empty() {
        return None;
    }
    send(stc, SCI_SETSEARCHFLAGS, flags as usize, 0);
    stc.set_target_start(start);
    stc.set_target_end(end);
    if send_str(stc, SCI_SEARCHINTARGET, text.len(), text) < 0 {
        return None;
    }
    Some((stc.get_target_start(), stc.get_target_end()))
}

/// 検索範囲 (直前の `search` の一致範囲) を `text` で置き換え、置き換えた後の長さを返す。
/// `regex` なら `` などの後方参照を展開する
pub fn replace_target(stc: &StyledTextCtrl, text: &str, regex: bool) -> i32 {
    let msg = if regex {
        SCI_REPLACETARGETRE
    } else {
        SCI_REPLACETARGET
    };
    send_str(stc, msg, usize::MAX, text) as i32
}

/// 先頭に表示されている表示行 (折り返し後の行番号)
pub fn first_visible_line(stc: &StyledTextCtrl) -> i32 {
    send(stc, SCI_GETFIRSTVISIBLELINE, 0, 0) as i32
}

/// 画面に収まる表示行数
pub fn lines_on_screen(stc: &StyledTextCtrl) -> i32 {
    send(stc, SCI_LINESONSCREEN, 0, 0) as i32
}

/// 表示行 → 文書の行
pub fn doc_line_from_visible(stc: &StyledTextCtrl, visible: i32) -> i32 {
    send(stc, SCI_DOCLINEFROMVISIBLE, visible.max(0) as usize, 0) as i32
}

/// 文書の行 → 表示行 (折り返し後の行番号)
pub fn visible_from_doc_line(stc: &StyledTextCtrl, line: i32) -> i32 {
    send(stc, SCI_VISIBLEFROMDOCLINE, line.max(0) as usize, 0) as i32
}

/// 表示行 `visible` が先頭に来るようにスクロールする (文書の末尾付近は収まる位置まで)
pub fn set_first_visible_line(stc: &StyledTextCtrl, visible: i32) {
    send(stc, SCI_SETFIRSTVISIBLELINE, visible.max(0) as usize, 0);
}

/// 文書の行が折り返しで何段になっているか。遅い (行を組み直す) ので、描画のたびに行の数だけ呼ばないこと。
/// 画面に出ている行なら `visible_from_doc_line(line + 1) - visible_from_doc_line(line)` で分かる
pub fn wrap_count(stc: &StyledTextCtrl, line: i32) -> i32 {
    send(stc, SCI_WRAPCOUNT, line as usize, 0) as i32
}

/// 行の高さ (px)
pub fn text_height(stc: &StyledTextCtrl, line: i32) -> i32 {
    send(stc, SCI_TEXTHEIGHT, line as usize, 0) as i32
}

/// スタイルのフォントで文字列を描いたときの幅 (px、ズーム込み)
pub fn text_width(stc: &StyledTextCtrl, style: i32, text: &str) -> i32 {
    send_str(stc, SCI_TEXTWIDTH, style as usize, text) as i32
}

/// 文書位置のクライアント座標 x。1 回ごとに計測用の描画面を作るので遅い (0.2 ms 近く)。描画のたびに
/// 行や文字の数だけ呼ばないこと (`SCI_POINTYFROMPOSITION` / `SCI_WRAPCOUNT` / `SCI_TEXTWIDTH` も同じ)。
/// 行の上端と段の数は `visible_from_doc_line` から計算できる (marks.rs の `paint`)
pub fn point_x_from_position(stc: &StyledTextCtrl, pos: i32) -> i32 {
    send(stc, SCI_POINTXFROMPOSITION, 0, pos as isize) as i32
}

/// クライアント座標に一番近い文書位置 (折り返した段の左端を渡すと、その段の先頭の位置)。
/// `point_*_from_position` と同じく遅い (1 回ごとに計測用の描画面を作る)
pub fn position_from_point(stc: &StyledTextCtrl, x: i32, y: i32) -> i32 {
    const SCI_POSITIONFROMPOINT: i32 = 2022;
    send(stc, SCI_POSITIONFROMPOINT, x as usize, y as isize) as i32
}

/// 文書位置のスタイル番号 (速い)
pub fn style_at(stc: &StyledTextCtrl, pos: i32) -> i32 {
    const SCI_GETSTYLEAT: i32 = 2010;
    send(stc, SCI_GETSTYLEAT, pos as usize, 0) as i32 & 0xFF
}

/// マージンに表示するマーカーのビットマスク
pub fn set_margin_mask(stc: &StyledTextCtrl, margin: i32, mask: i32) {
    send(stc, SCI_SETMARGINMASKN, margin as usize, mask as isize);
}

/// マージンと本文の間隔 (px)
pub fn set_margin_left(stc: &StyledTextCtrl, px: i32) {
    send(stc, SCI_SETMARGINLEFT, 0, px as isize);
}

pub fn margin_left(stc: &StyledTextCtrl) -> i32 {
    send(stc, SCI_GETMARGINLEFT, 0, 0) as i32
}

/// 本文の右側の余白 (px)。折り返しの幅はこのぶん狭くなる
///
/// 値が同じでも Scintilla は文書全体の折り返しをやり直すので、変わったときだけ呼ぶこと
/// (`SCI_SETMARGINLEFT`・`SCI_SETCARETWIDTH`・`SCI_MARKERDEFINE`・`SCI_SETEXTRAASCENT` なども同じ。
/// 変更の有無を自分で確かめるのは `SCI_SETMARGINWIDTHN` くらい)
pub fn set_margin_right(stc: &StyledTextCtrl, px: i32) {
    send(stc, SCI_SETMARGINRIGHT, 0, px as isize);
}

pub fn margin_right(stc: &StyledTextCtrl) -> i32 {
    const SCI_GETMARGINRIGHT: i32 = 2158;
    send(stc, SCI_GETMARGINRIGHT, 0, 0) as i32
}

/// 横スクロールバーの範囲を、描いた行のうちいちばん長いものに合わせて広げさせる
/// (`SCI_SETSCROLLWIDTHTRACKING`)。
///
/// Scintilla は横の範囲を行の長さからは決めず、決まった幅 (既定 2000 px = 半角 250 字ほど) にする。
/// そのままだと、それより長い行はスクロールバーのつまみでは端まで動かせない (矢印のボタンを押した
/// ときだけ、範囲が少しずつ広がる)
pub fn track_scroll_width(stc: &StyledTextCtrl) {
    const SCI_SETSCROLLWIDTHTRACKING: i32 = 2516;
    send(stc, SCI_SETSCROLLWIDTHTRACKING, 1, 0);
}

/// 横スクロールバーの範囲を最初の幅に戻す (文書を入れ替えたとき)。[`track_scroll_width`] は広げる
/// だけで、長い行が無くなっても狭めない
pub fn reset_scroll_width(stc: &StyledTextCtrl) {
    const SCI_SETSCROLLWIDTH: i32 = 2274;
    /// Scintilla の既定の幅 (px)
    const DEFAULT_WIDTH: usize = 2000;
    send(stc, SCI_SETSCROLLWIDTH, DEFAULT_WIDTH, 0);
}

/// マージンの幅 (px)
pub fn margin_width(stc: &StyledTextCtrl, margin: i32) -> i32 {
    send(stc, SCI_GETMARGINWIDTHN, margin as usize, 0) as i32
}

/// テキストマージンに表示する行ごとの文字列とそのスタイル
pub fn margin_set_text(stc: &StyledTextCtrl, line: i32, text: &str) {
    send_str(stc, SCI_MARGINSETTEXT, line as usize, text);
}

pub fn margin_set_style(stc: &StyledTextCtrl, line: i32, style: i32) {
    send(stc, SCI_MARGINSETSTYLE, line as usize, style as isize);
}

/// テキストマージンのその行の文字列が `text` か
pub fn margin_text_is(stc: &StyledTextCtrl, line: i32, text: &str) -> bool {
    const SCI_MARGINGETTEXT: i32 = 2531;
    // lParam が 0 なら長さだけが返る。長さが合うときだけ中身を取る (終端の NUL は書かれない)
    let len = send(stc, SCI_MARGINGETTEXT, line as usize, 0);
    if len != text.len() as isize {
        return false;
    }
    let mut buffer = vec![0u8; text.len()];
    send(
        stc,
        SCI_MARGINGETTEXT,
        line as usize,
        buffer.as_mut_ptr() as isize,
    );
    buffer == text.as_bytes()
}

/// テキストマージンのその行のスタイル
pub fn margin_style(stc: &StyledTextCtrl, line: i32) -> i32 {
    const SCI_MARGINGETSTYLE: i32 = 2533;
    send(stc, SCI_MARGINGETSTYLE, line as usize, 0) as i32
}

/// EVT_STC_CHANGE / EVT_STC_MODIFIED を飛ばす変更の種類を絞る
pub fn set_mod_event_mask(stc: &StyledTextCtrl, mask: i32) {
    send(stc, SCI_SETMODEVENTMASK, mask as usize, 0);
}

/// 行末 (改行文字の手前) の位置
pub fn line_end_position(stc: &StyledTextCtrl, line: i32) -> i32 {
    send(stc, SCI_GETLINEENDPOSITION, line.max(0) as usize, 0) as i32
}

/// 行の中身 (UTF-8 のバイト列。行末の改行も含む)
pub fn line_bytes(stc: &StyledTextCtrl, line: i32) -> Vec<u8> {
    let line = line.max(0) as usize;
    let len = send(stc, SCI_LINELENGTH, line, 0).max(0) as usize;
    // SCI_GETLINE は終端の NUL を書かない。1 バイト多く取っておく
    let mut buffer = vec![0u8; len + 1];
    let copied = send(stc, SCI_GETLINE, line, buffer.as_mut_ptr() as isize).max(0) as usize;
    buffer.truncate(copied.min(len));
    buffer
}

/// 文書の全文。
///
/// `StyledTextCtrl::get_text` は wxString (UTF-16) を経由するので、全文を 2 回変換する (2 MB で 45 ms)。
/// こちらは Scintilla の持つ UTF-8 をそのまま写す (同じ文書で 4 ms 前後)
pub fn text(stc: &StyledTextCtrl) -> String {
    const SCI_GETLENGTH: i32 = 2006;
    const SCI_GETTEXT: i32 = 2182;
    let len = send(stc, SCI_GETLENGTH, 0, 0).max(0) as usize;
    if len == 0 {
        return String::new();
    }
    // SCI_GETTEXT は終端の NUL も書く (wParam は NUL を含めた大きさ)
    let mut buffer = vec![0u8; len + 1];
    let copied = send(stc, SCI_GETTEXT, len + 1, buffer.as_mut_ptr() as isize).max(0) as usize;
    buffer.truncate(copied.min(len));
    // 文書は UTF-8 で入れてあるので、ふつうはそのまま文字列になる
    String::from_utf8(buffer).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// 文書の `start..end` の中身とスタイル: 1 バイトごとに、文字のバイト・スタイルのバイトの順 (速い)
pub fn styled_text(stc: &StyledTextCtrl, start: i32, end: i32) -> Vec<u8> {
    use std::ffi::{c_char, c_long};
    const SCI_GETSTYLEDTEXT: i32 = 2015;
    /// Scintilla.h の `Sci_TextRange` (位置は C の `long`)
    #[repr(C)]
    struct TextRange {
        min: c_long,
        max: c_long,
        text: *mut c_char,
    }
    let len = usize::try_from(end - start).unwrap_or(0);
    if len == 0 {
        return Vec::new();
    }
    // 終端に NUL が 2 つ書かれる
    let mut buffer = vec![0u8; len * 2 + 2];
    let range = TextRange {
        min: start as c_long,
        max: end as c_long,
        text: buffer.as_mut_ptr().cast(),
    };
    send(
        stc,
        SCI_GETSTYLEDTEXT,
        0,
        &range as *const TextRange as isize,
    );
    buffer.truncate(len * 2);
    buffer
}

/// 選択範囲の数 (ふつうは 1。矩形選択や複数選択では 2 以上)
pub fn selections(stc: &StyledTextCtrl) -> i32 {
    send(stc, SCI_GETSELECTIONS, 0, 0) as i32
}

/// 2 つの位置の間の文字数 (バイト数ではなく、UTF-8 の文字数)
pub fn count_characters(stc: &StyledTextCtrl, start: i32, end: i32) -> i32 {
    send(
        stc,
        SCI_COUNTCHARACTERS,
        start.max(0) as usize,
        end.max(0) as isize,
    ) as i32
}

/// 複数の編集を 1 回の Undo にまとめる
pub fn begin_undo_action(stc: &StyledTextCtrl) {
    send(stc, SCI_BEGINUNDOACTION, 0, 0);
}

pub fn end_undo_action(stc: &StyledTextCtrl) {
    send(stc, SCI_ENDUNDOACTION, 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_saturate_instead_of_wrapping() {
        assert_eq!(pos(0), 0);
        assert_eq!(pos(65_575), 65_575);
        assert_eq!(pos(i32::MAX as usize), i32::MAX);
        // `as i32` なら負 (-2147483648) になる値
        assert_eq!(pos(i32::MAX as usize + 1), i32::MAX);
        assert_eq!(pos(usize::MAX), i32::MAX);
        assert_eq!(offset(12), 12);
        // 無効な位置 (-1) は 0
        assert_eq!(offset(-1), 0);
        assert_eq!(offset(i32::MIN), 0);
    }
}
