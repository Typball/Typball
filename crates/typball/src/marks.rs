//! 不可視文字の記号表示 (改行・ファイルの終わり・空白とタブ・全角空白)
//!
//! 設定 `editor.show_eol` / `show_eof` / `show_whitespace` (表示 > 記号を表示)。
//! 新規文書の改行コード (設定) と違う改行は、種類ごとに違う色で強調する。
//!
//! 記号はフォントの文字ではなく図形で描く。フォントにある文字 (中点や矢印) で出すと、打ち込んだ文字と
//! 見分けにくい (EmEditor も記号は図形で描いている)。半角空白は受け皿の形、タブは矢印、全角空白は枠、
//! 改行は矢印 (LF ↓ / CR ← / CRLF は下りてから左へ折れる)、ファイルの終わりは `EOF` の札。
//! 改行と EOF は行末のすぐ後ろに描く。
//!
//! # 描き方
//!
//! エディタ (Scintilla) には記号を図形で描く機能が無い (同梱の 5.0 は改行記号の色も変えられない) ので、
//! エディタが自分を描いた直後に、同じ描画の中で上から描き足す ([`on_painted`] → [`paint`])。
//!
//! - 描き足す先は、エディタが今使っている描画 (WM_PAINT) の DC。描き直された範囲にだけ描けるので、
//!   描き直された行の記号だけが引き直される。
//! - 別に画面へ描く (`ClientDC`) と、エディタが画面に出した後に記号を重ねることになり、その間の
//!   一瞬だけ記号の無い絵が見える (クリックや入力のたびにちらつく)。エディタのウィンドウを二重バッファに
//!   してあるので (`wxd_Window_BindAfterPaint`)、エディタの絵と記号は 1 回でまとめて画面に出る。
//! - 記号の位置は、できるだけ Scintilla に聞かずに計算する ([`paint`] の「位置の求め方」)。位置を聞く
//!   問い合わせは 1 回が遅く、空白 1 つごとに聞くと空白の多い文書で描画が 0.5 秒かかった。
//!   画面の行の配置は覚えさせておく (`SCI_SETLAYOUTCACHE`)。
//! - 求めた位置は行ごとに控えておき ([`Geometry`])、行の中身もスタイルも変わっていなければ聞き直さない。
//!   スクロールでは同じ行を位置だけずらして描き直すので、新しく見えた行のぶんしか聞かずに済む。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;

use wxdragon::dc::Point as DcPoint;
use wxdragon::prelude::*;

use crate::fileio::LineEnding;
use crate::scintilla;
use crate::settings::Settings;

const SCI_GETCHARAT: i32 = 2007;
const SCI_SETVIEWWS: i32 = 2021;
const SCI_GETMARGINS: i32 = 2253;
const SCI_SETLAYOUTCACHE: i32 = 2272;
/// SC_CACHE_PAGE: 画面に出ている行の配置を覚えておく (既定はキャレットのある行だけ)
const SC_CACHE_PAGE: usize = 2;

/// 新規文書の改行コードと違う改行の色
fn different_colour(eol: LineEnding) -> u32 {
    let c = crate::editor::colors();
    match eol {
        LineEnding::Crlf => c.mark_crlf,
        LineEnding::Lf => c.mark_lf,
        LineEnding::Cr => c.mark_cr,
    }
}

/// エディタの設定 (`editor::apply_settings` から呼ぶ)
pub fn apply_settings(stc: &StyledTextCtrl) {
    // 記号の位置を聞くたびに行を組み直さないように、画面の行の配置を覚えさせる
    scintilla::send(stc, SCI_SETLAYOUTCACHE, SC_CACHE_PAGE, 0);
    // Scintilla 自身の空白表示 (点) は使わない
    scintilla::send(stc, SCI_SETVIEWWS, 0, 0);
}

/// エディタの描画で使っている DC (描画の間だけ有効)
pub struct PaintDc(*mut wxdragon::ffi::wxd_DC_t);

impl DeviceContext for PaintDc {
    fn dc_ptr(&self) -> *mut wxdragon::ffi::wxd_DC_t {
        self.0
    }
}

/// エディタ (`stc`) が自分を描き終えるたびに、同じ描画の中で `f` を呼ぶ。`f` は渡された DC に
/// 描き足す (2 つ目の引数は描き直された範囲、3 つ目は IME で入力している途中かどうか)。
///
/// vendored の wxdragon-sys に足した `wxd_Window_BindAfterPaint` を使う。Scintilla の「描き終えた」
/// 通知 (`EVT_STC_PAINTED`) では早すぎる: wxStyledTextCtrl は裏のビットマップに描いてから、描画
/// ハンドラの終わりにまとめて写す (wxBufferedPaintDC) ので、通知の中で描いたものはその転写で消える
pub fn on_painted(stc: &StyledTextCtrl, f: impl Fn(&PaintDc, Rect, bool) + 'static) {
    type Callback = Box<dyn Fn(&PaintDc, Rect, bool)>;

    unsafe extern "C" fn call(
        userdata: *mut c_void,
        dc: *mut wxdragon::ffi::wxd_DC_t,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        composing: i32,
    ) {
        if dc.is_null() {
            return;
        }
        // SAFETY: userdata は下で Box::into_raw した Callback で、release が呼ばれるまで生きている
        let f = unsafe { &*(userdata as *const Callback) };
        let dc = PaintDc(dc);
        // パニックを C++ へ抜けさせない
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(&dc, Rect::new(x, y, width, height), composing != 0)
        }));
    }
    unsafe extern "C" fn release(userdata: *mut c_void) {
        // SAFETY: ウィンドウが破棄されるときに 1 回だけ呼ばれる
        drop(unsafe { Box::from_raw(userdata as *mut Callback) });
    }

    let boxed: Box<Callback> = Box::new(Box::new(f));
    // SAFETY: stc は生きているウィンドウ。userdata の持ち主は C++ 側に移り、release で返ってくる
    unsafe {
        wxdragon::ffi::wxd_Window_BindAfterPaint(
            stc.handle_ptr(),
            Some(call),
            Box::into_raw(boxed) as *mut c_void,
            Some(release),
        );
    }
}

/// 行の終わりの改行コード。最後の行 (改行で終わらない) は None
fn line_ending_of(stc: &StyledTextCtrl, line: i32, count: i32) -> Option<LineEnding> {
    if line + 1 >= count {
        return None;
    }
    let end = scintilla::line_end_position(stc, line);
    let next = stc.position_from_line(line + 1);
    match next - end {
        2 => Some(LineEnding::Crlf),
        1 => {
            if scintilla::send(stc, SCI_GETCHARAT, end as usize, 0) as u8 == b'\r' {
                Some(LineEnding::Cr)
            } else {
                Some(LineEnding::Lf)
            }
        }
        _ => None,
    }
}

/// 記号を描くときの寸法 (px)。半角 1 文字の幅と行の高さから決める (ズームにも付いていく)
#[derive(Clone, Copy)]
struct Metrics {
    /// 半角 1 文字の幅
    cell: i32,
    /// 線の太さ
    thin: i32,
    /// 矢じりの大きさ
    head: i32,
}

impl Metrics {
    /// 論理ピクセルの寸法を、画面の実ピクセルの寸法にする ([`crate::theme::pixel_scale`])。
    /// 矢じりは実ピクセルの幅から決め直す (論理ピクセルで決めてから掛けるより細かく取れる)
    fn in_pixels(self, scale: i32) -> Metrics {
        let cell = self.cell * scale;
        Metrics {
            cell,
            thin: self.thin * scale,
            head: (cell * 3 / 8).max(2),
        }
    }
}

/// 文字の幅 (px) の控え。エディタの既定のスタイルで 1 文字ずつ測ったもの (下の「位置の求め方」)。
/// フォント・ズーム・画面の拡大率が変わったら捨てる
#[derive(Default)]
struct Widths {
    /// (フォント名, サイズ, ズーム, 拡大率)
    key: (String, i32, i32, i32),
    px: HashMap<char, i32>,
}

thread_local! {
    static WIDTHS: RefCell<Widths> = RefCell::new(Widths::default());
}

impl Widths {
    fn of(&mut self, stc: &StyledTextCtrl, c: char) -> i32 {
        *self.px.entry(c).or_insert_with(|| {
            scintilla::text_width(
                stc,
                crate::editor::STYLE_DEFAULT,
                c.encode_utf8(&mut [0; 4]),
            )
        })
    }
}

/// 描く記号 1 つ (空白・タブ・全角空白)。`x` は行の先頭からの位置
#[derive(Clone)]
struct Mark {
    kind: u8,
    x: i32,
    width: i32,
}

/// 1 行ぶんの記号の位置の控え。位置は行の先頭の x からの相対 (横にスクロールしても変わらない)
struct Geometry {
    /// 行の中身・スタイル・段の数のハッシュ。違っていたら求め直す
    key: u64,
    /// 記号のある段ごとの (行の中の何段目か, 記号)
    rows: Vec<(i32, Vec<Mark>)>,
    /// 行末の位置 (改行・EOF の記号を描く所)。まだ求めていなければ None
    end_x: Option<i32>,
}

/// 控えが使える条件 (行の中身以外で、記号の位置を変えるもの)。違っていたら控えを全部捨てる
#[derive(Default, PartialEq)]
struct Epoch {
    /// 書体 ([`Widths`] の鍵と同じ)
    font: (String, i32, i32, i32),
    tab_px: i32,
    /// エディタの幅と余白 (折り返す位置が決まる)
    width: i32,
    margins: i32,
    left: i32,
    right: i32,
    /// 空白の記号を出すか (出さないときは行の中身を見ていない)
    whitespace: bool,
}

/// 折り返した行の 1 段ぶんの控え。画面からはみ出している行と長い行は、行ごと ([`Geometry`]) ではなく
/// 見えている段ごとに控える。段の先頭の位置は Scintilla に聞くしかなく (1 回 0.2 ms 近い)、スクロール
/// のたびに画面の段の数だけ聞くと、それだけで 10 ms かかる
struct RowGeometry {
    /// 段の文書位置
    start: i32,
    end: i32,
    /// 段の中身とスタイルのハッシュ
    key: u64,
    marks: Vec<Mark>,
    /// 行末の位置 (行の最後の段で、改行・EOF の記号を描くときだけ)
    end_x: Option<i32>,
}

/// エディタ 1 つぶんの控え
#[derive(Default)]
struct GeometryCache {
    epoch: Epoch,
    /// 文書の行番号ごと
    lines: HashMap<i32, Geometry>,
    /// (文書の行番号, 行の中の何段目か) ごと。文書が変わったら全部捨てる (段の区切りが変わる)
    rows: HashMap<(i32, i32), RowGeometry>,
    /// `rows` を作ったときの文書の版 (`editor::revision`)
    revision: u64,
}

/// 控えておく行数の上限 (超えたら捨てて作り直す)
const MAX_CACHED_LINES: usize = 4096;

thread_local! {
    /// エディタごとの記号の位置の控え
    static GEOMETRY: RefCell<HashMap<usize, GeometryCache>> = RefCell::new(HashMap::new());
}

/// エディタを捨てるときに呼ぶ (控えを消す)
pub fn forget(stc: &StyledTextCtrl) {
    GEOMETRY.with(|g| g.borrow_mut().remove(&(stc.handle_ptr() as usize)));
}

/// 記号を出す文字
const MARKED: [char; 3] = [' ', '\t', '\u{3000}'];

/// これより長い行 (バイト数) は、全体を読まずに、画面に見えている部分だけを見る ([`paint`])
const LONG_LINE: usize = 8192;

/// 位置を求める行 ([`measure_line`])
#[derive(Clone, Copy)]
struct Line {
    /// 行末の文書位置
    end: i32,
    /// 行の先頭の x
    x0: i32,
    tab_px: i32,
    /// 半角 1 文字の幅
    cell: i32,
    key: u64,
    /// 行末の位置も要るか
    need_end: bool,
}

/// 位置を求める区間。ふつうは画面の 1 段 (折り返していない行は 1 行ぶん)。長い行を折り返さずに
/// 出しているときは、その行のうち画面に見えている部分
struct Segment<'a> {
    /// 行の中の何段目か
    row: i32,
    /// 区間の文書位置
    start: i32,
    end: i32,
    text: &'a str,
    /// 段の先頭からこの区間の先頭までの幅 (段の先頭から始まるなら 0)
    lead: i32,
}

/// 段 `from` から `to` までの先頭の位置 (`to` が段の数なら、最後は行末)。段の先頭は画面の上の位置から
/// 求めるので、画面に出ている段 (とそのすぐ下) にだけ使うこと
#[allow(clippy::too_many_arguments)]
fn row_bounds(
    stc: &StyledTextCtrl,
    start: i32,
    end: i32,
    x0: i32,
    top: i32,
    row_height: i32,
    rows: i32,
    from: i32,
    to: i32,
) -> Vec<i32> {
    let mut bounds: Vec<i32> = Vec::with_capacity((to - from + 1).max(1) as usize);
    for k in from..=to {
        let pos = if k <= 0 {
            start
        } else if k >= rows {
            end
        } else {
            scintilla::position_from_point(stc, x0, top + k * row_height + row_height / 2)
        };
        let floor = bounds.last().copied().unwrap_or(start);
        bounds.push(pos.clamp(floor, end.max(floor)));
    }
    bounds
}

/// `text` (文書位置 `text_start` から) を、段の先頭の位置 `bounds` で区切る。最初の区切りが段 `first_row`
fn segments_of<'a>(
    text: &'a str,
    text_start: i32,
    bounds: &[i32],
    first_row: i32,
) -> Vec<Segment<'a>> {
    bounds
        .windows(2)
        .enumerate()
        .map(|(i, pair)| Segment {
            row: first_row + i as i32,
            start: pair[0],
            end: pair[1],
            text: text
                .get((pair[0] - text_start) as usize..(pair[1] - text_start) as usize)
                .unwrap_or(""),
            lead: 0,
        })
        .collect()
}

/// 1 行の記号の位置を求める (Scintilla に文字の位置を聞くのはここだけ)。
///
/// - 空白・タブの x は、段の先頭から文字の幅を足して求める ([`layout_segment`])
/// - 足した結果が合っているかを、段ごとに 1 か所だけ Scintilla に聞いて確かめる。合わなければ
///   (太字などで幅の違うスタイルが混ざっている、文字が合成されている、など) その段は空白の並びごとに
///   位置を聞く
fn measure_line(
    stc: &StyledTextCtrl,
    widths: &mut Widths,
    style_widths: &mut HashMap<(i32, char), i32>,
    line: &Line,
    segments: &[Segment],
) -> Geometry {
    let (end, x0) = (line.end, line.x0);
    let mut geometry = Geometry {
        key: line.key,
        rows: Vec::new(),
        end_x: None,
    };
    // 行の先頭からの幅 (タブ位置は行の先頭から数える)
    let mut cum = segments.first().map_or(0, |seg| seg.lead);
    for seg in segments {
        let (seg_start, seg_end, lead) = (seg.start, seg.end, seg.lead);
        let last = seg_end >= end;
        let seg_text = seg.text;
        if !seg_text.contains(MARKED) {
            // 記号の無い段: 次の段のタブ位置のために幅だけ進めることはしない (タブが出てきたら
            // 計算が合わず、その段は聞き直しになるだけ)
            continue;
        }
        let (mut marks, after_last, to_end) =
            layout_segment(stc, widths, seg_text, &mut cum, line.tab_px);
        for mark in &mut marks {
            mark.x += lead;
        }
        let after_last = after_last + lead;
        // 計算が合っているか 1 か所で確かめる: 段の終わりまで分かっていて最後の段ならそこ
        // (改行の記号の位置にも使う)、そうでなければ最後の記号の直後
        let ok = match to_end {
            Some(width) if last => {
                let actual = scintilla::point_x_from_position(stc, end);
                geometry.end_x = Some(actual - x0);
                actual == x0 + lead + width
            }
            _ => {
                let last_mark = seg_text.rfind(MARKED).unwrap_or(0);
                let len = seg_text[last_mark..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
                let pos = seg_start + scintilla::pos(last_mark + len);
                if pos >= seg_end && !last {
                    // 段の終わりの位置は次の段の先頭として返るので、最後の記号の頭で確かめる
                    let width = marks.last().map_or(0, |mark| mark.width);
                    scintilla::point_x_from_position(stc, seg_start + scintilla::pos(last_mark))
                        == x0 + after_last - width
                } else {
                    scintilla::point_x_from_position(stc, pos) == x0 + after_last
                }
            }
        };
        if ok {
            // 2 段目から先の段の終わりにあるタブ: 幅は次のタブ位置までだが、行の先頭からの幅が
            // 分からないので計算できず、聞くこともできない (次の文字は次の段の先頭として返る)。
            // 計算が合わなかったとき (下) と同じく、半角 1 つぶんにする。こうしておかないと、同じ行が、
            // 全体が見えているときと一部だけ見えているときで違う絵になる (求め方が違うので)。
            // 1 段目は行の先頭から数えているので、計算した幅が正しい
            if seg.row > 0 && !last && seg_text.ends_with('\t') {
                if let Some(mark) = marks.last_mut() {
                    mark.width = line.cell;
                }
            }
            geometry.rows.push((seg.row, marks));
            continue;
        }
        // 計算が合わなかった段: 空白の並びごとに先頭の位置を聞き、並びの中は幅を足していく
        let mut marks = Vec::new();
        let mut next_x: Option<i32> = None;
        for (i, c) in seg_text.char_indices() {
            if !MARKED.contains(&c) {
                next_x = None;
                continue;
            }
            let pos = seg_start + i as i32;
            let x = next_x.unwrap_or_else(|| scintilla::point_x_from_position(stc, pos));
            let after = pos + c.len_utf8() as i32;
            let width = if c == '\t' {
                // タブの幅は位置で決まるので、次の文字の位置を聞く (段の終わりなら半角 1 つぶん)
                if after < seg_end || last {
                    (scintilla::point_x_from_position(stc, after) - x).max(1)
                } else {
                    line.cell
                }
            } else {
                let style = scintilla::style_at(stc, pos);
                *style_widths.entry((style, c)).or_insert_with(|| {
                    scintilla::text_width(stc, style, c.encode_utf8(&mut [0; 4]))
                })
            };
            marks.push(Mark {
                kind: if c == '\u{3000}' { b'w' } else { c as u8 },
                x: x - x0,
                width,
            });
            next_x = Some(x + width);
        }
        geometry.rows.push((seg.row, marks));
    }
    if line.need_end && geometry.end_x.is_none() {
        geometry.end_x = Some(scintilla::point_x_from_position(stc, end) - x0);
    }
    geometry
}

/// 画面の 1 段 (折り返していない行は 1 行ぶん、折り返した行はその中の 1 段) の記号の位置を、
/// 問い合わせずに計算で求める。合っているかは呼び出し側が確かめる
///
/// `text` は段の中身、`cum` は行の先頭からこの段の先頭までの幅 (タブ位置は行の先頭から数える)。
/// 戻り値は (記号の一覧, 最後の記号の直後までの幅, 段の終わりまでの幅)。段の終わりまでの幅は、
/// 最後の記号より後ろが ASCII だけのときにだけ求める (それ以外は None。漢字を 1 字ずつ測らないため)
fn layout_segment(
    stc: &StyledTextCtrl,
    widths: &mut Widths,
    text: &str,
    cum: &mut i32,
    tab_px: i32,
) -> (Vec<Mark>, i32, Option<i32>) {
    let base = *cum;
    let last_mark = text.rfind([' ', '\t', '\u{3000}']);
    let mut marks = Vec::new();
    let mut after_last = 0;
    for (i, c) in text.char_indices() {
        if last_mark.is_none_or(|last| i > last) {
            break;
        }
        let width = match c {
            // Scintilla のタブ位置: 行の先頭から数えて、タブ幅の倍数のうち今の位置より 2 px 以上先のもの
            '\t' => ((*cum + 2) / tab_px + 1) * tab_px - *cum,
            _ => widths.of(stc, c),
        };
        if matches!(c, ' ' | '\t' | '\u{3000}') {
            marks.push(Mark {
                kind: if c == '\u{3000}' { b'w' } else { c as u8 },
                x: *cum - base,
                width,
            });
        }
        *cum += width;
        after_last = *cum - base;
    }
    // 最後の記号より後ろ
    let tail = last_mark.map_or(text, |last| {
        let len = text[last..].chars().next().map_or(1, char::len_utf8);
        &text[last + len..]
    });
    let to_end = if tail.is_ascii() && !tail.contains('\t') {
        for c in tail.chars() {
            *cum += widths.of(stc, c);
        }
        Some(*cum - base)
    } else {
        None
    };
    (marks, after_last, to_end)
}

/// 描き直された範囲 (`update`) にかかる行の記号を `dc` に描く。エディタが自分を描き終えるたびに呼ぶ
/// ([`on_painted`])。
///
/// IME で入力している途中 (`composing`) は、キャレットのある行の改行と EOF の記号を描かない。
/// 未確定の文字は IME の窓がエディタの上に重ねて出しているだけで、文書にはまだ入っていない。
/// 確定すると先にその窓が消え、少し遅れて文字が入るので、記号を描いたままだと、窓の下に隠れていた
/// 記号が元の位置に一瞬見えてから行末へ動く
///
/// # 位置の求め方
///
/// 文字の画面上の位置を Scintilla に聞く問い合わせ (`SCI_POINTXFROMPOSITION` など) は、1 回ごとに
/// 計測用の描画面を作るので遅い (1 回 0.2 ms 近く。行の配置を覚えさせていても変わらない)。以前は空白
/// 1 つにつき 4 回聞いていて、空白の多い文書では 1 回の描画に 0.5 秒かかった。今は聞く回数を
/// 1 行あたり 1〜2 回に抑える:
///
/// - 行の上端は聞かずに計算する (画面の何段目かは速く分かる)。描き直された範囲の外の行は何も聞かない
/// - 空白・タブの x は、行の先頭から文字の幅を足して求める ([`layout_segment`])。文字の幅は既定の
///   スタイルで 1 文字ずつ測って控えておく (同じ文字は 1 回だけ)
/// - 足した結果が合っているかを、段ごとに 1 か所だけ Scintilla に聞いて確かめる。合わなければ
///   (太字などで幅の違うスタイルが混ざっている、文字が合成されている、など) その段は空白の並びごとに
///   位置を聞く ([`measure_line`])
/// - 求めた位置は行ごとに控えておく ([`Geometry`])。行の中身・スタイル・段の数が同じで、エディタの幅や
///   書体も同じなら ([`Epoch`])、次に描くときは聞かずに控えを使う。スクロールでは、新しく見えた行の
///   ぶんしか聞かない
/// - 画面からはみ出している行と長い行 ([`LONG_LINE`] 超) は、見えている部分だけを読んで求める (控えは
///   使わない)。折り返した行は見えている段だけ、折り返していない行は見えている桁だけ。1 行が何 MB も
///   ある文書 (改行の無い JSON など) で、描くたびに行の全体を読んだり、何万段ぶんの先頭を聞いたりしない
pub fn paint(
    stc: &StyledTextCtrl,
    settings: &Settings,
    dc: &PaintDc,
    update: Rect,
    composing: bool,
) {
    let e = &settings.editor;
    if !e.show_eol && !e.show_eof && !e.show_whitespace {
        return;
    }
    let count = stc.get_line_count();
    if count <= 0 || update.width <= 0 || update.height <= 0 {
        return;
    }
    let first = scintilla::first_visible_line(stc);
    let screen = scintilla::lines_on_screen(stc);
    let from = scintilla::doc_line_from_visible(stc, first).clamp(0, count - 1);
    let to = scintilla::doc_line_from_visible(stc, first + screen + 1).clamp(from, count - 1);

    let mut widths = WIDTHS.take();
    let key = (
        e.font_face.clone(),
        e.font_size,
        stc.get_zoom(),
        stc.from_dip_int(9600),
    );
    if widths.key != key {
        widths.key = key;
        widths.px.clear();
    }
    let cell = widths.of(stc, ' ').max(3);
    let thin = stc.from_dip_int(1).max(1);
    // 寸法と座標は論理ピクセルで求め (Scintilla が返すのは論理ピクセル)、描くときに実ピクセルへ直す
    let logical = Metrics {
        cell,
        thin,
        head: (cell * 3 / 8).max(2),
    };
    let scale = crate::theme::pixel_scale(dc);
    let m = logical.in_pixels(scale);
    let tab_px = (widths.of(stc, ' ').max(1)) * e.tab_cols();
    let colours = crate::editor::colors();
    let rgb = crate::editor::rgb;
    let base = settings.files.line_ending();

    // 行番号などのマージンには描かない (横にスクロールした行の記号がはみ出す)
    let margins: i32 = (0..scintilla::send(stc, SCI_GETMARGINS, 0, 0) as i32)
        .map(|margin| scintilla::margin_width(stc, margin))
        .sum();
    let size = stc.get_client_size();
    dc.set_clipping_region(margins, 0, (size.width - margins).max(0), size.height);
    // ここから先は実ピクセルの座標で描く (終わりに戻す)
    let unscaled = dc.get_user_scale();
    if scale > 1 {
        dc.set_user_scale(unscaled.0 / scale as f64, unscaled.1 / scale as f64);
    }
    dc.set_brush(rgb(colours.mark), BrushStyle::Transparent);
    // ペンは変わるときだけ作り直す
    let current_pen = Cell::new((u32::MAX, 0));
    let pen = |colour: u32, width: i32| {
        if current_pen.replace((colour, width)) != (colour, width) {
            dc.set_pen(rgb(colour), width, PenStyle::Solid);
        }
    };

    let (update_top, update_bottom) = (update.y, update.y + update.height);
    // 行間 (設定) で足した高さは記号の大きさに入れない: 文字のある高さの中に描く
    let (extra_top, extra_bottom) = crate::editor::line_extra(stc, settings);
    let composing_line = composing.then(|| stc.get_current_line());
    let row_height = scintilla::text_height(stc, from).max(1);
    // 記号の高さ (行の中の文字のある部分)
    let height = (row_height - extra_top - extra_bottom).max(4);
    // 行の先頭の x (どの行も同じ)。最初に要るときに 1 回だけ聞く
    let origin: Cell<Option<i32>> = Cell::new(None);
    let origin_x = |line_start: i32| {
        origin.get().unwrap_or_else(|| {
            let x = scintilla::point_x_from_position(stc, line_start);
            origin.set(Some(x));
            x
        })
    };
    // スタイルごとの空白の幅 (計算が合わなかった段で使う)
    let mut style_widths: HashMap<(i32, char), i32> = HashMap::new();

    // 位置の控え。エディタの幅や書体が変わっていたら捨てる
    let editor_key = stc.handle_ptr() as usize;
    let mut cache = GEOMETRY
        .with(|g| g.borrow_mut().remove(&editor_key))
        .unwrap_or_default();
    let epoch = Epoch {
        font: widths.key.clone(),
        tab_px,
        width: size.width,
        margins,
        left: scintilla::margin_left(stc),
        right: scintilla::margin_right(stc),
        whitespace: e.show_whitespace,
    };
    let revision = crate::editor::revision(stc);
    if cache.epoch != epoch || cache.lines.len() > MAX_CACHED_LINES {
        cache.lines.clear();
        cache.rows.clear();
        cache.epoch = epoch;
    }
    if cache.revision != revision || cache.rows.len() > MAX_CACHED_LINES {
        cache.rows.clear();
        cache.revision = revision;
    }
    let braces = crate::editor::brace_positions(stc);

    let mut row = scintilla::visible_from_doc_line(stc, from);
    for line in from..=to {
        // 行の上端と段の数は、画面の何段目かから計算する (聞くと遅い)
        let next_row = scintilla::visible_from_doc_line(stc, line + 1);
        let rows = next_row - row;
        let line_top = (row - first) * row_height;
        row = next_row;
        // 折りたたまれて見えない行 / 描き直されなかった行 (前に描いた記号がそのまま残っている)
        if rows <= 0 || line_top + rows * row_height <= update_top || line_top >= update_bottom {
            continue;
        }
        let start = stc.position_from_line(line);
        let end = scintilla::line_end_position(stc, line);
        let eol = line_ending_of(stc, line, count);
        let draw_end = composing_line != Some(line)
            && match eol {
                Some(_) => e.show_eol,
                None => e.show_eof,
            };
        // 描き直す範囲と画面の両方に掛かっている段 (k0 以上 k1 未満)
        let k0 = ((update_top.max(0) - line_top).max(0) / row_height).min(rows);
        let k1 = ((update_bottom.min(size.height) - line_top + row_height - 1) / row_height)
            .clamp(k0, rows);
        if k0 >= k1 {
            continue;
        }
        // 行末 (改行・EOF の記号) が描き直す範囲にあるか
        let end_visible = draw_end && k1 == rows;
        // 控えを使うのは、行の全体が画面に収まっていて (段の先頭は画面の上の位置から求める)、
        // 長すぎない行だけ。それ以外は見えている部分だけを毎回求める
        let whole = line_top >= 0
            && line_top + rows * row_height <= size.height
            && (end - start) as usize <= LONG_LINE;
        let measured;
        let mut uncache = false;
        let (x0, geometry): (i32, &Geometry) = if whole {
            // 行の中身とスタイル (1 文字ごとに、文字のバイト・スタイルのバイトの順)。控えの鍵にもする
            let styled = scintilla::styled_text(stc, start, end);
            let bytes: Vec<u8> = if e.show_whitespace {
                styled.iter().step_by(2).copied().collect()
            } else {
                Vec::new()
            };
            let text = std::str::from_utf8(&bytes).unwrap_or("");
            if !text.contains(MARKED) && !draw_end {
                continue;
            }
            let x0 = origin_x(start);
            let key = crate::editor::hash_of(&(styled.as_slice(), rows));
            // 対応括弧の強調が掛かっている行は控えない (強調は描くときだけ太字になり、スタイルには出ない)
            let plain = !braces.iter().any(|pos| (start..=end).contains(pos));
            let known = plain
                && cache
                    .lines
                    .get(&line)
                    .is_some_and(|g| g.key == key && (!draw_end || g.end_x.is_some()));
            if !known {
                let segments = if text.contains(MARKED) {
                    let bounds =
                        row_bounds(stc, start, end, x0, line_top, row_height, rows, 0, rows);
                    segments_of(text, start, &bounds, 0)
                } else {
                    Vec::new()
                };
                let geometry = measure_line(
                    stc,
                    &mut widths,
                    &mut style_widths,
                    &Line {
                        end,
                        x0,
                        tab_px,
                        cell: logical.cell,
                        key,
                        need_end: draw_end,
                    },
                    &segments,
                );
                cache.lines.insert(line, geometry);
            }
            uncache = !plain;
            let Some(geometry) = cache.lines.get(&line) else {
                continue;
            };
            (x0, geometry)
        } else {
            let x0 = origin_x(start);
            let target = Line {
                end,
                x0,
                tab_px,
                cell: logical.cell,
                key: 0,
                need_end: end_visible,
            };
            if !e.show_whitespace {
                if !end_visible {
                    continue;
                }
                measured = measure_line(stc, &mut widths, &mut style_widths, &target, &[]);
            } else if rows == 1 {
                // 折り返していない行: 見えている桁だけ (記号が端で切れないよう、前後に少し広げる)
                let y = line_top + row_height / 2;
                let left = (scintilla::position_from_point(stc, margins, y) - 8).max(start);
                let right = (scintilla::position_from_point(stc, size.width, y) + 8).min(end);
                let bytes: Vec<u8> = scintilla::styled_text(stc, left, right.max(left))
                    .iter()
                    .step_by(2)
                    .copied()
                    .collect();
                // 広げた端が文字の途中なら、文字の境目まで縮める
                let skip = if left > start {
                    bytes.iter().take_while(|b| (**b & 0xC0) == 0x80).count()
                } else {
                    0
                };
                let text = match std::str::from_utf8(&bytes[skip..]) {
                    Ok(text) => text,
                    Err(error) => {
                        std::str::from_utf8(&bytes[skip..skip + error.valid_up_to()]).unwrap_or("")
                    }
                };
                if !text.contains(MARKED) && !end_visible {
                    continue;
                }
                let seg_start = left + scintilla::pos(skip);
                let lead = if seg_start > start {
                    scintilla::point_x_from_position(stc, seg_start) - x0
                } else {
                    0
                };
                let segment = Segment {
                    row: 0,
                    start: seg_start,
                    end: seg_start + scintilla::pos(text.len()),
                    text,
                    lead,
                };
                measured = measure_line(stc, &mut widths, &mut style_widths, &target, &[segment]);
            } else {
                // 折り返した行: 見えている段だけ。段の先頭の位置は、控えてあればそれを使う
                // (前の段の終わりでもある)
                let mut bounds: Vec<i32> = Vec::with_capacity((k1 - k0 + 1) as usize);
                for k in k0..=k1 {
                    let pos = if k <= 0 {
                        start
                    } else if k >= rows {
                        end
                    } else if let Some(row) = cache.rows.get(&(line, k)) {
                        row.start
                    } else if let Some(row) = cache.rows.get(&(line, k - 1)) {
                        row.end
                    } else {
                        let y = line_top + k * row_height + row_height / 2;
                        scintilla::position_from_point(stc, x0, y)
                    };
                    let floor = bounds.last().copied().unwrap_or(start);
                    bounds.push(pos.clamp(floor, end.max(floor)));
                }
                let from_pos = bounds[0];
                let styled = scintilla::styled_text(stc, from_pos, bounds[bounds.len() - 1]);
                let mut geometry = Geometry {
                    key: 0,
                    rows: Vec::new(),
                    end_x: None,
                };
                for (i, pair) in bounds.windows(2).enumerate() {
                    let k = k0 + i as i32;
                    let (a, b) = (pair[0], pair[1]);
                    let part = styled
                        .get(((a - from_pos) * 2) as usize..((b - from_pos) * 2) as usize)
                        .unwrap_or(&[]);
                    let key = crate::editor::hash_of(&part);
                    let need_end = end_visible && k == rows - 1;
                    // 対応括弧の強調が掛かっている段は控えない
                    let plain = !braces.iter().any(|pos| (a..=b).contains(pos));
                    let known = plain
                        && cache.rows.get(&(line, k)).is_some_and(|row| {
                            row.start == a
                                && row.end == b
                                && row.key == key
                                && (!need_end || row.end_x.is_some())
                        });
                    if !known {
                        let bytes: Vec<u8> = part.iter().step_by(2).copied().collect();
                        let segment = Segment {
                            row: k,
                            start: a,
                            end: b,
                            text: std::str::from_utf8(&bytes).unwrap_or(""),
                            lead: 0,
                        };
                        let row = measure_line(
                            stc,
                            &mut widths,
                            &mut style_widths,
                            &Line { need_end, ..target },
                            &[segment],
                        );
                        cache.rows.insert(
                            (line, k),
                            RowGeometry {
                                start: a,
                                end: b,
                                key,
                                marks: row.rows.into_iter().next().map_or(Vec::new(), |r| r.1),
                                end_x: row.end_x,
                            },
                        );
                    }
                    if let Some(row) = cache.rows.get(&(line, k)) {
                        if !row.marks.is_empty() {
                            geometry.rows.push((k, row.marks.clone()));
                        }
                        if need_end {
                            geometry.end_x = row.end_x;
                        }
                    }
                    if !plain {
                        cache.rows.remove(&(line, k));
                    }
                }
                measured = geometry;
            }
            (x0, &measured)
        };

        pen(colours.mark, 1);
        for (k, marks) in &geometry.rows {
            // 描き直す範囲に無い段は、前に描いた記号がそのまま残っている
            if *k < k0 || *k >= k1 {
                continue;
            }
            let y = line_top + k * row_height + extra_top;
            for mark in marks {
                let x = x0 + mark.x;
                // 横にスクロールして見えなくなっている記号
                if x + mark.width < margins || x > size.width {
                    continue;
                }
                draw_mark(
                    dc,
                    &m,
                    &pen,
                    colours.mark,
                    mark.kind,
                    x * scale,
                    y * scale,
                    mark.width * scale,
                    height * scale,
                );
            }
        }
        if end_visible {
            // 改行と EOF は行末のすぐ後ろ (折り返した行は最後の段)
            let x = x0 + geometry.end_x.unwrap_or(0);
            let y = line_top + (rows - 1) * row_height + extra_top;
            match eol {
                Some(eol) => {
                    // 設定と違う改行は色で強調する。線は同じ細さ: 太いペンは線の左右どちらかに寄って
                    // 描かれるので、矢印が左右対称にならない。矢印は太さ 1 のペンで塗って描く (fill)
                    let colour = if eol == base {
                        colours.mark
                    } else {
                        different_colour(eol)
                    };
                    pen(colour, 1);
                    draw_line_ending(
                        dc,
                        &m,
                        eol,
                        (x + logical.thin) * scale,
                        y * scale,
                        height * scale,
                    );
                }
                None => {
                    // 札は文字を描くので、論理ピクセルの座標のまま描く (文字の大きさが拡大率に付いてくる)
                    if scale > 1 {
                        dc.set_user_scale(unscaled.0, unscaled.1);
                    }
                    draw_eof(dc, stc, settings, &logical, x, y, height);
                    if scale > 1 {
                        dc.set_user_scale(unscaled.0 / scale as f64, unscaled.1 / scale as f64);
                    }
                    // draw_eof はペンを替える
                    current_pen.set((u32::MAX, 0));
                }
            }
        }
        if uncache {
            cache.lines.remove(&line);
        }
    }
    if scale > 1 {
        dc.set_user_scale(unscaled.0, unscaled.1);
    }
    dc.destroy_clipping_region();
    WIDTHS.set(widths);
    GEOMETRY.with(|g| g.borrow_mut().insert(editor_key, cache));
}

/// 空白・タブ・全角空白の記号を 1 つ描く。半角空白は太さ 1 のペンで塗る (fill)。タブと全角空白は線の太さ
#[allow(clippy::too_many_arguments)]
fn draw_mark(
    dc: &PaintDc,
    m: &Metrics,
    pen: &impl Fn(u32, i32),
    colour: u32,
    kind: u8,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    match kind {
        b' ' => {
            pen(colour, 1);
            draw_space(dc, m.thin, x, y, width, height);
        }
        b'\t' => {
            // 下に、タブの幅いっぱいの受け皿 (半角空白と同じ形)。どこまでがタブかが分かる
            pen(colour, 1);
            draw_space(dc, m.thin, x, y, width, height);
            pen(colour, m.thin);
            draw_tab(dc, m, x, y, width, height);
        }
        _ => {
            pen(colour, m.thin);
            draw_wide_space(dc, x, y, width, height);
        }
    }
}

// 描く呼び出しは 1 回ごとに時間がかかる (数 µs。空白は画面に何百個も出る) ので、記号 1 つを
// なるべく少ない呼び出しで描く。折れ線 (`draw_lines`) は最後の点の画素だけ描かない

/// 塗った長方形 (左上 `x`, `y`・幅 `w`・高さ `h`)。太さ 1 のペンで 1 本ずつ引く: 線の端の画素や
/// 太いペンの角の扱いに頼らないので、角まで欠けずに出る (呼ぶ前にペンの太さを 1 にしておくこと)。
/// 縦長なら縦線、横長なら横線で引く (本数の少ない方)
fn fill(dc: &PaintDc, x: i32, y: i32, w: i32, h: i32) {
    if h > w {
        for column in 0..w.max(0) {
            dc.draw_line(x + column, y, x + column, y + h);
        }
    } else {
        for row in 0..h.max(0) {
            dc.draw_line(x, y + row, x + w, y + row);
        }
    }
}

/// 半角空白: 文字の下の方に受け皿の形 (両端が少し立った下線)。`t` は線の太さ。
/// タブの下にも、タブの幅 (`width`) で同じものを描く
fn draw_space(dc: &PaintDc, t: i32, x: i32, y: i32, width: i32, height: i32) {
    let left = x + t;
    let w = width - 2 * t;
    if w < 3 * t {
        return;
    }
    // 底の線の位置と、両端の立ち上がりの高さ
    let bottom = y + height - (height / 5).max(2) + t;
    let rise = ((height / 7).max(2) - t).max(t);
    if t == 1 {
        // 太さ 1 なら折れ線 1 本で同じ形になる: 左の立ち上がり → 底 → 右の立ち上がり
        let right = left + w - 1;
        dc.draw_lines(
            &[
                DcPoint::new(left, bottom - rise),
                DcPoint::new(left, bottom),
                DcPoint::new(right, bottom),
                DcPoint::new(right, bottom - rise - 1),
            ],
            0,
            0,
        );
        return;
    }
    fill(dc, left, bottom - rise, t, rise + t);
    fill(dc, left, bottom, w, t);
    fill(dc, left + w - t, bottom - rise, t, rise + t);
}

/// タブ: 先頭に右向きの矢印 (タブの幅が広くても矢印は 1 文字半まで)。折れ線 1 本で描く:
/// 軸 → 上の矢じり → 先へ戻る → 下の矢じり → 先へ戻る。タブの幅は下の受け皿で示す ([`draw_mark`])
fn draw_tab(dc: &PaintDc, m: &Metrics, x: i32, y: i32, width: i32, height: i32) {
    let left = x + 1;
    let right = x + width.min(m.cell * 3 / 2).max(m.cell) - 2;
    let mid = y + height * 11 / 20;
    let tip = DcPoint::new(right, mid);
    dc.draw_lines(
        &[
            DcPoint::new(left, mid),
            tip,
            DcPoint::new(right - m.head, mid - m.head),
            tip,
            DcPoint::new(right - m.head, mid + m.head),
            tip,
        ],
        0,
        0,
    );
}

/// 全角空白: 枠
fn draw_wide_space(dc: &PaintDc, x: i32, y: i32, width: i32, height: i32) {
    let inset = (height / 6).max(2);
    dc.draw_rectangle(
        x + 1,
        y + inset,
        (width - 2).max(2),
        (height - inset * 2).max(2),
    );
}

/// 改行: 行末のすぐ後ろに矢印。LF は下向き、CR は左向き、CRLF は下りてから左へ折れる。
/// どれも半角 1 文字の幅に収める
fn draw_line_ending(dc: &PaintDc, m: &Metrics, eol: LineEnding, x: i32, y: i32, height: i32) {
    let t = m.thin;
    let top = y + height / 5;
    // 矢印の下の端 (この行まで描く)
    let bottom = y + height - (height / 5).max(2);
    // 横向きの矢印の左右の端 (半角 1 文字ぶんの中。`right` の列まで描く)
    let left = x + 1;
    let right = x + m.cell - 2;
    // 横向きの矢じりは、幅に収まるように小さめにする
    let head = m.head.min((right - left) / 2).max(2);
    match eol {
        LineEnding::Lf => {
            // 軸は 1 文字の幅の中央。矢じりは軸の左右に同じだけ開く
            let shaft = x + (m.cell - t) / 2;
            fill(dc, shaft, top, t, bottom + 1 - top);
            head_down(dc, shaft, bottom, t, m.head);
        }
        LineEnding::Cr => {
            let shaft = y + height * 11 / 20 - t / 2;
            fill(dc, left, shaft, right + 1 - left, t);
            // 折れ曲がりが無いぶん、矢じりは LF と同じ大きさまで取れる
            head_left(dc, left, shaft, t, m.head.min(right - left - 2).max(2));
        }
        LineEnding::Crlf => {
            // 矢じりの下の端が `bottom` に来る高さで左へ折れる
            let shaft = bottom + 1 - t - head;
            fill(dc, right + 1 - t, top, t, shaft + t - top);
            fill(dc, left, shaft, right + 1 - left, t);
            head_left(dc, left, shaft, t, head);
        }
    }
}

/// 斜めの線 (45°) の、1 行 (1 列) ぶんの長さ。太さ `t` の線に見える長さ (t × √2 を丸めたもの)
fn diagonal(t: i32) -> i32 {
    ((t * 14 + 5) / 10).max(1)
}

/// 下向きの矢じり: 軸 (左端 `shaft`・太さ `t`) の先 (`tip` の行) から、左右へ `size` 画素ずつ斜めに上がる。
/// 1 行ずつ、軸をはさんで左右同じ位置に打つので、必ず左右対称になる
fn head_down(dc: &PaintDc, shaft: i32, tip: i32, t: i32, size: i32) {
    let d = diagonal(t);
    for step in 1..=size {
        fill(dc, shaft - step, tip - step, d, 1);
        fill(dc, shaft + t + step - d, tip - step, d, 1);
    }
}

/// 左向きの矢じり: 軸 (上端 `shaft`・太さ `t`) の先 (`tip` の列) から、上下へ `size` 画素ずつ斜めに開く
fn head_left(dc: &PaintDc, tip: i32, shaft: i32, t: i32, size: i32) {
    let d = diagonal(t);
    for step in 1..=size {
        fill(dc, tip + step, shaft - step, 1, d);
        fill(dc, tip + step, shaft + t + step - d, 1, d);
    }
}

/// ファイルの終わり: 記号の色で塗った角の丸い札に、太字の `EOF` を地の色で抜く
fn draw_eof(
    dc: &PaintDc,
    stc: &StyledTextCtrl,
    settings: &Settings,
    m: &Metrics,
    x: i32,
    y: i32,
    height: i32,
) {
    let colours = crate::editor::colors();
    let rgb = crate::editor::rgb;
    // 本文より少し小さい太字 (ズームにも付いていく)
    let Some(font) = crate::editor::font(settings, stc.get_zoom() - 2, true) else {
        return;
    };
    dc.set_font(&font);
    let (text_width, text_height) = dc.get_text_extent("EOF");
    let pad = (m.cell / 2).max(3);
    let badge_height = text_height.min(height - m.thin * 2).max(4);
    let left = x + m.thin * 3;
    let top = y + (height - badge_height) / 2;
    dc.set_pen(rgb(colours.mark), m.thin, PenStyle::Solid);
    dc.set_brush(rgb(colours.mark), BrushStyle::Solid);
    dc.draw_rounded_rectangle(
        left,
        top,
        text_width + pad * 2,
        badge_height,
        (badge_height / 4).max(2) as f64,
    );
    dc.set_background_mode(BackgroundMode::Transparent);
    dc.set_text_foreground(rgb(colours.bg));
    dc.draw_text("EOF", left + pad, top + (badge_height - text_height) / 2);
    dc.set_brush(rgb(colours.mark), BrushStyle::Transparent);
}
