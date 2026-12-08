//! よく使うメッセージダイアログ (エラー・お知らせ・はい / いいえ の確認)
//!
//! どれもモーダルで、閉じるまで戻らない。題名はふつうアプリ名で、別の題名にするときは `_titled` の方を使う

use wxdragon::id::ID_YES;
use wxdragon::prelude::*;

/// 題名の既定 (アプリ名)
const TITLE: &str = "Typball";

fn show(parent: &dyn WxWidget, message: &str, title: &str, style: MessageDialogStyle) -> i32 {
    // 作っている途中でまだ表示していないウィンドウ (起動時にファイルを開いている最中など) を先に出す
    crate::window::reveal_all();
    MessageDialog::builder(parent, message, title)
        .with_style(style)
        .build()
        .show_modal()
}

/// エラーを知らせる
pub fn error(parent: &dyn WxWidget, message: &str) {
    error_titled(parent, message, TITLE);
}

/// エラーを知らせる (題名を指定)
pub fn error_titled(parent: &dyn WxWidget, message: &str, title: &str) {
    show(
        parent,
        message,
        title,
        MessageDialogStyle::OK | MessageDialogStyle::IconError,
    );
}

/// お知らせを出す
pub fn info(parent: &dyn WxWidget, message: &str) {
    info_titled(parent, message, TITLE);
}

/// お知らせを出す (題名を指定)
pub fn info_titled(parent: &dyn WxWidget, message: &str, title: &str) {
    show(
        parent,
        message,
        title,
        MessageDialogStyle::OK | MessageDialogStyle::IconInformation,
    );
}

/// はい / いいえ で尋ねる。「はい」なら true (閉じただけなら false)
pub fn confirm(parent: &dyn WxWidget, message: &str) -> bool {
    show(
        parent,
        message,
        TITLE,
        MessageDialogStyle::YesNo | MessageDialogStyle::IconQuestion,
    ) == ID_YES
}
