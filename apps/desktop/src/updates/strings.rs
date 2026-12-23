//! Texts of the update check (UI 1.4, 12.7; D97).

use super::CheckError;

pub const OPEN_PAGE: &str = "Open Release Page";
pub const CHECKING: &str = "Checking for updates\u{2026}";

/// The toast and the status of Settings when an update is found.
pub fn available(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Доступна версия Shell++ {version}");
    }
    format!("Shell++ {version} is available")
}

/// The Help menu's item while an update is known (it opens the release
/// page at once).
pub fn menu_available(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Открыть страницу выпуска Shell++ {version}");
    }
    format!("Open the Shell++ {version} Release Page")
}

/// The tooltip of the top bar's update button (UI 1.1, D100).
pub fn update_button(version: &str) -> String {
    if crate::language::russian_ui() {
        return format!("Доступна версия Shell++ {version}. Открыть страницу выпуска");
    }
    format!("Shell++ {version} is available: open the release page")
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
