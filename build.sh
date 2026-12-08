#!/usr/bin/env bash
# ============================================================================
#  Typball - macOS (Intel / Apple Silicon) / Linux のワンコマンドビルド
#
#  `./build.sh` で release ビルドを作る。build.cmd (Windows) の macOS / Linux 版。
#    macOS : dist/Typball.app
#    Linux : dist/Typball
#  足りない開発ツールは自動で入れる:
#    Rust            : rustup (https://rustup.rs)。stable ツールチェーンを ~/.cargo に入れる
#    C/C++ (macOS)   : Xcode Command Line Tools (xcode-select --install。macOS のダイアログが出る)
#    CMake (macOS)   : Homebrew があれば brew install cmake。無ければ Kitware 公式の配布物を
#                      ~/Library/Caches/Typball に展開する (管理者権限は不要)
#    Linux           : apt-get / dnf / pacman で、コンパイラ・CMake・GTK3・WebKitGTK などの
#                      開発パッケージを入れる (sudo を使う)
#
#  選択中の Xcode が使えない場合 (ライセンスに未同意など) は、このビルドに限って
#  Command Line Tools (/Library/Developer/CommandLineTools) を使う。
#  前回と違う版の C++ コンパイラでビルドするときは、wxWidgets を組み直す (check_wx_compiler)。
#
#  環境変数:
#    TYPBALL_PROFILE=debug   debug ビルド (既定: release)
#    TYPBALL_DRY_RUN=1       インストールとビルドのコマンドを実行せず表示する
#
#  macOS 標準の bash 3.2 でも動くように書く (連想配列・mapfile・${var,,} などは使わない)。
#  メッセージは build.cmd と揃えて英語にしている。
# ============================================================================
set -u
cd "$(dirname "$0")" || exit 1

PROFILE="${TYPBALL_PROFILE:-release}"
DRY_RUN="${TYPBALL_DRY_RUN:-}"
CARGO_BIN="${CARGO_HOME:-$HOME/.cargo}/bin"
PATH="$CARGO_BIN:$PATH"
export PATH

# macOS: Xcode の代わりに使う Command Line Tools の場所
CLT_DIR="/Library/Developer/CommandLineTools"
# macOS: Homebrew が無いときに使う CMake (Kitware 公式の配布物。SHA-256 は同じリリースの cmake-<ver>-SHA-256.txt)
CMAKE_VERSION="3.31.10"
CMAKE_SHA256="be9f3faeeaf7921cc2d77cea711dd5e6f72c63af2810cacd9205b3ce8d1593c9"
CMAKE_URL="https://github.com/Kitware/CMake/releases/download/v${CMAKE_VERSION}/cmake-${CMAKE_VERSION}-macos-universal.tar.gz"
TOOLS_DIR="$HOME/Library/Caches/Typball"
CMAKE_PORTABLE_BIN="$TOOLS_DIR/cmake-${CMAKE_VERSION}-macos-universal/CMake.app/Contents/bin"

# -------------------------------------------------------------- helpers ----
say()  { printf '[Typball] %s\n' "$*"; }
note() { printf '          %s\n' "$*"; }
die()  {
    [ $# -gt 0 ] && printf '[Typball] %s\n' "$@" >&2
    printf '\n[Typball] Build failed.\n' >&2
    exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }
# コマンドを実行する。TYPBALL_DRY_RUN のときは表示するだけ
run() {
    if [ -n "$DRY_RUN" ]; then
        printf '[dry-run]'
        printf ' %s' "$@"
        printf '\n'
        return 0
    fi
    "$@"
}

# ----------------------------------------------------------------- Rust ----
install_rust() {
    say "Rust not found. Installing rustup (https://rustup.rs) into ${CARGO_BIN%/bin}..."
    have curl || die "curl not found. Install curl and run build.sh again."
    if [ -n "$DRY_RUN" ]; then
        echo "[dry-run] curl --proto =https --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable --component rustfmt"
        return 0
    fi
    # パイプで sh に流さず、全部取得できてから実行する
    local init rc
    init="$(mktemp "${TMPDIR:-/tmp}/typball_rustup_init.XXXXXX")" || die "mktemp failed."
    if ! curl --proto '=https' --tlsv1.2 -sSf -o "$init" https://sh.rustup.rs; then
        rm -f "$init"
        die "Failed to download rustup-init from https://sh.rustup.rs."
    fi
    sh "$init" -y --profile minimal --default-toolchain stable --component rustfmt
    rc=$?
    rm -f "$init"
    [ $rc -eq 0 ] || die "rustup-init failed (exit code $rc)."
    have rustup || die "rustup still not found in $CARGO_BIN. Open a new terminal and run build.sh again."
}

ensure_rust() {
    if have rustup; then say "Rust: found"; else install_rust; fi
    say "Checking the Rust toolchain stable..."
    # rustfmt: bindgen が生成したバインディングの整形に使う (無いと警告が出るだけ)
    run rustup toolchain install stable --profile minimal --component rustfmt --no-self-update \
        || die "Could not install the Rust toolchain."
    export RUSTUP_TOOLCHAIN=stable
}

# ---------------------------------------------------------------- macOS ----
# 今の開発ツール (xcode-select / DEVELOPER_DIR) で、macOS SDK を使う C++ がコンパイルできるか
cxx_works() {
    printf '#include <cstdio>\nint main() { return 0; }\n' \
        | /usr/bin/xcrun clang++ -x c++ -fsyntax-only - >/dev/null 2>&1
}

# Command Line Tools で C++ がコンパイルできるようにする (できれば 0)。
# CLT を上書きで更新してきた Mac には、古い版の空の usr/include/c++/v1 が残っていることがある。
# clang はそこを SDK の libc++ ヘッダーより先に探すので、<cstdio> などが見つからなくなる。
# 直すには管理者権限が要る (CLT の入れ直し) ため、このビルドに限って SDK の libc++ を先に探させる
use_clt() {
    [ -x "$CLT_DIR/usr/bin/clang" ] || return 1
    DEVELOPER_DIR="$CLT_DIR" cxx_works && return 0
    local stale="$CLT_DIR/usr/include/c++/v1" sdk old="${CPLUS_INCLUDE_PATH:-}"
    [ -d "$stale" ] && [ ! -f "$stale/cstdio" ] || return 1
    sdk="$(DEVELOPER_DIR="$CLT_DIR" /usr/bin/xcrun --show-sdk-path 2>/dev/null)"
    [ -f "$sdk/usr/include/c++/v1/cstdio" ] || return 1
    export CPLUS_INCLUDE_PATH="$sdk/usr/include/c++/v1${old:+:$old}"
    if DEVELOPER_DIR="$CLT_DIR" cxx_works; then
        CLT_STALE_LIBCXX="$stale"
        return 0
    fi
    if [ -n "$old" ]; then CPLUS_INCLUDE_PATH="$old"; else unset CPLUS_INCLUDE_PATH; fi
    return 1
}

install_clt() {
    say "No usable C/C++ toolchain found. Installing the Xcode Command Line Tools."
    note "A macOS dialog opens: choose \"Install\" there."
    run xcode-select --install
    [ -n "$DRY_RUN" ] && return 0
    say "Waiting for the installation to finish (Ctrl+C to stop; run build.sh again afterwards)..."
    local waited=0
    until use_clt; do
        sleep 5
        waited=$((waited + 5))
        [ $waited -ge 3600 ] && die "The Command Line Tools are still not installed after 1 hour."
    done
}

setup_macos_toolchain() {
    # xcode-select -p は開発ツールが何も無いと失敗する (ダイアログは出ない)。
    # 先に確かめないと、/usr/bin/xcrun が「インストールしますか」のダイアログを出してしまう
    local selected
    selected="$(xcode-select -p 2>/dev/null)"
    if [ -n "$selected" ] && cxx_works; then
        say "C/C++ toolchain: $selected"
    else
        local why=""
        [ -n "$selected" ] && why="$(/usr/bin/xcrun clang --version 2>&1 | head -n 1)"
        CLT_STALE_LIBCXX=""
        if ! use_clt; then
            # 入っているのに使えない CLT は、xcode-select --install では直らない
            [ -x "$CLT_DIR/usr/bin/clang" ] && die \
                "The Command Line Tools in $CLT_DIR cannot compile C++. Reinstall them:" \
                "  sudo rm -rf $CLT_DIR && xcode-select --install" \
                "${why:+or fix the selected developer tools ($selected): $why}"
            install_clt
        fi
        # このスクリプトの中だけ切り替える (xcode-select の選択は変えない)
        export DEVELOPER_DIR="$CLT_DIR"
        if [ -n "$why" ] && [ "$selected" != "$CLT_DIR" ]; then
            say "The selected developer tools ($selected) cannot be used:"
            note "$why"
        fi
        say "C/C++ toolchain: $CLT_DIR (Command Line Tools, for this build only)"
        if [ -n "$CLT_STALE_LIBCXX" ]; then
            say "Leftover $CLT_STALE_LIBCXX hides the SDK's C++ headers:"
            note "using CPLUS_INCLUDE_PATH=$CPLUS_INCLUDE_PATH for this build."
            note "Permanent fix: sudo rm -rf $CLT_DIR && xcode-select --install"
        fi
    fi

    # bindgen が読み込む libclang を、使うコンパイラと同じ Apple のものに決める
    # (決めないと clang-sys が Homebrew の llvm など別の版を拾うことがある)
    if [ -z "${LIBCLANG_PATH:-}" ]; then
        local dev d
        dev="$(xcode-select -p 2>/dev/null)"
        for d in "$dev/usr/lib" "$dev/Toolchains/XcodeDefault.xctoolchain/usr/lib"; do
            if [ -f "$d/libclang.dylib" ]; then
                export LIBCLANG_PATH="$d"
                break
            fi
        done
    fi
    [ -n "${LIBCLANG_PATH:-}" ] && say "LIBCLANG_PATH: $LIBCLANG_PATH"

    # 最低対応バージョンを Info.plist の LSMinimumSystemVersion (11.0) と揃える (ci.yml と同じ)。
    # Rust と cc / cmake (wxWidgets) の両方がこの値で -mmacosx-version-min を決める
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
}

# Homebrew を探して PATH に通す (Apple Silicon は /opt/homebrew、Intel は /usr/local)
find_brew() {
    have brew && return 0
    local b
    for b in /opt/homebrew/bin/brew /usr/local/bin/brew; do
        if [ -x "$b" ]; then
            PATH="$(dirname "$b"):$PATH"
            return 0
        fi
    done
    return 1
}

check_sha256() {
    # $1 = ファイル、$2 = 期待する SHA-256 (16 進)
    local actual
    actual="$(shasum -a 256 "$1" | awk '{print $1}')"
    [ "$actual" = "$2" ]
}

install_portable_cmake() {
    say "Downloading CMake $CMAKE_VERSION (no administrator rights needed)."
    note "From: $CMAKE_URL"
    note "To  : $TOOLS_DIR"
    if [ -n "$DRY_RUN" ]; then
        echo "[dry-run] curl -L --fail -o <tmp> $CMAKE_URL"
        echo "[dry-run] tar -xzf <tmp> -C $TOOLS_DIR"
        return 0
    fi
    mkdir -p "$TOOLS_DIR" || die "Could not create $TOOLS_DIR."
    local tmp
    tmp="$(mktemp "$TOOLS_DIR/cmake_download.XXXXXX")" || die "mktemp failed."
    if ! curl -L --fail --progress-bar -o "$tmp" "$CMAKE_URL"; then
        rm -f "$tmp"
        die "Failed to download CMake."
    fi
    if ! check_sha256 "$tmp" "$CMAKE_SHA256"; then
        rm -f "$tmp"
        die "CMake SHA-256 mismatch."
    fi
    # 途中で止まった前回の展開が残っていたら消してからやり直す
    rm -rf "$TOOLS_DIR/cmake-${CMAKE_VERSION}-macos-universal"
    if ! tar -xzf "$tmp" -C "$TOOLS_DIR"; then
        rm -f "$tmp"
        die "Failed to extract CMake."
    fi
    rm -f "$tmp"
    [ -x "$CMAKE_PORTABLE_BIN/cmake" ] || die "cmake not found in $CMAKE_PORTABLE_BIN after extracting."
}

ensure_cmake_macos() {
    find_brew
    local d
    if ! have cmake; then
        # PATH に無いだけの CMake: 公式の dmg で入れた CMake.app、前回このスクリプトが取得したもの
        for d in /Applications/CMake.app/Contents/bin "$CMAKE_PORTABLE_BIN"; do
            if [ -x "$d/cmake" ]; then
                PATH="$d:$PATH"
                break
            fi
        done
    fi
    if ! have cmake; then
        if have brew; then
            say "cmake not found. Installing CMake with Homebrew..."
            run brew install cmake || die "brew install cmake failed."
        else
            say "cmake not found, and Homebrew is not installed."
            install_portable_cmake
            PATH="$CMAKE_PORTABLE_BIN:$PATH"
        fi
        have cmake || [ -n "$DRY_RUN" ] || die "cmake still not found."
    fi
    have cmake && say "CMake: $(command -v cmake)"
}

# ---------------------------------------------------------------- Linux ----
# wxWidgets (GTK3 / WebKitGTK) と、ビルドスクリプトが使う bindgen (libclang)・reqwest (OpenSSL) に
# 必要なパッケージ。Debian / Ubuntu の一覧は .github/workflows/ci.yml と同じ (+ curl と libssl-dev。
# GitHub のランナーには最初から入っている)。Fedora と Arch は CI では確かめていない
APT_PKGS="build-essential cmake pkg-config curl ca-certificates libclang-dev libssl-dev
    libgtk-3-dev libpng-dev libjpeg-dev libtiff-dev libexpat1-dev zlib1g-dev
    libgl1-mesa-dev libglu1-mesa-dev libxkbcommon-dev libwayland-dev
    libxtst-dev libsm-dev libice-dev libnotify-dev
    libwebkit2gtk-4.1-dev libsoup-3.0-dev"
DNF_PKGS="gcc gcc-c++ make cmake pkgconf-pkg-config curl clang-devel openssl-devel
    gtk3-devel libpng-devel libjpeg-turbo-devel libtiff-devel expat-devel zlib-devel
    mesa-libGL-devel mesa-libGLU-devel libxkbcommon-devel wayland-devel
    libXtst-devel libSM-devel libICE-devel libnotify-devel
    webkit2gtk4.1-devel libsoup3-devel"
PACMAN_PKGS="base-devel cmake pkgconf curl clang openssl
    gtk3 libpng libjpeg-turbo libtiff expat zlib
    mesa glu libxkbcommon wayland
    libxtst libsm libice libnotify
    webkit2gtk-4.1 libsoup3"

# 入っていないパッケージだけを MISSING に集める (全部入っていれば sudo を呼ばずに済む)
missing_apt() {
    local p
    MISSING=""
    for p in $APT_PKGS; do
        dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q "install ok installed" \
            || MISSING="$MISSING $p"
    done
}
missing_rpm() {
    local p
    MISSING=""
    for p in $DNF_PKGS; do
        # --whatprovides: 別名のパッケージが提供している場合も「入っている」と見る (zlib-devel など)
        rpm -q --whatprovides "$p" >/dev/null 2>&1 || MISSING="$MISSING $p"
    done
}
missing_pacman() {
    # pacman -T は満たされていない依存だけを出力する
    # shellcheck disable=SC2086
    MISSING="$(pacman -T $PACMAN_PKGS 2>/dev/null | tr '\n' ' ')"
}

setup_linux() {
    local pm="" install=""
    if have apt-get; then
        pm="apt-get"; missing_apt; install="apt-get install -y"
    elif have dnf; then
        pm="dnf"; missing_rpm; install="dnf install -y"
    elif have pacman; then
        pm="pacman"; missing_pacman; install="pacman -S --needed --noconfirm"
    fi

    if [ -z "$pm" ]; then
        say "Unknown package manager (not apt-get / dnf / pacman): the development packages are not checked."
        note "Needed (Debian names): $(echo $APT_PKGS)"
    elif [ -z "${MISSING// /}" ]; then
        say "Development packages: found ($pm)"
    else
        say "Installing the missing development packages with $pm:"
        note "$(echo $MISSING)"
        local sudo=""
        if [ "$(id -u)" -ne 0 ]; then
            have sudo || [ -n "$DRY_RUN" ] || die "sudo not found. Run as root: $install$(echo " $MISSING")"
            sudo="sudo"
        fi
        if [ "$pm" = "apt-get" ]; then
            run $sudo apt-get update || die "apt-get update failed."
        fi
        # shellcheck disable=SC2086
        run $sudo $install $MISSING || die "Could not install the development packages."
    fi

    [ -n "$DRY_RUN" ] && return 0
    local t
    for t in cc c++ cmake pkg-config; do
        have "$t" || die "$t not found. Install the packages listed in README.md (Build) and run build.sh again."
    done
}

# ------------------------------------------------------ wxWidgets cache ----
# wxWidgets を組んだ C++ コンパイラが今のものと違えば、wxWidgets を組み直させる (macOS)。
# target/ に残る wxWidgets のプリコンパイル済みヘッダー (PCH) は、作ったコンパイラでしか読めない。
# 違う版で続きをビルドすると "PCH file built from a different branch" で失敗し、dist/ は古いままになる。
# コンパイラは Xcode / Command Line Tools の更新のほか、このスクリプトの切り替えでも変わる
# (Xcode のライセンスに同意する前は Command Line Tools、同意した後は Xcode を使う、など)。
# 組んだときの版は CMake の記録 (CMakeCXXCompiler.cmake) から読む。cargo build を直接実行した
# ビルドも対象になる。ダウンロードした wxWidgets のソース (target/<profile>/wxWidgets) は残す
check_wx_compiler() {
    local dir="${CARGO_TARGET_DIR:-target}/$PROFILE"
    local sys_dir="${WXDRAGON_SYS_BUILD_DIR:-$dir/wxdragon_sys_cmake_build}"
    local wx_dir="${WXWIDGETS_BUILD_DIR:-$dir/wxwidgets_cmake_build}"
    local rec compiler built now
    # CMake の版ごとにフォルダができるので、いちばん新しい記録を見る
    rec="$(ls -t "$sys_dir"/build/CMakeFiles/*/CMakeCXXCompiler.cmake 2>/dev/null | head -n 1)"
    [ -n "$rec" ] || return 0
    # 版の書き方が分かっている Apple の clang だけを比べる (分からないものは組み直さない)
    grep -q '^set(CMAKE_CXX_COMPILER_ID "AppleClang")' "$rec" || return 0
    compiler="$(sed -n 's/^set(CMAKE_CXX_COMPILER "\(.*\)")$/\1/p' "$rec" | head -n 1)"
    built="$(sed -n 's/^set(CMAKE_CXX_COMPILER_VERSION "\(.*\)")$/\1/p' "$rec" | head -n 1)"
    [ -n "$built" ] && [ -x "$compiler" ] || return 0
    # CMake と同じ形 (major.minor.patch.build) の版を、同じコンパイラ (/usr/bin/c++ なら今の開発ツール) に聞く
    now="$(printf '__clang_major__ __clang_minor__ __clang_patchlevel__ __apple_build_version__\n' \
        | "$compiler" -E -P -x c++ - 2>/dev/null | tail -n 1 | tr ' ' '.')"
    case "$now" in
        ""|*[!0-9.]*) return 0 ;;
    esac
    [ "$now" = "$built" ] && return 0

    say "wxWidgets was built with another C++ compiler (clang $built; now clang $now)."
    note "Its precompiled headers only work with the compiler that made them:"
    note "rebuilding wxWidgets (10+ minutes)."
    run rm -rf "$sys_dir" "$wx_dir" || die "Could not remove the old wxWidgets build."
    # build.rs はコンパイラが変わっても再実行されないので、wxdragon-sys の成果物を消して再実行させる
    # shellcheck disable=SC2086
    run cargo clean $CARGO_FLAGS -p wxdragon-sys || die "cargo clean -p wxdragon-sys failed."
}

# -------------------------------------------------------------- package ----
package_macos() {
    # ci.yml の「Package (macOS .app)」と同じ形の .app を dist/ に作る。
    # Info.plist は installer/macos/Info.plist のひな形から (書類の種類の宣言とそのアイコンを含む)
    local app="dist/Typball.app" version
    version="$(grep -m1 -E '^version[[:space:]]*=' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')"
    [ -n "$version" ] || die "Could not read the version from Cargo.toml."
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" || die "Could not create $app."
    cp "$OUT" "$app/Contents/MacOS/Typball" || die "Could not copy $OUT."
    cp crates/typball/assets/icons/*.icns "$app/Contents/Resources/" || die "Could not copy the icons."
    sed "s/__VERSION__/$version/g" installer/macos/Info.plist > "$app/Contents/Info.plist" \
        || die "Could not write Info.plist."
    echo
    say "Done: $PWD/$app"
    note "Run : open $app"
}

package_linux() {
    mkdir -p dist || die "Could not create dist."
    cp "$OUT" dist/Typball || die "Could not copy $OUT."
    echo
    say "Done: $PWD/dist/Typball"
}

# ----------------------------------------------------------------- main ----
OS="$(uname -s)"
ARCH="$(uname -m)"
case "$PROFILE" in
    release) CARGO_FLAGS="--release --locked" ;;
    debug)   CARGO_FLAGS="--locked" ;;
    *)       die "TYPBALL_PROFILE must be release or debug." ;;
esac
OUT="${CARGO_TARGET_DIR:-target}/$PROFILE/Typball"

echo
say "Starting the $OS build (profile=$PROFILE, arch=$ARCH)"
[ -n "$DRY_RUN" ] && say "Dry run: install and build commands are printed, not executed"
echo

case "$OS" in
    Darwin)
        setup_macos_toolchain
        ensure_cmake_macos
        ;;
    Linux)
        setup_linux
        ;;
    *)
        die "Unsupported OS: $OS. build.sh is for macOS and Linux; on Windows use build.cmd."
        ;;
esac
ensure_rust
[ "$OS" = "Darwin" ] && check_wx_compiler

echo
say "Running cargo build (the first build compiles wxWidgets and takes 10+ minutes)"
echo
# shellcheck disable=SC2086
run cargo build $CARGO_FLAGS || die
if [ -n "$DRY_RUN" ]; then
    say "Dry run finished"
    exit 0
fi

case "$OS" in
    Darwin) package_macos ;;
    Linux)  package_linux ;;
esac
