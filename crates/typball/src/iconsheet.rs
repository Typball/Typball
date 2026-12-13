//! 自前で描くアイコンの見本 (調査用)
//!
//! 環境変数 `TYPBALL_ICON_SHEET` にファイルのパスを入れて起動すると、ウィンドウを出さずに、ツールバー・
//! アクションバー・プレビューのバー・ペインの見出し・タブのアイコンを拡大率ごとに 1 段ずつ並べた絵を
//! そのファイル (PPM) に書いて終わる。拡大率は `TYPBALL_ICON_SHEET_SCALES` (既定は
//! `1,1.25,1.5,1.75,2,2.5,3`)。変数が無ければ何もしない。
//!
//! 手元のモニターの拡大率を変えずに、ほかの拡大率での絵を確かめるのに使う (アイコンは拡大率で線の太さと
//! 座標の丸め方が変わるので、100% で整っていても 150% で崩れることがある)。描くのは本物の描画関数で、
//! 描く先も本物と同じ GDI のビットマップなので、画素は実際のウィンドウと同じになる。ただし文字で描く
//! アイコン (B・I・H、タブの M など) は、ポイント数を増やして近い大きさにしているだけで
//! ([`theme::set_font_scale`])、本物とは 1px ほど違うことがある。
//!
//! 使い方は docs/testing.md の「アイコンを拡大率ごとに確かめる」

use std::io::Write;
use std::path::PathBuf;

use wxdragon::dc::{Point as DcPoint, PolygonFillMode};
use wxdragon::prelude::*;

use crate::actions::Action;
use crate::editor::rgb;
use crate::filetype::FileType;
use crate::previewbar::Glyph;
use crate::settings::PanePosition;
use crate::theme::{self, Dip};
use crate::toolbar::ToolItem;

/// 升目の一辺と、アイコンの背景 (マウスを乗せたときの角丸) の一辺 (DIP)
const CELL: i32 = 34;
const BTN: i32 = 24;

/// 変数があれば見本を書いて `true` を返す (呼び出し側はそのまま終わる)
pub fn dump_if_requested() -> bool {
    let Some(path) = std::env::var_os("TYPBALL_ICON_SHEET") else {
        return false;
    };
    let scales: Vec<f64> = std::env::var("TYPBALL_ICON_SHEET_SCALES")
        .unwrap_or_else(|_| "1,1.25,1.5,1.75,2,2.5,3".to_string())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .filter(|s| (0.5..=8.0).contains(s))
        .collect();
    if let Err(e) = dump(&PathBuf::from(path), &scales) {
        eprintln!("icon sheet: {e}");
    }
    true
}

/// 1 つのアイコンを、升目の中心 (cx, cy) に描く
type Painter = Box<dyn Fn(&dyn DeviceContext, i32, i32, Dip)>;

fn painters() -> Vec<Painter> {
    let ui = theme::ui();
    let mut list: Vec<Painter> = Vec::new();
    for item in ToolItem::ALL {
        list.push(Box::new(move |dc, cx, cy, dip| {
            crate::toolbar::paint_glyph(dc, item, cx, cy, dip, true)
        }));
    }
    for action in Action::ALL {
        list.push(Box::new(move |dc, cx, cy, dip| {
            crate::actionbar::paint_glyph(dc, action, cx, cy, dip)
        }));
    }
    for glyph in [
        Glyph::ZoomOut,
        Glyph::ZoomIn,
        Glyph::Prev,
        Glyph::Next,
        Glyph::SyncToPreview,
        Glyph::SyncToEditor,
    ] {
        list.push(Box::new(move |dc, cx, cy, dip| {
            crate::previewbar::paint_glyph(dc, glyph, cx, cy, dip, ui.text, ui.bar_bg)
        }));
    }
    // ペインの見出し: メニュー・切り離す・戻す・折りたたむ (左 / 右 / 下)
    list.push(Box::new(move |dc, cx, cy, dip| {
        crate::pane::paint_menu_icon(dc, cx, cy, ui.text_dim, dip)
    }));
    for floating in [false, true] {
        list.push(Box::new(move |dc, cx, cy, dip| {
            crate::pane::paint_float_icon(dc, cx, cy, ui.text_dim, floating, dip)
        }));
    }
    for edge in [
        PanePosition::Left,
        PanePosition::Right,
        PanePosition::Bottom,
    ] {
        list.push(Box::new(move |dc, cx, cy, dip| {
            crate::pane::paint_chevron(dc, cx, cy, ui.text_dim, edge, dip)
        }));
    }
    // タブ: 種別のアイコンと閉じるボタン
    for filetype in [FileType::Txt, FileType::Md, FileType::Typ, FileType::Tbdg] {
        list.push(Box::new(move |dc, cx, cy, dip| {
            let size = dip.px(16);
            crate::tabbar::paint_icon(dc, filetype, cx - size / 2, cy - size / 2, size)
        }));
    }
    list.push(Box::new(move |dc, cx, cy, dip| {
        theme::draw_cross(dc, cx, cy, 3, dip, ui.text_dim)
    }));
    // タブの挿入位置の印
    list.push(Box::new(move |dc, cx, cy, dip| {
        crate::tabbar::paint_drop_marker(dc, cx, cy - dip.px(8), dip.px(16), dip)
    }));
    // ツールバーの ▼
    list.push(Box::new(move |dc, cx, cy, dip| {
        let d = |v: i32| dip.px(v);
        dc.set_pen(rgb(ui.text), 1, PenStyle::Solid);
        dc.set_brush(rgb(ui.text), BrushStyle::Solid);
        let pts = [(-3, -1), (3, -1), (0, 2)].map(|(x, y)| DcPoint::new(cx + d(x), cy + d(y)));
        dc.draw_polygon(&pts, 0, 0, PolygonFillMode::OddEven);
    }));
    list
}

fn dump(path: &PathBuf, scales: &[f64]) -> Result<(), String> {
    let painters = painters();
    let ui = theme::ui();
    let dips: Vec<Dip> = scales.iter().map(|s| Dip::scale(*s)).collect();
    let width = dips
        .iter()
        .map(|dip| dip.px(CELL) * painters.len() as i32)
        .max()
        .unwrap_or(0);
    let height: i32 = dips.iter().map(|dip| dip.px(CELL)).sum();
    if width <= 0 || height <= 0 {
        return Err("nothing to draw".to_string());
    }
    let mut bitmap = Bitmap::new(width, height).ok_or("bitmap")?;
    {
        let mut dc = MemoryDC::new();
        dc.select_object(&mut bitmap);
        dc.set_background(rgb(ui.bar_bg));
        dc.clear();
        let mut top = 0;
        for dip in dips {
            let cell = dip.px(CELL);
            let btn = dip.px(BTN);
            theme::set_font_scale(dip.pxf(1.0));
            for (i, paint) in painters.iter().enumerate() {
                let x = cell * i as i32 + (cell - btn) / 2;
                let y = top + (cell - btn) / 2;
                theme::fill_round_rect(&dc, x, y, btn, btn, dip.pxf(4.0), ui.hover_bg);
                paint(&dc, x + btn / 2, y + btn / 2, dip);
            }
            top += cell;
        }
        theme::set_font_scale(1.0);
    }
    let data = bitmap.get_rgba_data().ok_or("pixels")?;
    if data.len() != (width * height * 4) as usize {
        return Err("unexpected pixel count".to_string());
    }
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    out.extend(data.chunks_exact(4).flat_map(|px| [px[0], px[1], px[2]]));
    std::fs::File::create(path)
        .and_then(|mut f| f.write_all(&out))
        .map_err(|e| e.to_string())
}
