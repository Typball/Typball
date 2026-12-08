# vendor/

## wxdragon-sys

crates.io の [wxdragon-sys](https://crates.io/crates/wxdragon-sys) 0.9.24 を丸ごとコピーし、12 ファイルだけ手を入れたものです。
ルートの `Cargo.toml` の `[patch.crates-io]` が crates.io 版の代わりにこれを使わせます。cargo はパス依存をこのフォルダから
そのままビルドする (C++ のラッパー `cpp/` も CMake でここから組む) ので、変更していないファイルも含めて全部が必要です。

wxWidgets 本体のソース (約 230 MB) と WebView2 SDK は、ビルド時に `build.rs` がダウンロードして `target/<profile>/wxWidgets`
に展開します。リポジトリには入りません (`.gitignore` の `/target/`)。

### Typball の変更 ("Typball patch" で検索)

| ファイル | 変更 |
|---|---|
| `build.rs` | 環境変数 `WXDRAGON_WEBVIEW_EDGE_STATIC` を CMake の `WXD_WEBVIEW_EDGE_STATIC` に渡す。WebView2 SDK を Rust 側の (TLS を検証する) ダウンローダーで先に取得する (`ensure_webview2_sdk`)。ダウンロードした wxWidgets の中の Scintilla (`src/stc/scintilla/src/Editor.cxx`) に手を入れる (`patch_scintilla_wrap`): 折り返しがまだ済んでいない行へキャレットが動いたとき、残り全部ではなくその周辺だけを折り返す (全部だと、折り返しありで開いた直後の大きな文書で、矢印キーや「指定行へ移動」のたびに数十秒固まる)。同じ仕組みで、1 行が何 MB もある文書のための変更も当てる: 長い行を描くたびに行の全体を走査しない (`patch_scintilla_long_lines`。`PositionCache.cxx`・`EditView.cxx`)、行の中身が変わっても変わった所の前後だけ文字幅を測り直す (`patch_scintilla_incremental_layout`。`EditView.cxx`・`PositionCache.cxx`。本体は `typball-patches/scintilla-incremental-layout.inc`)、折り返した行でキャレットが点滅するたびに行の全段を描き直さない (`patch_scintilla_caret_rows`。`Editor.cxx`)。どれも変更ごとの目印 (`Typball patch: ...`) があれば当て済みとして何もしない。Scintilla の版が変わって当てる場所が見つからないときは、その変更だけ警告を出して元のままビルドする。wxWidgets 本体にも 1 つ当てる (`patch_wx_lazy_drag_helper`。`src/msw/ole/droptgt.cpp`): ドロップ先を登録した時点でシェルのドラッグ画像の補助オブジェクト (`CLSID_DragDropHelper`) を作るのをやめ、最初のドラッグが入ってきたときに作る (最初の 1 個は WindowsCodecs.dll などを読み込んで 30〜50 ms かかり、wxStyledTextCtrl は作られるときにドロップ先を登録するので、起動のたびにウィンドウが出る前にこれを払っていた) |
| `typball-patches/` | 上の `build.rs` が Scintilla に差し込む C++ の断片 (長いもの) |
| `cpp/CMakeLists.txt` | `WXD_WEBVIEW_EDGE_STATIC` があれば MinGW でも `wxUSE_WEBVIEW_EDGE_STATIC` をその値にする |
| `cpp/include/dialogs/wxd_dialogs.h`、`cpp/src/file_dialog.cpp` | `wxd_FileDialog_ShowModalWithChoices` を追加: ファイルダイアログにラベル付きの選択リストを足して表示する (保存ダイアログの文字コードと改行コードの選択に使う)。Windows は IFileDialog を直接組み立て、リストを「保存」ボタンの左に並べる (Windows がそこに置けるのは 1 組だけなので、残りは同じ行に自前の Static + ComboBox を作る。幅が足りないときは Windows の正規の段に切り替える)。ほかは wxFileDialogCustomizeHook |
| `cpp/include/core/wxd_window_base.h`、`cpp/src/window.cpp` | `wxd_Window_FitInside` を追加: `wxWindow::FitInside()` をそのまま呼ぶ (スクロールする窓の範囲を、今の中身の大きさに合わせる。wx が自分でやるのは窓の大きさが変わったときだけなので、設定ダイアログのページの中身を後から作ったときに使う)。`wxd_Window_BindAfterPaint` を追加: ウィンドウが自分を描いた直後に、同じ描画の DC を渡してコールバックを呼ぶ (描画ハンドラが戻った後。ウィンドウは二重バッファにする)。エディタの上に不可視文字の記号を描き足すのに使う (wxStyledTextCtrl は描画ハンドラの終わりにバッファを写すので、その前に描いたものは消える) |
| `cpp/include/widgets/wxd_webview.h`、`cpp/src/webview.cpp` | 結果を待たずにスクリプトを実行する関数と、表示中のページを PDF に保存する関数 (WebView2 の PrintToPdf) を追加。macOS で独自スキームのハンドラが働くようにする関数 `wxd_WebView_ReserveScheme` を追加 (WKWebView は作成時にしかハンドラを受け取らないので、予約したスキームの仮のハンドラを挟んで 2 段階で作り、後からの `wxd_WebView_RegisterHandler` をそこへつなぐ。macOS 以外では何もしない)。結果を待たずに実行する関数は、macOS では wx を通さず WKWebView に直接渡す (wx はスクリプトを `eval()` で包むので、`unsafe-eval` を許していない CSP のページでは黙って実行されない)。同じ理由で、macOS の WebView は wx のクラスを継いだ `WxdMacWebView` として作り、WebView の中で押した ⌘C / ⌘X を WKWebView 本来のコピー / 切り取りにする (wx は `document.execCommand` を `eval()` 経由で実行するので、CSP に拒否されて「Error running JavaScript: EvalError」の警告が出る) |
| `cpp/src/dc.cpp` | `wxd_DC_DrawLine` / `wxd_DC_DrawLines` が、macOS と GTK3 でも、太さ 1 のペンでは終点の画素を描かないようにした (終点を 1 画素手前に戻して wx に渡す。太さ 2 以上のペンは Windows でも線の端まで塗るので、そのまま)。wx の文書では終点は描かない約束で、Windows (GDI) はそのとおりだが、macOS / GTK3 の DC は Core Graphics / Cairo で終点の画素まで塗る。Typball の絵 (タブの ×、+、矢印、ペインの見出しのボタン) は Windows の約束で座標を書いてあるので、そのままだと終点側だけ 1 画素長くなり、左右対称のはずの絵がずれて見える |
| `cpp/include/widgets/wxd_statusbar.h`、`cpp/src/statusbar.cpp` | `wxd_StatusBar_GetTextColour` を追加: ステータスバーが今、欄の文字を描いている色を返す。macOS のステータスバーは前景色 (`GetForegroundColour`) ではなく、ウィンドウが手前かどうかで変わる専用の灰色 (`wxStatusBarMac` の private メンバー) で文字を描くので、その色を `OnPaint` と同じ判定で選んで返す。ほかの環境では前景色をそのまま返す。改行コードの欄に重ねている文字を、ほかの欄と同じ色にするために使う |
| `cpp/src/droptarget.cpp` | ドロップ先 (`WxdFileDropTargetFull` / `WxdTextDropTargetFull`) が `wxd_DragResult` と wx の `wxDragResult` をキャストで行き来していたのを、名前で変換するようにした。2 つの列挙は番号がずれている (`WXD_DRAG_COPY` = 1 は wx では `wxDragNone`) ので、コールバックが「コピー」を返すと wx には「受け取らない」と伝わり、macOS と GTK でファイルをドロップできなかった (Windows は dnd_win.rs の自前のドロップ先を使うので影響なし) |

crates.io 版から外したのは、パッケージの管理用ファイル (`.cargo-ok`・`Cargo.lock`・`Cargo.toml.orig`) だけです。

### 版を上げるとき

1. 新しい版を crates.io から取得する (例: 一度 `[patch.crates-io]` を外してビルドし、`~/.cargo/registry/src/*/wxdragon-sys-<ver>/` を使う)
2. そのフォルダの中身でここを置き換え、上の表のファイルに "Typball patch" の変更を入れ直す
3. ルートの `Cargo.toml` の `wxdragon` の版と、`Cargo.lock` を合わせて更新する

変更前の版と見比べるには、crates.io 版との差分を取ります:

```bash
diff -r ~/.cargo/registry/src/index.crates.io-*/wxdragon-sys-0.9.24 vendor/wxdragon-sys
```
