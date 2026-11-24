//! Win32 API を直接呼ぶモジュール (`dnd_win.rs`・`ime_win.rs`・`window.rs`・`instance.rs` など) で共通の小物
//!
//! - [`wide`]: API に渡す NUL 終端の UTF-16 文字列
//! - ウィンドウのサブクラス化 (comctl32 の `SetWindowSubclass`): wx のウィンドウに来るメッセージを横から見る
//!
//! `assoc/windows.rs` はここを使わない (関連付けのモジュールは、他のモジュールに依存させない)

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;

/// ウィンドウハンドル (HWND)
pub type Hwnd = *mut c_void;

/// サブクラスの手続き (SUBCLASSPROC): (hwnd, メッセージ, wParam, lParam, サブクラスの ID, 登録時のデータ)
pub type SubclassProc = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

/// ウィンドウが壊される最後のメッセージ。サブクラスの手続きはここで自分を外す
pub const WM_NCDESTROY: u32 = 0x0082;

#[link(name = "comctl32")]
extern "system" {
    pub fn SetWindowSubclass(hwnd: Hwnd, pfn: SubclassProc, id: usize, ref_data: usize) -> i32;
    pub fn RemoveWindowSubclass(hwnd: Hwnd, pfn: SubclassProc, id: usize) -> i32;
    pub fn DefSubclassProc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
}

/// 文字列やパスを、Win32 API (`…W`) に渡す NUL 終端の UTF-16 にする
pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated_utf16() {
        assert_eq!(wide("aあ"), [0x61, 0x3042, 0]);
        // BMP の外はサロゲートペア
        assert_eq!(wide("🙂"), [0xD83D, 0xDE42, 0]);
        assert_eq!(wide(std::path::Path::new("C:\\x")), wide("C:\\x"));
        assert_eq!(wide(""), [0]);
    }
}
