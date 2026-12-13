//! 自前描画する部品 (タブバー・ペインのヘッダ・アクションバー) で共通の配色とフォント、
//! ドラッグ中に出すカーソルの生成、ライト / ダークの判定
//!
//! 配色はウィンドウ・エディタ・プレビューで別々に選べる (設定の `theme`)。どれが暗いかは
//! [`refresh`] で決めて覚えておき、描画のたびに [`ui`] / [`editor_dark`] / [`preview_dark`] で引く。
//! ウィンドウ (wx の部品) の明暗は [`set_appearance`] で wx に指示する (起動時と設定の変更時)。

use std::sync::atomic::{AtomicBool, Ordering};

use wxdragon::dc::{Point as DcPoint, PolygonFillMode};
use wxdragon::prelude::*;

use crate::editor::rgb;
use crate::settings::{Settings, Theme};

/// 自前で描く部品の配色
pub struct UiPalette {
    /// バーの背景 (ウィンドウの背景と同系)
    pub bar_bg: u32,
    /// バーやタブの境界線
    pub border: u32,
    /// 選択されていないタブ
    pub tab_inactive: u32,
    /// マウスが乗っているタブ
    pub tab_hover: u32,
    /// 選択中のタブ (ページとつながって見える色)
    pub tab_active: u32,
    /// 通常の文字色
    pub text: u32,
    /// 控えめな文字色 (ヘッダのタイトルなど)
    pub text_dim: u32,
    /// ボタンにマウスが乗ったときの背景
    pub hover_bg: u32,
    /// ボタンを押している間の背景
    pub pressed_bg: u32,
    /// 閉じるボタンにマウスが乗ったときの背景 (Windows 風の赤)
    pub close_hover: u32,
    /// ペインのヘッダの背景
    pub header_bg: u32,
    /// タブバーの挿入位置マーカーと ↓ バッジの色
    pub drop_marker: u32,
    /// ペインのつまみ (ドラッグできる印)
    pub grip: u32,
    /// タブの文書アイコンの紙と線
    pub icon_paper: u32,
    pub icon_edge: u32,
    pub icon_line: u32,
}

pub const LIGHT: UiPalette = UiPalette {
    bar_bg: 0xf0f0f0,
    border: 0xc8c8c8,
    tab_inactive: 0xe2e2e2,
    tab_hover: 0xebebeb,
    tab_active: 0xffffff,
    text: 0x1a1a1a,
    text_dim: 0x505050,
    hover_bg: 0xd6d6d6,
    pressed_bg: 0xc0c0c0,
    close_hover: 0xe81123,
    header_bg: 0xe8e8e8,
    drop_marker: 0x0b5cad,
    grip: 0xa0a0a0,
    icon_paper: 0xffffff,
    icon_edge: 0x8a8a8a,
    icon_line: 0x9a9a9a,
};

/// Windows 11 のダークモード (wx の既定はウィンドウ 0x191919・ボタン 0x333333) に合わせた暗い配色
pub const DARK: UiPalette = UiPalette {
    bar_bg: 0x202020,
    border: 0x454545,
    tab_inactive: 0x2b2b2b,
    tab_hover: 0x353535,
    tab_active: 0x1e1e1e,
    text: 0xe6e6e6,
    text_dim: 0xb0b0b0,
    hover_bg: 0x404040,
    pressed_bg: 0x505050,
    close_hover: 0xc42b1c,
    header_bg: 0x2b2b2b,
    drop_marker: 0x4c9be8,
    grip: 0x707070,
    icon_paper: 0x3a3a3a,
    icon_edge: 0x9a9a9a,
    icon_line: 0x8a8a8a,
};

static UI_DARK: AtomicBool = AtomicBool::new(false);
static EDITOR_DARK: AtomicBool = AtomicBool::new(false);
static PREVIEW_DARK: AtomicBool = AtomicBool::new(false);

/// 今の自前描画の配色 (ウィンドウの設定)
pub fn ui() -> &'static UiPalette {
    if ui_dark() {
        &DARK
    } else {
        &LIGHT
    }
}

/// ウィンドウ (wx の部品と自前描画) が暗いか
pub fn ui_dark() -> bool {
    UI_DARK.load(Ordering::Relaxed)
}

/// エディタが暗いか
pub fn editor_dark() -> bool {
    EDITOR_DARK.load(Ordering::Relaxed)
}

/// プレビューが暗いか
pub fn preview_dark() -> bool {
    PREVIEW_DARK.load(Ordering::Relaxed)
}

/// OS がアプリにダークモードを求めているか (Windows: 設定 → 個人用設定 → 色 → 「アプリ モード」)。
/// ウィンドウの配色 (wx) とは別に見る: ウィンドウをライトにしていてもエディタは OS に従える
#[cfg(windows)]
pub fn system_dark() -> bool {
    use crate::win32::wide;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: 文字列は NUL 終端、data / size は DWORD 1 つ分の領域を指す
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    rc == 0 && data == 0
}

/// GTK / macOS は wx の見た目がそのまま OS に従う
#[cfg(not(windows))]
pub fn system_dark() -> bool {
    wxdragon::appearance::is_system_dark_mode()
}

fn resolve(theme: Theme) -> bool {
    match theme {
        Theme::System => system_dark(),
        Theme::Light => false,
        Theme::Dark => true,
    }
}

/// 起動時に配色を決める。最初のウィンドウを作る前に呼ぶ (作った後でも効くが、ライトで描いてから
/// 塗り直すのでちらつく)。起動後の変更は [`set_appearance`] + [`repaint_native`] + [`refresh`]
pub fn init_ui(settings: &Settings) {
    set_appearance(settings.general.theme);
    refresh(settings);
}

/// ウィンドウ (wx の部品) の明暗を wx に指示する。失敗 (古い Windows) ならライトのまま。
/// どちらで描いているかは [`refresh`] が wx に問い合わせる。
///
/// 起動後に呼んだ場合、wx (3.3.4 MSW) は最上位のウィンドウ 1 つにだけ WM_SYSCOLORCHANGE を送って
/// 塗り直させる (タイトルバー・メニュー・各部品のテーマ)。ほかのウィンドウは [`repaint_native`] で知らせる
pub fn set_appearance(theme: Theme) {
    use wxdragon::appearance::{get_app, AppAppearance, Appearance};
    let appearance = match theme {
        Theme::System => Appearance::System,
        Theme::Light => Appearance::Light,
        Theme::Dark => Appearance::Dark,
    };
    if let Some(app) = get_app() {
        let _ = app.set_appearance(appearance);
    }
}

/// 開いているトップレベルウィンドウに WM_SYSCOLORCHANGE を送り、wx に明暗を当て直させる
/// (wx は受け取ったウィンドウと子に MSWSetDarkOrLightMode をかけ、SysColourChanged を流す)
#[cfg(windows)]
pub fn repaint_native(frames: &[Frame]) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SYSCOLORCHANGE};
    for frame in frames {
        let hwnd = frame.get_handle();
        if !hwnd.is_null() {
            // SAFETY: 生きているトップレベルウィンドウに、同じ UI スレッドから引数無しのメッセージを送る
            unsafe { SendMessageW(hwnd as _, WM_SYSCOLORCHANGE, 0, 0) };
        }
    }
}

/// GTK / macOS は SetAppearance が既存のウィンドウにもすぐ効く
#[cfg(not(windows))]
pub fn repaint_native(_frames: &[Frame]) {}

/// 何が変わったか ([`refresh`] の結果)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub ui: bool,
    pub editor: bool,
    pub preview: bool,
}

/// 設定と OS の状態からエディタ・プレビューの明暗を決め直す (設定の変更時・OS の配色の変更時)。
/// ウィンドウは wx が今どちらで描いているかを読み直すだけ (「システムに従う」なら OS に追従する)
pub fn refresh(settings: &Settings) -> Changed {
    // wx が実際に暗く描いているか (Windows: 「システムに従う」なら OS の今の設定、ダーク / ライトの
    // 指定ならその通り)。自前描画もそれに合わせる
    let ui = wxdragon::appearance::is_system_dark_mode();
    let editor = resolve(settings.editor.theme);
    let preview = resolve(settings.preview.theme);
    Changed {
        ui: UI_DARK.swap(ui, Ordering::Relaxed) != ui,
        editor: EDITOR_DARK.swap(editor, Ordering::Relaxed) != editor,
        preview: PREVIEW_DARK.swap(preview, Ordering::Relaxed) != preview,
    }
}

/// ウィンドウの拡大率 (DPI / 96)。自前で描く部品の寸法・座標は DIP (拡大率 100% 換算) で書き、
/// 描画・当たり判定・サイズ指定のたびにこれで実ピクセルに直す。
///
/// Windows (Per-Monitor V2) の wx はウィンドウ座標が実ピクセルで、拡大率はモニターごとに違う。
/// 一方フォントは wx が描く先のウィンドウの DPI に合わせて大きくする (wxMSWDCImpl::SetFont の
/// WXAdjustToPPI) ので、寸法を固定ピクセルで書くと 175% のモニターでは文字だけが大きくなって
/// 枠からはみ出す (タブの "M" やアクションバーの "B" が欠けた)。拡大率はウィンドウが別の
/// モニターへ移ると変わるので、覚えておかずに使う直前に取る。GTK / macOS は論理座標なので常に 1
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dip(f64);

impl Dip {
    pub fn of<W: WxWidget>(window: &W) -> Dip {
        // from_dip_int は DPI / 96 を掛けて丸めるので、大きな値で割合を取る
        const BASE: i32 = 9600;
        let scaled = window.from_dip_int(BASE);
        Dip(if scaled > 0 {
            scaled as f64 / BASE as f64
        } else {
            1.0
        })
    }

    /// 拡大率を直接指定する (アイコンの見本用。普段は [`Dip::of`] でウィンドウから取る)
    pub fn scale(scale: f64) -> Dip {
        Dip(scale)
    }

    /// DIP → 実ピクセル
    pub fn px(self, v: i32) -> i32 {
        (v as f64 * self.0).round() as i32
    }

    /// DIP → 実ピクセル (小数。角丸の半径など)
    pub fn pxf(self, v: f64) -> f64 {
        v * self.0
    }

    /// 絵 (アイコン) の線の太さ。100% で 1px の線を拡大率に合わせて太らせる (150% 以上で 2px)
    pub fn pen(self) -> i32 {
        self.px(1).max(1)
    }
}

/// OS の既定 GUI フォントが取れなかったときの UI フォント: OS の標準的な日本語フォント
const SYSTEM_FONT_FACE: &str = if cfg!(target_os = "windows") {
    "Yu Gothic UI"
} else if cfg!(target_os = "macos") {
    "Hiragino Sans"
} else {
    "Noto Sans CJK JP"
};

/// UI 部品 (タブバー・ペインのヘッダ・アクションバーなど) のフォント。OS の既定の GUI フォント
/// (メニューと同じ。Windows 11 なら Yu Gothic UI 9pt) に合わせ、`delta_pt` でポイント数を増減する。
/// 設定のフォントはエディタの中身だけに使い、ここでは見ない
pub fn ui_font(bold: bool, italic: bool, delta_pt: i32) -> Option<Font> {
    let system = SystemSettings::get_font(SystemFont::DefaultGuiFont);
    let face = system
        .as_ref()
        .map(|f| f.get_face_name())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| SYSTEM_FONT_FACE.to_string());
    let base = system_font_size(system.as_ref());
    Font::builder()
        .with_face_name(&face)
        .with_point_size((base + delta_pt).clamp(5, 24))
        .with_weight(if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        })
        .with_style(if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        })
        .build()
}

/// OS の既定の GUI フォントのポイント数 (取れなければ 9)
fn system_font_size(system: Option<&Font>) -> i32 {
    system
        .map(|f| f.get_point_size())
        .filter(|pt| *pt > 0)
        .unwrap_or(9)
}

/// UI フォント ([`ui_font`]) の大きさ (pt)
pub fn ui_font_size() -> i32 {
    system_font_size(SystemSettings::get_font(SystemFont::DefaultGuiFont).as_ref())
}

/// ペインの中身 (アウトライン・コンソール) のフォント。UI フォントの大きさを `pt` にしたもの
/// (設定の値。0 なら UI フォントのまま)
pub fn pane_font(pt: i32, bold: bool) -> Option<Font> {
    let delta = if pt > 0 { pt - ui_font_size() } else { 0 };
    ui_font(bold, false, delta)
}

/// 塗りつぶしの角丸矩形 (枠線無し)
pub fn fill_round_rect(
    dc: &dyn DeviceContext,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r: f64,
    colour: u32,
) {
    dc.set_pen(rgb(colour), 1, PenStyle::Solid);
    dc.set_brush(rgb(colour), BrushStyle::Solid);
    dc.draw_rounded_rectangle(x, y, w, h, r);
}

/// アイコンの細い線 (拡大率 100% で太さ 1px の線) と、その線で囲んだ矩形を描く筆。
/// 座標は絵の中心 (cx, cy) からの DIP で、100% のときの画素の番号と同じ。
///
/// 細い線を `set_pen(.., dip.pen(), ..)` + `draw_line` でそのまま描くと、拡大率 150% 以上で絵が崩れる:
/// - 太さ 1 の線は終点の画素を描かないので、座標は「終点の 1 つ先」まで書く (7 画素の線は x から x + 7)。
///   太さ 2 以上の線は終点まで塗り、さらに線の太さの半分だけ両端からはみ出す。同じ座標のまま太くすると、
///   「1 つ先」のぶん (150% なら 2 画素) とはみ出しのぶんだけ終点側へ長くなる (矢印の軸が矢じりを突き抜け、
///   × は右下へ寄り、紙の罫線は枠からはみ出す)
/// - 矩形の幅も同じで、幅 w の枠は両端の画素の間が w − 1。w をそのまま拡大すると右と下の辺が外へずれる
///
/// ここでは、DIP の画素 v が実ピクセルの `px(v)` を中心にした太さ `pen()` の升目になると決めて、線が通る
/// 最初と最後の升目の間を塗る。太さ 2 以上の多角形の枠 (頂点を中心に太る) と同じ決まりなので、線と
/// 多角形を組み合わせた絵 (矢印の軸と矢じり) が拡大率を変えてもずれない。太さ 1 (100%・125% と、座標が
/// 論理ピクセルの macOS / GTK) では今までどおり `draw_line` / `draw_rectangle` を呼ぶ
pub struct Icon<'a> {
    dc: &'a dyn DeviceContext,
    cx: i32,
    cy: i32,
    dip: Dip,
}

impl<'a> Icon<'a> {
    pub fn new(dc: &'a dyn DeviceContext, cx: i32, cy: i32, dip: Dip) -> Icon<'a> {
        Icon { dc, cx, cy, dip }
    }

    /// DIP の画素 (x, y) の実ピクセルの位置
    pub fn at(&self, x: i32, y: i32) -> (i32, i32) {
        (self.cx + self.dip.px(x), self.cy + self.dip.px(y))
    }

    /// DIP の画素 (x, y) を中心にした筆。左右や上下が対称な部品 (矢じり、箇条書きの点) は、その対称の軸を
    /// 中心にして描く: 座標は 1 つずつ実ピクセルに丸めるので、絵の中心からの座標のままだと、半端な拡大率
    /// (125% など) では軸の両側で丸め方が食い違って 1px 非対称になる
    pub fn shifted(&self, x: i32, y: i32) -> Icon<'a> {
        let (cx, cy) = self.at(x, y);
        Icon { cx, cy, ..*self }
    }

    /// 細い線。`draw_line` と同じく `to` の画素は描かない (`from` から `to` の 1 つ手前まで)
    pub fn line(&self, colour: u32, from: (i32, i32), to: (i32, i32)) {
        let pen = self.dip.pen();
        let (x1, y1) = self.at(from.0, from.1);
        if pen <= 1 {
            let (x2, y2) = self.at(to.0, to.1);
            self.dc.set_pen(rgb(colour), 1, PenStyle::Solid);
            self.dc.draw_line(x1, y1, x2, y2);
            return;
        }
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs());
        if steps == 0 {
            return;
        }
        // 線が通る最後の画素 (終点の 1 つ手前)
        let back = (steps - 1) as f64 / steps as f64;
        let last = |from: i32, delta: i32, centre: i32| {
            centre + (self.dip.pxf(from as f64 + delta as f64 * back)).round() as i32
        };
        let (x2, y2) = (last(from.0, dx, self.cx), last(from.1, dy, self.cy));
        if x1 == x2 || y1 == y2 {
            // 縦横の線は矩形で塗る (太いペンの線は端が丸く、どこまで塗るかが太さで変わる)
            let half = pen / 2;
            self.dc.set_pen(rgb(colour), 1, PenStyle::Solid);
            self.dc.set_brush(rgb(colour), BrushStyle::Solid);
            self.dc.draw_rectangle(
                x1.min(x2) - half,
                y1.min(y2) - half,
                (x1 - x2).abs() + pen,
                (y1 - y2).abs() + pen,
            );
        } else {
            self.dc.set_pen(rgb(colour), pen, PenStyle::Solid);
            self.dc.draw_line(x1, y1, x2, y2);
        }
    }

    /// 細い折れ線。`draw_lines` と同じく最後の点の画素は描かない。
    /// 角でつながる線は、[`Icon::line`] を並べずにこれで描く (太い線を 1 本ずつ描くと、角で段がつく)
    pub fn polyline(&self, colour: u32, points: &[(i32, i32)]) {
        let pen = self.dip.pen();
        let mut device: Vec<DcPoint> = points
            .iter()
            .map(|&(x, y)| {
                let (x, y) = self.at(x, y);
                DcPoint::new(x, y)
            })
            .collect();
        if let (true, [.., from, to]) = (pen > 1, points) {
            // 最後の点を、線が通る最後の画素 (終点の 1 つ手前) に替える
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let steps = dx.abs().max(dy.abs());
            if steps == 0 {
                device.pop();
            } else if let Some(last) = device.last_mut() {
                let back = (steps - 1) as f64 / steps as f64;
                let px = |from: i32, delta: i32| {
                    self.dip.pxf(from as f64 + delta as f64 * back).round() as i32
                };
                *last = DcPoint::new(self.cx + px(from.0, dx), self.cy + px(from.1, dy));
            }
        }
        if device.len() < 2 {
            return;
        }
        self.dc.set_pen(rgb(colour), pen, PenStyle::Solid);
        self.dc.draw_lines(&device, 0, 0);
    }

    /// 細い線で囲んで中を塗った多角形 (頂点の画素を通る)
    pub fn polygon(&self, edge: u32, fill: u32, points: &[(i32, i32)]) {
        let device: Vec<DcPoint> = points
            .iter()
            .map(|&(x, y)| {
                let (x, y) = self.at(x, y);
                DcPoint::new(x, y)
            })
            .collect();
        self.dc.set_pen(rgb(edge), self.dip.pen(), PenStyle::Solid);
        self.dc.set_brush(rgb(fill), BrushStyle::Solid);
        self.dc
            .draw_polygon(&device, 0, 0, PolygonFillMode::OddEven);
    }

    /// 細い線で囲んだ矩形 (左上の画素 (x, y)、幅 w・高さ h)。`fill` があれば中を塗る
    pub fn rect(&self, edge: u32, fill: Option<u32>, x: i32, y: i32, w: i32, h: i32) {
        let (x1, y1) = self.at(x, y);
        let (x2, y2) = self.at(x + w - 1, y + h - 1);
        self.dc.set_pen(rgb(edge), self.dip.pen(), PenStyle::Solid);
        match fill {
            Some(fill) => self.dc.set_brush(rgb(fill), BrushStyle::Solid),
            None => self.dc.set_brush(rgb(edge), BrushStyle::Transparent),
        }
        self.dc.draw_rectangle(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    }
}

/// × 印 (閉じるボタン)。中心 (cx, cy) から四隅へ `reach` DIP ずつ伸ばす (一辺は reach × 2 + 1)
pub fn draw_cross(dc: &dyn DeviceContext, cx: i32, cy: i32, reach: i32, dip: Dip, colour: u32) {
    let icon = Icon::new(dc, cx, cy, dip);
    let r = reach;
    icon.line(colour, (-r, -r), (r + 1, r + 1));
    icon.line(colour, (-r, r), (r + 1, -r - 1));
}

/// 矩形に点が入っているか
pub fn contains(rect: &Rect, p: Point) -> bool {
    p.x >= rect.x && p.y >= rect.y && p.x < rect.x + rect.width && p.y < rect.y + rect.height
}

/// 矩形を四方に `margin` だけ広げる
pub fn inflate(rect: &Rect, margin: i32) -> Rect {
    Rect::new(
        rect.x - margin,
        rect.y - margin,
        rect.width + margin * 2,
        rect.height + margin * 2,
    )
}

/// マウスイベントの位置 (ボタン・移動のどちらのイベントでも取れる)
pub fn mouse_pos(event: &WindowEventData) -> Option<Point> {
    match event {
        WindowEventData::MouseButton(e) => e.get_position(),
        WindowEventData::MouseMotion(e) => e.get_position(),
        _ => None,
    }
}

/// 文字列が `max_width` に収まるように末尾を "…" で省略する
pub fn ellipsize<W: WxWidget>(window: &W, text: &str, max_width: i32) -> String {
    if window.get_text_extent(text).width <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        n -= 1;
        let candidate: String = chars[..n].iter().collect::<String>() + "…";
        if window.get_text_extent(&candidate).width <= max_width {
            return candidate;
        }
    }
    "…".to_string()
}

// ---------------------------------------------------------------------------
// ドラッグ中のカーソル
// ---------------------------------------------------------------------------

/// ドラッグ先を表すバッジ (カーソルの右下に出す小さな丸)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Badge {
    /// バッジ無し (並べ替えなど、同じ場所の中での移動)
    None,
    /// 離すと新しいウィンドウができる (+)
    NewWindow,
    /// 離すとそこ (別のウィンドウのタブバーの、マーカーの位置) に入る (↓)
    Insert,
    /// ここでは離せない
    Forbidden,
}

/// カーソルの一辺 (DIP)
const CURSOR_SIZE: i32 = 36;
/// 透明にする色 (描画には使わない色)
const KEY: u32 = 0xff00ff;

/// 矢印の右下に `icon` とバッジを描いたカーソルを作る。ホットスポットは左上 (矢印の先)。
/// `icon(dc, x, y, size)` は左上 (x, y) に一辺 `size` px のアイコンを描く。
/// 大きさはドラッグしているウィンドウの拡大率 `dip` に合わせる (OS のカーソルも拡大率で大きくなる)。
/// マウスをつかんでいる間は [`show_drag_cursor`] で出すと、ウィンドウの外でもこのカーソルになる
pub fn drag_cursor(
    icon: &dyn Fn(&dyn DeviceContext, i32, i32, i32),
    badge: Badge,
    dip: Dip,
) -> Option<Cursor> {
    let d = |v: i32| dip.px(v);
    let size = d(CURSOR_SIZE);
    let pen = dip.pen();
    let mut bitmap = Bitmap::new(size, size)?;
    {
        let mut dc = MemoryDC::new();
        dc.select_object(&mut bitmap);
        dc.set_background(rgb(KEY));
        dc.clear();
        // 矢印
        dc.set_pen(rgb(0x000000), pen, PenStyle::Solid);
        dc.set_brush(rgb(0xffffff), BrushStyle::Solid);
        let o = pen / 2;
        let arrow = [
            (0, 0),
            (0, 15),
            (4, 11),
            (7, 17),
            (9, 16),
            (6, 10),
            (11, 10),
        ]
        .map(|(x, y)| DcPoint::new(o + d(x), o + d(y)));
        dc.draw_polygon(&arrow, 0, 0, PolygonFillMode::OddEven);
        // アイコン (白い角丸の台座に乗せる)
        fill_round_rect(&dc, d(12), d(12), d(22), d(22), dip.pxf(4.0), 0xffffff);
        dc.set_pen(rgb(LIGHT.border), 1, PenStyle::Solid);
        dc.set_brush(rgb(0xffffff), BrushStyle::Transparent);
        dc.draw_rounded_rectangle(d(12), d(12), d(22), d(22), dip.pxf(4.0));
        icon(&dc, d(15), d(15), d(16));
        // バッジ
        let (cx, cy, r) = (d(29), d(29), d(6));
        let stroke = d(2).max(2);
        match badge {
            Badge::None => {}
            Badge::NewWindow => {
                circle(&dc, cx, cy, r, 0x2e8b57);
                dc.set_pen(rgb(0xffffff), stroke, PenStyle::Solid);
                dc.draw_line(cx - d(3), cy, cx + d(4), cy);
                dc.draw_line(cx, cy - d(3), cx, cy + d(4));
            }
            Badge::Insert => {
                circle(&dc, cx, cy, r, LIGHT.drop_marker);
                dc.set_pen(rgb(0xffffff), stroke, PenStyle::Solid);
                dc.draw_line(cx, cy - d(3), cx, cy + d(4));
                dc.draw_line(cx - d(3), cy + d(1), cx, cy + d(4));
                dc.draw_line(cx + d(3), cy + d(1), cx, cy + d(4));
            }
            Badge::Forbidden => {
                circle(&dc, cx, cy, r, 0xc0392b);
                dc.set_pen(rgb(0xffffff), stroke, PenStyle::Solid);
                dc.draw_line(cx - d(3), cy - d(3), cx + d(4), cy + d(4));
            }
        }
    }
    // 下地の色を透明に、それ以外を不透明にする (アルファ無しのビットマップから取った
    // データはアルファが不定なので、ここで決め直す)
    let mut data = bitmap.get_rgba_data()?;
    for px in data.chunks_exact_mut(4) {
        let key = px[0] == 0xff && px[1] == 0x00 && px[2] == 0xff;
        px[3] = if key { 0 } else { 0xff };
    }
    let image = Bitmap::from_rgba(&data, size as u32, size as u32)?;
    Cursor::from_bitmap(&image)
}

fn circle(dc: &dyn DeviceContext, cx: i32, cy: i32, r: i32, colour: u32) {
    dc.set_pen(rgb(0xffffff), 1, PenStyle::Solid);
    dc.set_brush(rgb(colour), BrushStyle::Solid);
    dc.draw_circle(cx, cy, r);
}

/// ドラッグ中のカーソルを出す / 戻す (None)。ビジーカーソルの仕組みを借りるので、
/// マウスをつかんだままウィンドウの外へ出ても効く
pub fn show_drag_cursor(cursor: Option<&Cursor>) {
    if wxdragon::cursor::is_busy() {
        wxdragon::cursor::end_busy_cursor();
    }
    if let Some(c) = cursor {
        wxdragon::cursor::begin_busy_cursor(Some(c));
    }
}

/// 論理ピクセル 1 つが画面の実ピクセルいくつぶんか (macOS の Retina と GTK の HiDPI は 2、ほかは 1)。
///
/// Windows は DC の座標がそのまま実ピクセルで、拡大率 200% なら文字の幅も線の太さも 2 倍の数字に
/// なるので、エディタの記号やルーラーの印は実ピクセルの細かさで描かれる。macOS と GTK は DC の座標が
/// 論理ピクセル (ポイント) で、そのまま描くと Retina でも 2×2 画素の粗い升目になる: 半角の幅は 6 しか
/// なく、改行の矢じりは 2 段で、斜めの線が階段に見えて矢印の形が分からない。そこで画素を 1 つずつ
/// 打って描く絵は、DC の拡大率を 1/2 にして (`set_user_scale`) 実ピクセルの座標で描く
pub fn pixel_scale(dc: &impl DeviceContext) -> i32 {
    let scale = dc.get_content_scale_factor();
    let whole = scale.round();
    // 半端な倍率 (あるとすれば 1.5 など) は、座標が画素の境目に乗らないので使わない
    if whole >= 2.0 && (scale - whole).abs() < 0.01 {
        whole as i32
    } else {
        1
    }
}
