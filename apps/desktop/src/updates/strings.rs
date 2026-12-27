//! Texts of the update check, download and restart (UI 1.4, 12.7).

use super::CheckError;
use super::flow::Failure;
use crate::language::tr;

pub(crate) fn update_failed(reason: Failure) -> &'static str {
    match reason {
        Failure::Network => tr(
            "Download failed. Check your connection and try again.",
            "Не удалось скачать обновление. Проверьте подключение и повторите попытку.",
        ),
        Failure::Invalid => tr(
            "The package could not be verified. Check for updates again.",
            "Пакет не прошёл проверку. Проверьте обновления заново.",
        ),
        Failure::Unsupported => tr(
            "No package is available for this platform.",
            "Для этой платформы нет пакета обновления.",
        ),
        Failure::Location => tr(
            "Run the installed app without elevated privileges from a writable local folder, or update it manually.",
            "Запустите приложение без прав администратора из локальной папки с доступом на запись или обновите его вручную.",
        ),
        Failure::Files => tr(
            "Could not update the app. Check free space and write access to its folder.",
            "Не удалось обновить приложение. Проверьте свободное место и права на запись в его папку.",
        ),
        Failure::Busy => tr(
            "Finish or cancel SFTP transfers in all windows first.",
            "Сначала завершите или отмените передачи SFTP во всех окнах.",
        ),
    }
}

pub const CHECKING: &str = "Checking for updates\u{2026}";

/// The toast and the status of Settings when an update is found.
pub fn available(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Доступна версия Shell++ {version}");
    }
    format!("Shell++ {version} is available")
}

/// The Help menu's item while an update is known (opens Settings).
pub fn menu_available(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Обновить Shell++ до {version}…");
    }
    format!("Update Shell++ to {version}…")
}

/// The tooltip of the top bar's update button (UI 1.1, D100).
pub fn update_button(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Доступна версия Shell++ {version}. Перейти к обновлению");
    }
    format!("Shell++ {version} is available. View update")
}

/// After a check that found nothing newer.
pub fn up_to_date(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Shell++ {version} — последняя версия");
    }
    format!("Shell++ {version} is the latest version")
}

/// After a check that failed.
pub fn failed(error: CheckError) -> String {
    if crate::language::russian_ui() {
        let reason = match error {
            CheckError::NotHttps => "адрес источника не начинается с https://",
            CheckError::Unreachable => "источник обновлений не ответил",
            CheckError::NoRelease => "в источнике нет опубликованных выпусков",
            CheckError::BadManifest => "источник не прислал манифест обновления",
            CheckError::NoKey => "в сборке нет ключа для проверки обновлений",
            CheckError::BadSignature => "обновление не подписано ключом выпуска Shell++",
        };
        return format!("Не удалось проверить обновления: {reason}");
    }
    let reason = match error {
        CheckError::NotHttps => "the update source is not an https:// address",
        CheckError::Unreachable => "the update source did not answer",
        CheckError::NoRelease => "the update source has no published release yet",
        CheckError::BadManifest => "the update source did not send an update manifest",
        CheckError::NoKey => "this build has no key to check updates with",
        CheckError::BadSignature => "the update is not signed with the Shell++ release key",
    };
    format!("The update check failed: {reason}")
}
