//! 起動の内訳の記録 (調査用)
//!
//! 環境変数 `TYPBALL_START_LOG` にファイルのパスを入れて起動すると、起動の各段階で「プロセスの生成からの
//! 経過ミリ秒 + 段階の名前」を 1 行ずつ書き足す。`TYPBALL_START_LOG_MODULES` もあれば、その段階までに
//! 新しく読み込まれた DLL の名前も付ける (Windows だけ。初めて使う機能が DLL を読み込んで遅い、という
//! 段階を見つけるのに使う)。変数が無ければ何もしない (最初の 1 回、環境変数を読むだけ)。
//!
//! 使い方と読み方は docs/testing.md の「起動時間を測る」。段階を足すときは、その処理の直後に
//! [`mark`] を 1 行置く (別スレッドから呼んでもよい。行の順は書いた順)

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// 最初のアイドル (起動の処理と最初の描画が済んで、入力を待つ状態になった)
pub static FIRST_IDLE: AtomicBool = AtomicBool::new(false);
/// エディタの最初の描画 (ウィンドウの中身が画面に出た)
pub static FIRST_PAINT: AtomicBool = AtomicBool::new(false);

struct Log {
    path: PathBuf,
    start: Instant,
    /// プロセスの生成から `start` までのミリ秒 (分からなければ 0)
    offset_ms: f64,
    /// 読み込まれた DLL も書くか
    modules: bool,
}

static LOG: OnceLock<Option<Log>> = OnceLock::new();

fn log() -> Option<&'static Log> {
    LOG.get_or_init(|| {
        let path = PathBuf::from(std::env::var_os("TYPBALL_START_LOG")?);
        Some(Log {
            path,
            start: Instant::now(),
            offset_ms: imp::since_process_creation_ms().unwrap_or(0.0),
            modules: std::env::var_os("TYPBALL_START_LOG_MODULES").is_some(),
        })
    })
    .as_ref()
}

/// 段階を 1 行書く
pub fn mark(label: &str) {
    let Some(log) = log() else {
        return;
    };
    let ms = log.offset_ms + log.start.elapsed().as_secs_f64() * 1000.0;
    let mut line = format!("{ms:9.1} {label}");
    if log.modules {
        let loaded = imp::new_modules();
        if !loaded.is_empty() {
            line.push_str(&format!("   << {} >>", loaded.join(" ")));
        }
    }
    line.push('\n');
    // 複数のスレッドから書くので、1 行を 1 回の write で出す
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&log.path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 何度も来る段階 (描画やアイドル) を、最初の 1 回だけ書く。`flag` は段階ごとの印
pub fn mark_once(flag: &AtomicBool, label: &str) {
    if log().is_some() && !flag.swap(true, Ordering::Relaxed) {
        mark(label);
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    #[link(name = "kernel32")]
    extern "system" {
        fn K32EnumProcessModules(
            process: *mut c_void,
            modules: *mut *mut c_void,
            bytes: u32,
            needed: *mut u32,
        ) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    }

    /// プロセスが作られてから今までのミリ秒 (exe の読み込みや DLL の初期化など、`main` より前の時間も入る)
    pub fn since_process_creation_ms() -> Option<f64> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: 自プロセスの擬似ハンドルと、書き込み先の 4 つの FILETIME を渡している
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        };
        if ok == 0 {
            return None;
        }
        // FILETIME は 1601-01-01 からの 100 ns 単位。UNIX 紀元との差は 11644473600 秒
        let created = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
        let created_unix_ms = created as f64 / 10_000.0 - 11_644_473_600_000.0;
        let now_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs_f64()
            * 1000.0;
        Some(now_unix_ms - created_unix_ms)
    }

    /// 前に呼んだときから新しく読み込まれた DLL の名前 (最初の呼び出しでは、それまでの全部)
    pub fn new_modules() -> Vec<String> {
        /// もう書いたモジュール (ハンドルの値)
        static SEEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let mut handles = vec![std::ptr::null_mut::<c_void>(); 1024];
        let mut needed = 0u32;
        // SAFETY: handles は `bytes` バイトぶんの書き込み先で、needed も有効な書き込み先
        let ok = unsafe {
            K32EnumProcessModules(
                GetCurrentProcess(),
                handles.as_mut_ptr(),
                std::mem::size_of_val(handles.as_slice()) as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            return Vec::new();
        }
        let count = (needed as usize / std::mem::size_of::<*mut c_void>()).min(handles.len());
        let Ok(mut seen) = SEEN.lock() else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for handle in &handles[..count] {
            if seen.contains(&(*handle as usize)) {
                continue;
            }
            seen.push(*handle as usize);
            let mut buf = [0u16; 512];
            // SAFETY: buf は 512 文字ぶんの書き込み先。戻り値は書いた文字数 (512 以下)
            let len = unsafe { GetModuleFileNameW(*handle, buf.as_mut_ptr(), buf.len() as u32) };
            let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
            let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
            names.push(name.to_string());
        }
        names
    }
}

#[cfg(not(windows))]
mod imp {
    /// プロセスの生成時刻は調べない (経過は最初の `mark` からの時間になる)
    pub fn since_process_creation_ms() -> Option<f64> {
        None
    }

    pub fn new_modules() -> Vec<String> {
        Vec::new()
    }
}
