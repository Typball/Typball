//! システムフォントの一覧の控え
//!
//! Typst にフォントを選ばせるには、システムのフォントファイルを全部開いて中身 (ファミリー名・太さ・
//! 収録文字) を調べておく必要がある。数百ファイルあると、ファイルが OS のキャッシュに載っていても
//! 0.5 秒ほど、載っていなければ数秒かかる。フォントはめったに変わらないので、調べた結果を
//! ファイルに控えておき、次の起動ではそれを読む。
//!
//! - **何を控えるか**: 走査の結果そのもの (フォントのパス・コレクションの中の番号・`FontInfo`)。
//!   走査は今までどおり typst-kit (fontdb) に任せる。控えを使っても使わなくても、Typst から見える
//!   フォントは同じ
//! - **いつ捨てるか**: フォントの置き場にあるファイルの一覧 (パス・大きさ・更新日時) が、控えたときと
//!   1 つでも違えば走査し直す。一覧を取るだけならファイルを開かないので速い (数 ms)。アプリの版が
//!   変わったときも走査し直す (Typst が変わると `FontInfo` の中身が変わりうる)
//! - **見張る場所**: fontdb と typst-kit が探す場所と同じ ([`system_roots`])。場所が決まっている
//!   Windows と macOS だけで控える。Linux は fontconfig の設定で場所が決まり、同じ場所を
//!   ここで言い当てられないので、毎回走査する
//! - **安全側に倒す**: 控えが読めない・壊れている・書けないときは、今までどおり走査するだけ。
//!   走査で見つかったフォントが見張っている場所の外にあったら (一覧では変化に気付けない) 控えない

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use typst::text::FontInfo;
use typst_kit::fonts::FontPath;

/// 控えの形式の番号 (形式を変えたら上げる。違う番号の控えは読まずに作り直す)
const FORMAT: u32 = 1;

/// フォルダをたどる深さの上限 (シンボリックリンクの輪で止まらなくならないように)
const MAX_DEPTH: usize = 12;

/// 控えの置き場と、アプリの版
#[derive(Clone, Debug)]
pub(crate) struct Config {
    /// 控えのファイル
    pub file: PathBuf,
    /// アプリの版 (違う版が書いた控えは使わない)
    pub app: String,
}

/// フォントを探す場所
#[derive(Clone, Debug, Default)]
pub(crate) struct Roots {
    /// 下の階層まで探すフォルダ (拡張子が ttf / ttc / otf / otc のファイル)
    pub recursive: Vec<PathBuf>,
    /// 直下のファイルをすべて見るフォルダ (Adobe Fonts のフォントには拡張子が無い)
    pub flat: Vec<PathBuf>,
}

/// フォントファイル 1 つの、開かずに分かること
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Stamp {
    path: PathBuf,
    len: u64,
    /// 更新日時 (UNIX 時刻、ナノ秒。取れなければ 0)
    mtime: u64,
}

/// 控えた書体 1 つ
#[derive(Serialize, Deserialize)]
struct Face {
    path: PathBuf,
    /// フォントコレクション (.ttc) の中の番号
    index: u32,
    info: FontInfo,
}

/// 控えのファイルの中身
#[derive(Serialize, Deserialize)]
struct CacheFile {
    format: u32,
    app: String,
    /// 走査したときの、フォントの置き場のファイルの一覧 (パス順)
    listing: Vec<Stamp>,
    /// 走査の結果 (走査が返した順)
    faces: Vec<Face>,
}

/// システムフォントの一覧。`config` があり、この OS で見張る場所が分かるなら、控えを使う
pub(crate) fn system_fonts(config: Option<&Config>) -> Vec<(FontPath, FontInfo)> {
    // 動作確認用: フォントファイルが OS のキャッシュに無いときの遅い走査の代わりに、一覧ができるのを遅らせる
    // (ウィンドウが先に出て、プレビューが後から出ることの確認)
    if let Some(ms) = std::env::var("TYPBALL_SLOW_FONTS_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let scan = || typst_kit::fonts::system().collect::<Vec<_>>();
    match (config, system_roots()) {
        (Some(config), Some(roots)) => cached(config, &roots, scan),
        _ => scan(),
    }
}

/// 控えが今のフォントの置き場と合っていればそれを返し、合わなければ `scan` で調べて控え直す
fn cached(
    config: &Config,
    roots: &Roots,
    scan: impl FnOnce() -> Vec<(FontPath, FontInfo)>,
) -> Vec<(FontPath, FontInfo)> {
    let before = listing(roots);
    if let Some(fonts) = load(config, &before) {
        return fonts;
    }
    let fonts = scan();
    // 走査している間にフォントが増減したかもしれない: 前後で一覧が同じときだけ控える
    if listing(roots) == before && covers(&before, &fonts) {
        // 書けなくても困らない (次も走査するだけ)
        let _ = store(config, before, &fonts);
    }
    fonts
}

/// 走査で見つかったフォントが、すべて一覧に載っているか。載っていないものがあると、そのファイルが
/// 変わっても一覧では気付けない
fn covers(listing: &[Stamp], fonts: &[(FontPath, FontInfo)]) -> bool {
    let known: HashSet<&Path> = listing.iter().map(|s| s.path.as_path()).collect();
    fonts
        .iter()
        .all(|(font, _)| known.contains(font.path.as_path()))
}

/// 控えを読む。形式・アプリの版・ファイルの一覧のどれかが違えば None
fn load(config: &Config, listing: &[Stamp]) -> Option<Vec<(FontPath, FontInfo)>> {
    let data = std::fs::read(&config.file).ok()?;
    let cache: CacheFile = serde_json::from_slice(&data).ok()?;
    if cache.format != FORMAT || cache.app != config.app || cache.listing != listing {
        return None;
    }
    Some(
        cache
            .faces
            .into_iter()
            .map(|face| {
                let path = FontPath {
                    path: face.path,
                    index: face.index,
                };
                (path, face.info)
            })
            .collect(),
    )
}

/// 控えを書く。別の Typball が同時に書いても壊れたファイルを読まないよう、別名で書いてから置き換える
fn store(
    config: &Config,
    listing: Vec<Stamp>,
    fonts: &[(FontPath, FontInfo)],
) -> std::io::Result<()> {
    let cache = CacheFile {
        format: FORMAT,
        app: config.app.clone(),
        listing,
        faces: fonts
            .iter()
            .map(|(font, info)| Face {
                path: font.path.clone(),
                index: font.index,
                info: info.clone(),
            })
            .collect(),
    };
    // パスが Unicode で表せないと失敗する (そのときは控えない)
    let data = serde_json::to_vec(&cache).map_err(std::io::Error::other)?;
    if let Some(dir) = config.file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = config
        .file
        .with_extension(format!("{}.tmp", std::process::id()));
    let written = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, &config.file));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// フォントの置き場にあるファイルの一覧 (パス順、重複なし)。ファイルは開かない
fn listing(roots: &Roots) -> Vec<Stamp> {
    let mut out = Vec::new();
    for dir in &roots.recursive {
        walk(dir, true, MAX_DEPTH, &mut out);
    }
    for dir in &roots.flat {
        walk(dir, false, 0, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

/// `dir` の中のフォントファイルを `out` に足す。`by_extension` ならフォントの拡張子のものだけ、
/// そうでなければ全部。`depth` が残っていれば下のフォルダもたどる
fn walk(dir: &Path, by_extension: bool, depth: usize, out: &mut Vec<Stamp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // シンボリックリンクは指している先を見る (それ以外は、フォルダの一覧に付いてきた情報で足りる)
        let meta = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => std::fs::metadata(&path),
            Ok(_) => entry.metadata(),
            Err(e) => Err(e),
        };
        let Ok(meta) = meta else {
            continue;
        };
        if meta.is_dir() {
            if depth > 0 {
                walk(&path, by_extension, depth - 1, out);
            }
        } else if meta.is_file() && (!by_extension || is_font_file(&path)) {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64);
            out.push(Stamp {
                path,
                len: meta.len(),
                mtime,
            });
        }
    }
}

/// fontdb が読む拡張子 (大文字だけ・小文字だけのもの)
fn is_font_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ttf" | "ttc" | "otf" | "otc" | "TTF" | "TTC" | "OTF" | "OTC")
    )
}

/// Adobe Fonts の置き場 (typst-kit の `load_adobe_fonts` と同じ)
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn adobe_roots() -> Vec<PathBuf> {
    let Some(data) = dirs::data_dir() else {
        return Vec::new();
    };
    let base = data.join("Adobe");
    let prefix = if cfg!(target_os = "macos") { "." } else { "" };
    vec![
        base.join(format!("CoreSync/plugins/livetype/{prefix}r")),
        base.join(format!("{prefix}User Owned Fonts")),
    ]
}

/// この OS でフォントを探す場所 (fontdb の `load_system_fonts` と同じ)。言い当てられない OS では None
#[cfg(target_os = "windows")]
fn system_roots() -> Option<Roots> {
    let mut recursive = Vec::new();
    match std::env::var_os("SYSTEMROOT") {
        Some(root) => recursive.push(Path::new(&root).join("Fonts")),
        None => recursive.push(PathBuf::from("C:\\Windows\\Fonts\\")),
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        let home = Path::new(&home);
        recursive.push(home.join("AppData\\Local\\Microsoft\\Windows\\Fonts"));
        recursive.push(home.join("AppData\\Roaming\\Microsoft\\Windows\\Fonts"));
    }
    Some(Roots {
        recursive,
        flat: adobe_roots(),
    })
}

#[cfg(target_os = "macos")]
fn system_roots() -> Option<Roots> {
    let mut recursive = vec![
        PathBuf::from("/Library/Fonts"),
        PathBuf::from("/System/Library/Fonts"),
    ];
    // ダウンロードして使うフォント (置き場の名前は macOS の版で違う)
    if let Ok(dir) = std::fs::read_dir("/System/Library/AssetsV2") {
        for entry in dir.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("com_apple_MobileAsset_Font")
            {
                recursive.push(entry.path());
            }
        }
    }
    recursive.push(PathBuf::from("/Network/Library/Fonts"));
    if let Ok(home) = std::env::var("HOME") {
        recursive.push(Path::new(&home).join("Library/Fonts"));
    }
    Some(Roots {
        recursive,
        flat: adobe_roots(),
    })
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn system_roots() -> Option<Roots> {
    None
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// 試験用のフォルダ (終わったら消す)
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "typball-fontcache-test-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 同梱フォントを置いたフォント置き場と、控えの設定
    fn setup(name: &str) -> (TempDir, Roots, Config) {
        let dir = TempDir::new(name);
        let fonts = dir.0.join("fonts");
        std::fs::create_dir_all(fonts.join("sub")).unwrap();
        let data = crate::embedded_font_data();
        std::fs::write(fonts.join("Regular.otf"), data[0]).unwrap();
        std::fs::write(fonts.join("sub").join("Bold.otf"), data[1]).unwrap();
        // フォントでないファイルは数えない
        std::fs::write(fonts.join("readme.txt"), b"not a font").unwrap();
        let roots = Roots {
            recursive: vec![fonts],
            flat: Vec::new(),
        };
        let config = Config {
            file: dir.0.join("cache").join("FontCache.json"),
            app: "1.0".to_string(),
        };
        (dir, roots, config)
    }

    /// `cached` を 1 回呼び、(見つかった書体の (パス, 番号, ファミリー名), 走査したか) を返す
    fn run(config: &Config, roots: &Roots) -> (Vec<(PathBuf, u32, String)>, bool) {
        let scanned = Cell::new(false);
        let fonts = cached(config, roots, || {
            scanned.set(true);
            roots
                .recursive
                .iter()
                .flat_map(|dir| typst_kit::fonts::scan(dir))
                .collect()
        });
        let summary = fonts
            .into_iter()
            .map(|(font, info)| (font.path, font.index, info.family))
            .collect();
        (summary, scanned.get())
    }

    #[test]
    fn second_run_reads_the_cache_and_gives_the_same_fonts() {
        let (_dir, roots, config) = setup("reuse");
        let (first, scanned) = run(&config, &roots);
        assert!(scanned);
        assert_eq!(first.len(), 2, "{first:?}");
        assert!(first.iter().all(|(_, _, family)| family == "Noto Sans JP"));
        assert!(config.file.is_file());

        let (second, scanned) = run(&config, &roots);
        assert!(!scanned, "the cache should have been used");
        assert_eq!(first, second);
    }

    /// 控えから読んだ `FontInfo` は、走査したものと全部の項目が同じ (収録文字なども)
    #[test]
    fn cached_info_is_identical() {
        let (_dir, roots, config) = setup("identical");
        let scan = || -> Vec<(FontPath, FontInfo)> {
            roots
                .recursive
                .iter()
                .flat_map(|dir| typst_kit::fonts::scan(dir))
                .collect()
        };
        let fresh = cached(&config, &roots, scan);
        let again = cached(&config, &roots, || panic!("must not scan"));
        assert_eq!(fresh.len(), again.len());
        for ((a_path, a_info), (b_path, b_info)) in fresh.iter().zip(&again) {
            assert_eq!(a_path.path, b_path.path);
            assert_eq!(a_path.index, b_path.index);
            assert_eq!(a_info, b_info);
        }
    }

    #[test]
    fn added_removed_or_changed_fonts_cause_a_rescan() {
        let (_dir, roots, config) = setup("changes");
        let fonts = roots.recursive[0].clone();
        assert!(run(&config, &roots).1);
        assert!(!run(&config, &roots).1);

        // 増えた
        let data = crate::embedded_font_data();
        std::fs::write(fonts.join("Extra.otf"), data[0]).unwrap();
        let (found, scanned) = run(&config, &roots);
        assert!(scanned);
        assert_eq!(found.len(), 3);
        assert!(!run(&config, &roots).1);

        // 減った
        std::fs::remove_file(fonts.join("Extra.otf")).unwrap();
        let (found, scanned) = run(&config, &roots);
        assert!(scanned);
        assert_eq!(found.len(), 2);
        assert!(!run(&config, &roots).1);

        // 中身が変わった (大きさが違う)
        std::fs::write(fonts.join("Regular.otf"), data[1]).unwrap();
        assert!(run(&config, &roots).1);
        assert!(!run(&config, &roots).1);

        // フォントでないファイルが変わっても走査しない
        std::fs::write(fonts.join("readme.txt"), b"changed").unwrap();
        assert!(!run(&config, &roots).1);
    }

    #[test]
    fn another_app_version_or_a_broken_file_causes_a_rescan() {
        let (_dir, roots, config) = setup("version");
        assert!(run(&config, &roots).1);
        let newer = Config {
            app: "2.0".to_string(),
            ..config.clone()
        };
        assert!(run(&newer, &roots).1);
        // 新しい版が書き直したので、古い版から見ると合わない
        assert!(run(&config, &roots).1);

        std::fs::write(&config.file, b"{ broken").unwrap();
        let (found, scanned) = run(&config, &roots);
        assert!(scanned);
        assert_eq!(found.len(), 2);
        assert!(!run(&config, &roots).1);
    }

    /// 見張っている場所の外でフォントが見つかったら控えない (そのファイルの変化に気付けないので)
    #[test]
    fn fonts_outside_the_watched_folders_are_not_cached() {
        let (dir, roots, config) = setup("outside");
        let elsewhere = dir.0.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("Other.otf"), crate::embedded_font_data()[0]).unwrap();
        for _ in 0..2 {
            let scanned = Cell::new(false);
            let fonts = cached(&config, &roots, || {
                scanned.set(true);
                typst_kit::fonts::scan(&dir.0).collect()
            });
            assert!(scanned.get());
            assert_eq!(fonts.len(), 3);
        }
        assert!(!config.file.exists());
    }

    /// 拡張子の無いファイルは、直下を全部見るフォルダでだけ数える
    #[test]
    fn flat_folders_list_every_file() {
        let dir = TempDir::new("flat");
        std::fs::write(dir.0.join("12345"), b"x").unwrap();
        std::fs::create_dir_all(dir.0.join("deeper")).unwrap();
        std::fs::write(dir.0.join("deeper").join("67890"), b"y").unwrap();
        let recursive = Roots {
            recursive: vec![dir.0.clone()],
            flat: Vec::new(),
        };
        assert!(listing(&recursive).is_empty());
        let flat = Roots {
            recursive: Vec::new(),
            flat: vec![dir.0.clone()],
        };
        let found = listing(&flat);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, dir.0.join("12345"));
        assert_eq!(found[0].len, 1);
    }

    /// 無いフォルダは空として扱う (後からできれば一覧が変わるので、走査し直しになる)
    #[test]
    fn missing_folders_are_empty() {
        let roots = Roots {
            recursive: vec![PathBuf::from("Z:\\no\\such\\typball\\folder")],
            flat: vec![PathBuf::from("Z:\\no\\such\\typball\\folder2")],
        };
        assert!(listing(&roots).is_empty());
    }
}
