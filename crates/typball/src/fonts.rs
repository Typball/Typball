//! 同梱フォントを wx の部品から名前で使えるよう、このプロセス専用のフォントとして OS に登録する
//!
//! - Noto Sans JP (typball-core が持つ): プレビューの既定。Typst 側は typball-core が埋め込みフォントを直接読み、
//!   Markdown のプレビューは `/assets/` から @font-face で読むので登録は要らないが、wx の部品 (プレビューウィンドウの
//!   テキスト表示や、設定でエディタのフォントに選んだとき) は OS のフォント一覧から名前で引く
//! - UDEV Gothic (JetBrains Mono + BIZ UDゴシック、SIL OFL 1.1): エディタの既定。半角と全角が 1:2 の等幅で、
//!   ルーラーの桁と文字がそろう。Regular と Bold を手を加えずに同梱する ("UDEV Gothic" は予約フォント名なので、
//!   サブセット化などで中身を変えるなら別の名前にしなければならない)。斜体は OS の合成に任せる
//!
//! インストールされていない機械でも使えるように登録し、プロセスが終われば消え、他のアプリには見えない。
//!
//! 登録には時間がかかる (Windows で 4 ファイル・約 40 ms) ので、Windows では起動してすぐ別スレッドで始め
//! ([`start_registering`])、フォントを名前で使う部品を作る直前に終わるのを待つ ([`ensure_registered`])。
//! その間に GUI スレッドは wx の初期化とウィンドウの枠作りを進める。他の OS は wx の初期化後
//! (GTK はフォントの設定を Pango に渡すので初期化前だと失敗する)、ウィンドウを作る前に GUI スレッドで登録する。

/// エディタの既定フォントのファミリー名 (同梱の UDEV Gothic)
pub const EDITOR_FONT_FAMILY: &str = "UDEV Gothic";

/// 同梱の UDEV Gothic。Linux では一度ファイルに書き出すので、その名前も持つ
const EDITOR_FONTS: &[(&str, &[u8])] = &[
    (
        "UDEVGothic-Regular.ttf",
        include_bytes!("../fonts/UDEVGothic-Regular.ttf"),
    ),
    (
        "UDEVGothic-Bold.ttf",
        include_bytes!("../fonts/UDEVGothic-Bold.ttf"),
    ),
];

/// 同梱の UDEV Gothic のデータ (Regular, Bold)。プレビューのフォントにも選べるように、Typst (typball-core) にも渡す
pub fn editor_font_data() -> Vec<&'static [u8]> {
    EDITOR_FONTS.iter().map(|(_, data)| *data).collect()
}

/// 同梱の UDEV Gothic を、ファイル名 (`UDEVGothic-Regular.ttf` など) で引く。Markdown のプレビューが `/assets/` から
/// @font-face で読むのに使う
pub fn editor_font_file(name: &str) -> Option<&'static [u8]> {
    EDITOR_FONTS
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, data)| *data)
}

/// システムフォントの一覧の控え (typball-core の fontcache)。設定フォルダに置く
const CACHE_FILE_NAME: &str = "FontCache.json";

/// システムフォントの一覧の控えの置き場 (設定ファイルと同じフォルダ。ポータブル構成なら実行ファイルの隣)
pub fn cache_path() -> std::path::PathBuf {
    crate::settings::dir().join(CACHE_FILE_NAME)
}

/// 控えを書いたアプリの版 (違う版の控えは使わず、調べ直す。Typst が変わるとフォントの情報の中身が変わりうる)
pub fn cache_stamp() -> String {
    format!(
        "{} {} {}",
        env!("CARGO_PKG_VERSION"),
        env!("TYPBALL_COMMIT"),
        env!("TYPBALL_COMMIT_TIME")
    )
}

/// 登録する全フォント (ファイル名, データ)。Noto Sans JP の並びは typball-core の embedded_font_data と同じ
fn all_fonts() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    const NOTO_NAMES: [&str; 2] = ["NotoSansJP-Regular.otf", "NotoSansJP-Bold.otf"];
    NOTO_NAMES
        .into_iter()
        .zip(typball_core::embedded_font_data().iter().copied())
        .chain(EDITOR_FONTS.iter().copied())
}

/// 同梱フォントを登録し、登録できたファイルの数を返す
fn register_embedded() -> usize {
    all_fonts()
        .filter(|(name, data)| imp::register(name, data))
        .count()
}

/// 別スレッドで進めている登録 (Windows)。待ち終えたら None
#[cfg(windows)]
static REGISTERING: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(None);

/// 同梱フォントの登録を別スレッドで始める (Windows だけ。GDI への登録はプロセス全体に効き、どのスレッドから
/// でも行える)。`main` の最初に 1 回呼ぶ。他の OS では何もしない ([`ensure_registered`] が登録する)
pub fn start_registering() {
    #[cfg(windows)]
    if let Ok(mut slot) = REGISTERING.lock() {
        if slot.is_none() {
            *slot = Some(std::thread::spawn(|| {
                register_embedded();
                crate::startlog::mark("[fonts registered]");
            }));
        }
    }
}

/// 同梱フォントが登録済みであるようにする。フォントを名前で使う部品 (エディタ・プレビューウィンドウ・
/// 設定のフォント一覧) を作る前に呼ぶ。何度呼んでもよい (2 回目からは何もしない)。
/// Windows では [`start_registering`] で始めた登録が終わるのを待つ (ふつうはもう終わっている)。
/// 他の OS ではここで登録するので、wx の初期化後に GUI スレッドから呼ぶ
pub fn ensure_registered() {
    #[cfg(windows)]
    {
        let handle = REGISTERING.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
    #[cfg(not(windows))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            register_embedded();
        });
    }
}

#[cfg(windows)]
mod imp {
    use std::ptr::{addr_of_mut, null};

    use windows_sys::Win32::Graphics::Gdi::AddFontMemResourceEx;

    /// GDI にメモリから登録する (Scintilla は GDI で描くのでこれで名前が引ける)
    pub fn register(_name: &str, data: &'static [u8]) -> bool {
        let mut installed = 0u32;
        // SAFETY: data は実行ファイルに埋め込まれた 'static なバイト列で、長さも正しい。
        // 戻り値のハンドルはプロセスの寿命いっぱい登録を保つために捨てる (RemoveFontMemResourceEx は呼ばない)
        let handle = unsafe {
            AddFontMemResourceEx(
                data.as_ptr().cast(),
                data.len() as u32,
                null(),
                addr_of_mut!(installed) as *const u32,
            )
        };
        !handle.is_null() && installed > 0
    }
}

#[cfg(target_os = "macos")]
mod imp {
    //! wxOSX の wxFont::AddPrivateFont はアプリのバンドルの Resources/Fonts にあるかを確かめるだけで登録しないので、
    //! Core Text にメモリから直接登録する (プロセスの範囲)
    use std::ffi::c_void;
    use std::ptr::null_mut;

    type CFTypeRef = *const c_void;
    type ReleaseCallback = unsafe extern "C" fn(*mut c_void, *const c_void, usize);

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const c_void,
            size: usize,
            release: Option<ReleaseCallback>,
        ) -> CFTypeRef;
        fn CGDataProviderRelease(provider: CFTypeRef);
        fn CGFontCreateWithDataProvider(provider: CFTypeRef) -> CFTypeRef;
        fn CGFontRelease(font: CFTypeRef);
    }

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        fn CTFontManagerRegisterGraphicsFont(font: CFTypeRef, error: *mut CFTypeRef) -> bool;
    }

    pub fn register(_name: &str, data: &'static [u8]) -> bool {
        // SAFETY: data は 'static なのでデータプロバイダーは解放のコールバック無しで直接参照してよい。
        // 作ったオブジェクトは Create の規則どおり自分で解放する (登録した側が CGFont を保持する)。
        // error は NULL を渡してよく、そうすれば CFError を解放する必要もない
        unsafe {
            let provider =
                CGDataProviderCreateWithData(null_mut(), data.as_ptr().cast(), data.len(), None);
            if provider.is_null() {
                return false;
            }
            let font = CGFontCreateWithDataProvider(provider);
            CGDataProviderRelease(provider);
            if font.is_null() {
                return false;
            }
            let ok = CTFontManagerRegisterGraphicsFont(font, null_mut());
            CGFontRelease(font);
            ok
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    //! fontconfig はファイルからしか読めないので、キャッシュディレクトリに書き出してから wxFont::AddPrivateFont
    //! (FcConfigAppFontAddFile) で登録する。中身が同じなら書き直さない
    use std::fs;
    use std::path::PathBuf;

    fn font_dir() -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Typball")
            .join("fonts")
    }

    pub fn register(name: &str, data: &'static [u8]) -> bool {
        let dir = font_dir();
        let path = dir.join(name);
        let fresh = fs::metadata(&path).is_ok_and(|m| m.len() == data.len() as u64)
            && fs::read(&path).is_ok_and(|old| old == data);
        if !fresh {
            // 別の Typball が同時に書いていても壊れたファイルを読まないよう、一時ファイルに書いてから置き換える
            let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
            let written = fs::create_dir_all(&dir)
                .and_then(|_| fs::write(&tmp, data))
                .and_then(|_| fs::rename(&tmp, &path));
            if written.is_err() {
                let _ = fs::remove_file(&tmp);
                return false;
            }
        }
        path.to_str()
            .is_some_and(wxdragon::font::Font::add_private_font)
    }
}
