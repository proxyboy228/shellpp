//! Text of the sync interface (UI 12.2, 13.2, 13.5-13.7, 14).

pub const CONNECT_TITLE: &str = "Connect a sync server";
pub const SERVER_ADDRESS: &str = "Server address";
pub const SERVER_HINT: &str = "Your own Shell++ server, for example sync.example.com. Plain http:// works only for localhost.";
pub const CHECK: &str = "Continue";
pub const CHECKING: &str = "Checking…";
pub const CANCEL: &str = "Cancel";
pub const BACK: &str = "Back";
pub const CLOSE: &str = "Close";

pub const TRUST_TITLE: &str = "Check the server's certificate";
pub const TRUST_UNKNOWN: &str = "This certificate is not issued by an authority your system trusts. Trust it only if the fingerprint matches your server's certificate (server/README.md shows how to read it).";
pub const TRUST_CHANGED: &str = "The server shows another certificate than the one you trusted. Sync is stopped until you confirm the new one; nothing on this device is changed. An unannounced change can mean an attack: if you did not renew the certificate, do not continue.";
pub const TRUST_CHANGED_TITLE: &str = "The server's certificate changed";
pub const TRUST_REFUSED_OTHER: &str =
    "The secure connection to the server failed. Shell++ does not connect to it.";
pub const TRUST_SERVER: &str = "Server";
pub const TRUST_PINNED: &str = "Trusted until now";
pub const TRUST_NEW: &str = "Shown now";
pub const TRUST_SYSTEM_TRUSTS: &str = "Your system trusts the new certificate.";
pub const TRUST_SYSTEM_DISTRUSTS: &str = "Your system does not trust the new certificate.";
pub const TRUST_OPENSSL: &str = "On the server, openssl x509 -noout -fingerprint -sha256 -in <certificate file> prints the fingerprint to compare.";
pub const TRUST_PIN_NEW: &str = "Trust the new certificate";
pub const TRUST_USE_SYSTEM: &str = "Use the system's trust";
pub const TRUST_CA_BROWSE: &str = "Add a CA certificate…";
pub const TRUST_CA_TITLE: &str = "Add this CA certificate?";
pub const TRUST_CA_TEXT: &str = "Shell++ trusts it for this server only, never for other servers, SSH or your system. The server's certificate must be issued by it.";
pub const TRUST_CA_ADD: &str = "Add this CA";
pub const TRUST_CA_INVALID: &str =
    "This file holds no certificate. Choose a CA certificate in PEM or DER form.";
pub const TRUST_CA_NOT_ISSUER: &str =
    "The server's certificate is not issued by this CA. Nothing was added.";
pub const TRUST_NOT_KEPT: &str =
    "The server shows another certificate now. Nothing was trusted: check it again.";
pub const TRUST_ROW_SYSTEM: &str = "Trusted by the system";
pub const TRUST_ROW_PINNED: &str = "Pinned certificate";
pub const TRUST_ROW_CA: &str = "Your CA";
pub const CERTIFICATE_CHANGED_ROW: &str =
    "The server's certificate changed. Sync is stopped until you review it.";
pub const CERTIFICATE_REVIEW: &str = "Review certificate…";
pub const TRUST_WAS_TRUSTED: &str = "Until now this server's certificate was trusted. An unannounced change can mean an attack: if you did not change the certificate, do not continue.";
pub const RECOVERY_CERTIFICATE: &str = "The server's certificate is not accepted. Check it and press Restore again, or recover only this device.";
pub const CERTIFICATE_REFUSED_ROW: &str =
    "The server's certificate is not trusted. Sync is stopped until you review it.";
pub const TRUST_REFUSED_EXPIRED: &str = "The certificate has expired or is not valid yet. Shell++ does not connect to it, even when trusted.";
pub const TRUST_REFUSED_NAME: &str = "The certificate is not issued for this address. Shell++ does not connect to it, even when trusted.";
pub const TRUST_SUBJECT: &str = "Issued to";
pub const TRUST_ISSUER: &str = "Issued by";
pub const TRUST_VALID: &str = "Valid";
pub const TRUST_FINGERPRINT: &str = "SHA-256 fingerprint";
pub const TRUST_PIN: &str = "Trust this certificate";

pub const MODE_SIGN_IN: &str = "Sign in";
pub const MODE_REGISTER: &str = "Create account";
pub const EMAIL: &str = "Email";
pub const PASSWORD: &str = "Master password";
pub const PASSWORD_HINT_REGISTER: &str = "The master password of this device. It stays the password of the account and of the local copy.";
pub const PASSWORD_HINT_SIGN_IN: &str = "The master password of the account.";
pub const INVITE_CODE: &str = "Invitation code";
pub const INVITE_HINT: &str = "This server registers by invitation: ask its owner for a code.";
pub const RUN_SIGN_IN: &str = "Sign in";
pub const RUN_REGISTER: &str = "Create account";
pub const RUNNING: &str = "Connecting…";
pub const MERGE_NOTE: &str = "Signing in on this device merges its local data into the account. A backup of the local data is written first.";

pub const TOTP_TITLE: &str = "Two-step sign-in";
pub const TOTP_CODE: &str = "6-digit code from your authenticator app";
pub const TOTP_RUN: &str = "Verify";

pub const DONE_TITLE: &str = "Connected";
pub const DONE_TEXT: &str = "This device now syncs with your server.";

pub const ACCOUNT: &str = "Account";
pub const STATUS_SIGNED_OUT: &str = "Signed out: sign in again to resume sync.";
pub const STATUS_SYNCED: &str = "Synced";
pub const STATUS_NEVER: &str = "Not synced yet";
pub const STATUS_PENDING: &str = "not synced yet";
pub const STATUS_ERROR: &str = "Last error";
pub const SYNC_NOW: &str = "Sync now";
pub const SIGN_IN_AGAIN: &str = "Sign in again…";
pub const DEVICES: &str = "Devices…";
pub const REVIEW: &str = "Review…";
pub const SIGN_OUT: &str = "Sign out…";
pub const DELETE_ACCOUNT: &str = "Delete account…";
pub const RECENTLY_DELETED: &str = "Recently deleted…";
pub const ROLLED_BACK: &str = "Server state rolled back: the server holds older keys than this device. Bring it up to date only if you restored it from a backup.";
pub const REPOST: &str = "Bring the server up to date…";
pub const NEWER_EPOCH: &str = "The account has newer keys: sign in again on this device.";
pub const RECOVERY_MISMATCH: &str = "The server's copy of the recovery wrap does not match this account's recovery key. Reissue the recovery key.";
pub const INTEGRITY: &str = "records from the server were refused as damaged or forged";

pub const TOGGLES: &str = "What syncs";
pub const TOGGLES_HINT: &str =
    "Per device. Turning a type off stops syncing it and deletes nothing.";

pub const REVIEW_TITLE: &str = "Review sync";
pub const CONFLICTS: &str = "Conflicts";
// Not "the newer change": a revoked known host key wins whatever its age
// (sync-protocol 6.7).
pub const CONFLICTS_HINT: &str =
    "Two devices changed the same item. One change is in place; the other one is kept here.";
// The comparison of a conflict (UI 13.6).
pub const CONFLICTS_TITLE: &str = "Sync conflicts";
pub const NO_CONFLICTS: &str = "No conflicts.";
pub const COMPARE_TITLE: &str = "Compare versions";
pub const COMPARE_HINT: &str =
    "Two devices changed this item at the same time. Keep one version; the other one is deleted.";
pub const CURRENT_VERSION: &str = "Current version";
pub const OTHER_VERSION: &str = "Other version";
pub const DELETED: &str = "Deleted";
pub const MISSING: &str = "Missing";
pub const KEEPS_REVOCATION: &str =
    "The revoked key stays revoked; the other fields come from the other version.";
pub const REVOKED_STAYS: &str =
    "A revoked key stays revoked: the other version's deletion is not applied.";
pub const TYPE_NOT_WRITTEN: &str = "This version of Shell++ cannot write this kind of item.";
pub const CURRENT_UNREADABLE: &str =
    "This device cannot read the current version, so the other one does not replace it.";
pub const ONLY_ORDER_DIFFERS: &str = "The versions differ only in their place in the list.";
pub const SAME_VALUES: &str = "The versions hold the same values.";
pub const VERSION_THIS_DEVICE: &str = "This device";
pub const DEVICE: &str = "Device";
pub const UNKNOWN_DEVICE: &str = "Unknown device";
pub const KEEP_THIS: &str = "Keep this";
pub const KEEP_OTHER: &str = "Keep other";
pub const CONFLICT_BADGE: &str = "Conflict";
pub const CONFLICT_TOOLTIP: &str = "Sync kept another version of this item. Click to compare.";
pub const DUPLICATES: &str = "Possible duplicates";
pub const DUPLICATES_HINT: &str = "Items created on two devices that look the same.";
pub const KEEP_BOTH: &str = "Keep both";
pub const COMPARE: &str = "Compare…";
pub const DUPLICATES_COMPARE_HINT: &str = "Keep the one on the left or on the right: its links move to it and the other goes to Recently deleted. Or keep both.";
pub const KEEP_LEFT: &str = "Keep left";
pub const KEEP_RIGHT: &str = "Keep right";
/// The one merge of two copies of a key (UI 13.7 and 7.2).
pub const MERGE_KEYS: &str = "Merge";
pub const KEYS_MERGE_NOTE: &str = "Merge keeps the older key, with the other's certificate and passphrase where it has none. Its links move to it.";
pub const CREATED: &str = "Created";
pub const CHANGED: &str = "Changed";
pub const HINT_REVIEW: &str = "Review";

/// A record type as a list names it: `known_host` is "Known host".
pub fn type_label(type_name: &str) -> String {
    if crate::language::russian_ui() {
        let label = super::compare::type_label(type_name);
        if label != type_name {
            return label.to_owned();
        }
    }
    let text = type_name.replace('_', " ");
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The hint of a screen (UI 13.7): "2 hosts may be duplicates", or
/// "2 hosts and 2 groups may be duplicates", from the records in pairs
/// per type.
pub fn may_be_duplicates(counts: &[(&str, usize)]) -> String {
    if crate::language::russian_ui() {
        let parts: Vec<String> = counts
            .iter()
            .map(|(name, n)| format!("{} — {n}", type_label(name)))
            .collect();
        return format!("Возможные дубликаты: {}", parts.join(", "));
    }
    let parts: Vec<String> = counts
        .iter()
        .map(|(type_name, count)| {
            let noun = type_name.replace('_', " ");
            if *count == 1 {
                format!("{count} {noun}")
            } else if let Some(stem) = noun
                .strip_suffix('y')
                .filter(|stem| !stem.ends_with(['a', 'e', 'i', 'o', 'u']))
            {
                // identity → identities; key → keys.
                format!("{count} {stem}ies")
            } else {
                format!("{count} {noun}s")
            }
        })
        .collect();
    format!("{} may be duplicates", parts.join(" and "))
}
pub const BROUGHT_BACK: &str = "Brought back";
pub const BROUGHT_BACK_HINT: &str =
    "Deleted elsewhere long ago, but still here: they were restored to the server.";
pub const KEEP: &str = "Keep";
pub const DELETE_AGAIN: &str = "Delete again";
pub const NOTHING_TO_REVIEW: &str = "Nothing to review.";

pub const DEVICES_TITLE: &str = "Devices";
pub const THIS_DEVICE: &str = "this device";
pub const REVOKED: &str = "signed out";
pub const REVOKE: &str = "Sign out";
pub const LAST_SEEN: &str = "last seen";

pub const SIGN_OUT_TITLE: &str = "Sign out of the account";
pub const SIGN_OUT_TEXT: &str =
    "Sync stops on this device. The local copy stays and opens with the same password.";
pub const DELETE_LOCAL: &str = "Also delete the local copy on this device";
pub const DELETE_LOCAL_HINT: &str = "Everything Shell++ keeps on this device is deleted: the vault, its backups and recordings, and the device key in the system keychain. Shell++ starts over with an empty vault; the data on the server stays.";
pub const DELETE_CONFIRM_TEXT: &str = "Delete the local copy? This cannot be undone. The data on the server stays, and signing in on this device brings it back.";
pub const DELETE_CONFIRM_FILES: &str =
    "These files are only on this device, not on the server, and are deleted too:";
pub const DELETE_CONFIRM_RUN: &str = "Delete and sign out";

/// What only this device holds and the deletion loses for good (D197;
/// cross review of run 10); `None` when there is nothing.
pub fn delete_local_only(records: usize, recordings: usize, size: &str) -> Option<String> {
    if crate::language::russian_ui() {
        let mut parts = Vec::new();
        if records > 0 {
            parts.push(format!("записи, которые не отправляются на сервер (история, журнал подключений и данные с отключённой синхронизацией) — {records}"));
        }
        if recordings > 0 {
            parts.push(format!("записи сеансов — {recordings} ({size})"));
        }
        return (!parts.is_empty()).then(||format!("Только на этом устройстве хранятся {}. Они будут безвозвратно удалены. Чтобы сохранить их, сначала экспортируйте данные.",parts.join(", ")));
    }
    let records = match records {
        0 => None,
        1 => Some("1 item that never goes to the server (history, the connection log, or what sync is turned off for)".to_owned()),
        n => Some(format!("{n} items that never go to the server (history, the connection log, or what sync is turned off for)")),
    };
    let recordings = match recordings {
        0 => None,
        1 => Some(format!("1 session recording ({size})")),
        n => Some(format!("{n} session recordings ({size})")),
    };
    let parts: Vec<String> = records.into_iter().chain(recordings).collect();
    (!parts.is_empty()).then(|| {
        format!(
            "Only on this device, and lost for good: {}. Export Data first to keep them.",
            parts.join(" and ")
        )
    })
}

/// A line of the confirmation's list (D197): a set-aside copy or a backup.
pub fn local_file_line(name: &str, set_aside: bool, when: Option<&str>, size: &str) -> String {
    if crate::language::russian_ui() {
        let what = if set_aside {
            "отложенная копия"
        } else {
            "резервная копия"
        };
        return match when {
            Some(when) => format!("{name}: {what}, {when}, {size}"),
            None => format!("{name}: {what}, {size}"),
        };
    }
    let what = if set_aside {
        "a copy set aside"
    } else {
        "a backup"
    };
    match when {
        Some(when) => format!("{name}: {what}, {when}, {size}"),
        None => format!("{name}: {what}, {size}"),
    }
}

/// The warning of the sign-out dialog when not everything is on the server
/// (D190, D197); `None` when everything is.
pub fn delete_local_unsynced(changes: usize, conflicts: usize) -> Option<String> {
    if crate::language::russian_ui() {
        let mut parts = Vec::new();
        if changes > 0 {
            parts.push(format!(
                "изменения, ещё не отправленные на сервер ({changes})"
            ));
        }
        if conflicts > 0 {
            parts.push(format!("локальные конфликты ({conflicts})"));
        }
        return (!parts.is_empty()).then(||format!("Вместе с локальной копией будут удалены {}. Чтобы сохранить их в аккаунте, сначала выполните синхронизацию.",parts.join(" и ")));
    }
    let changes = match changes {
        0 => None,
        1 => Some("1 change is not on the server yet".to_owned()),
        n => Some(format!("{n} changes are not on the server yet")),
    };
    let conflicts = match conflicts {
        0 => None,
        1 => Some("1 conflict is kept only here".to_owned()),
        n => Some(format!("{n} conflicts are kept only here")),
    };
    let parts: Vec<String> = changes.into_iter().chain(conflicts).collect();
    (!parts.is_empty()).then(|| {
        format!(
            "{}: they are deleted with the local copy. Sync first to keep them in the account.",
            parts.join(" and ")
        )
    })
}
pub const SIGN_OUT_RUN: &str = "Sign out";

pub const DELETE_TITLE: &str = "Delete the account";
pub const DELETE_TEXT: &str = "The account and its data on the server are deleted. Every device keeps its local copy. Export your data first if you want a file of it.";
pub const EXPORT_FIRST: &str = "Export data…";
pub const DELETE_RUN: &str = "Delete account";

pub const REPOST_TITLE: &str = "Bring the server up to date";
pub const REPOST_TEXT: &str = "Sends the newer keys this device holds to the server, then the records the server lost. Do this only after restoring the server from a backup.";
pub const REPOST_RUN: &str = "Bring up to date";

// "Reset sync state of this vault" (UI 12.2; sync-protocol 6.9; D173 1.7).
pub const FORGED_EPOCH: &str = "Sync stopped: the server sent a record sealed with a key this vault does not have. Shell++ does not accept such a key.";
pub const RESET_SYNC: &str = "Reset sync state of this vault…";
pub const RESET_TITLE: &str = "Reset sync state of this vault";
pub const RESET_TEXT: &str = "Shell++ downloads the whole vault from the server again and compares it with this device. Nothing on this device is changed or deleted, and what the server lacks is sent back to it. Records sealed with a key the server does not hold are refused and counted as damaged.";
pub const RESET_HINT: &str =
    "If this happens again, the server may be faulty or in someone else's hands.";
pub const RESET_RUN: &str = "Reset sync state";

pub const RESTORE_FROM_SYNC: &str = "Restore from sync…";

pub const ERROR_ADDRESS: &str = "Not a valid server address.";
pub const ERROR_HTTP: &str = "Plain http:// is allowed only for localhost.";
pub const ERROR_NETWORK: &str = "The server did not answer.";
pub const ERROR_CREDENTIALS: &str = "Wrong email or password.";
pub const ERROR_TOTP: &str = "Wrong code.";
pub const ERROR_TICKET: &str = "The sign-in expired. Start again.";
pub const ERROR_RATE_LIMITED: &str = "Too many attempts. Wait a little, then try again.";
pub const ERROR_CLOSED: &str = "This server needs a valid invitation code.";
pub const ERROR_TAKEN: &str = "An account with this email exists: sign in instead.";
pub const ERROR_PASSWORD: &str = "This is not the master password of this device.";
pub const ERROR_KDF: &str = "The server sent unsafe key derivation parameters.";
pub const ERROR_WEAKER_KDF: &str =
    "The server asked for weaker key derivation than this device uses. Nothing was sent.";
pub const KDF_WEAKER_TITLE: &str = "Weaker key derivation";
pub const KDF_WEAKER_HEADING: &str = "The server asks for weaker settings";
pub const KDF_WEAKER_TEXT: &str = "To sign in, this device derives a key from your master password. The server asks it to use weaker settings than the ones it uses for this account now. Nothing was derived or sent yet.";
pub const KDF_THIS_DEVICE: &str = "This device";
pub const KDF_FROM_SERVER: &str = "The server asks for";
pub const KDF_WEAKER_WARNING: &str = "This is expected after the password was changed on a device with weaker settings, such as a phone. Otherwise it can mean that someone poses as your server to make your password easier to guess: then cancel. If you go on, this device uses these settings for its local copy too.";
pub const KDF_CONTINUE: &str = "Sign in with weaker settings";
pub const ERROR_PREVIOUS: &str = "This vault belongs to another sync account, so it cannot join this one. To use another account without losing anything: export your data if you want to take it along (File > Export Data…), lock Shell++ and choose Forgot password? > Start with a new vault. The current vault is set aside, not deleted, and still opens with its master password; Shell++ starts empty, and you can connect it to the other account.";
pub const ERROR_KDF_CHANGED: &str = "The account's password settings differ from this device's: the password or email was changed on another device, or this device's password was changed or recovered without the account. Enter the account's current password and sign in again.";
pub const ERROR_ROLLED_BACK: &str =
    "Server state rolled back: the server holds older keys than this device.";
pub const ERROR_INTEGRITY: &str =
    "The server sent data that does not open with this account's keys.";
pub const ERROR_OTHER: &str = "Something went wrong. Try again.";
/// The texts of the server's error codes (SP 8: the client shows its own
/// text by code, never the code itself; run 10).
pub const ERROR_REQUEST: &str =
    "The server did not accept the request. Updating Shell++ or the server may help.";
pub const ERROR_ACCOUNT_DELETED: &str = "The account was deleted on the server.";
pub const ERROR_ACCOUNT_DISABLED: &str =
    "The account is disabled on the server. Ask the server's administrator.";
pub const ERROR_FORBIDDEN: &str = "The server does not allow this for this account.";
pub const ERROR_NOT_FOUND: &str = "The server does not know this account or item any more.";
pub const ERROR_SAME_TIME: &str =
    "Another device changed the same thing at the same time. It is tried again.";
pub const ERROR_RESYNC: &str = "Sync had to start over; it goes on by itself.";
pub const ERROR_TOO_LARGE: &str = "An item is too large for the server.";
pub const ERROR_ANSWER_TOO_LARGE: &str = "The server's answer was too large.";
pub const ERROR_SERVER_DOWN: &str =
    "The server has a problem right now. Sync tries again by itself.";
pub const ERROR_QUOTA: &str = "The account's storage on the server is full.";
pub const ERROR_MALFORMED: &str =
    "The server's answer could not be read. Is the address that of a Shell++ server?";
pub const ERROR_CERTIFICATE: &str = "The server's certificate is not trusted.";
pub const ERROR_CERTIFICATE_CHANGED: &str = "The server's certificate changed.";
pub const ERROR_SNAPSHOT: &str =
    "The server's data could not be read completely. Sync tries again.";
pub const ERROR_NEWER_EPOCH: &str = "The account's keys changed on another device.";
pub const ERROR_UNSUPPORTED_SERVER: &str =
    "This server speaks another version of the sync protocol. Update Shell++ or the server.";
pub const ERROR_TOTP_SECRET: &str =
    "The server sent a two-factor secret Shell++ cannot use. Nothing was turned on.";
pub const ERROR_EMAIL_MISMATCH: &str =
    "The server answered for another email than this account's. Nothing changed.";
pub const ERROR_ALREADY_BOUND: &str = "This device is already signed in to an account.";
pub const ERROR_ACCOUNT_BINDING: &str = "This vault still belongs to your sync account. Sign in to the account in Account & Sync and change the password there, or untick “My old password may be compromised” to change it on this device only.";
pub const RECOVERY_REISSUE_NEEDED: &str = "The server's copy of your recovery key is older than this device's, so neither key can recover the account now. Reissue the recovery key.";
pub const ERROR_SIGNED_OUT: &str =
    "This device is signed out of the account. Sign in again in Account & Sync first.";

pub const TOTP_SETUP: &str = "Two-step sign-in…";
pub const TOTP_INTRO: &str =
    "Every new sign-in to the account will also ask for a code from an authenticator app.";
pub const TOTP_SECRET_HINT: &str = "Add this key to your authenticator app (or open the link below on your phone), then enter the code it shows.";
pub const TOTP_ON: &str = "Two-step sign-in is on.";

pub const CHANGE_PASSWORD: &str = "Change master password…";
pub const CHANGE_PASSWORD_TITLE: &str = "Change master password";
pub const CHANGE_PASSWORD_RUN: &str = "Change password";
pub const CURRENT_PASSWORD: &str = "Current master password";
pub const NEW_PASSWORD: &str = "New master password";
pub const REPEAT_PASSWORD: &str = "Repeat the new password";
pub const COMPROMISED: &str = "My old password may be compromised";
pub const COMPROMISED_HINT: &str = "Recommended. Also gives your personal vault a new key and replaces your recovery key, so the old password and the old recovery key stop working, on the server and in its backups.";
pub const COMPROMISED_HINT_LOCAL: &str = "Recommended. Also gives your vault a new key and a new recovery key (kept in the vault, not shown), so older copies of it no longer open new data with the old password.";
pub const COMPROMISED_OFF_HINT: &str =
    "Only the password changes: your vault key and your recovery key stay as they are.";
pub const SIGNED_OUT_WARNING: &str =
    "Your other devices will be signed out and will ask for the new password.";
pub const PASSWORDS_DIFFER: &str = "The new passwords do not match.";
pub const PASSWORD_SHORT: &str = "Use at least 8 characters.";
pub const PASSWORD_CHANGED: &str =
    "The master password is changed. Other devices sign in again with it.";
pub const PASSWORD_CHANGED_ROTATED: &str = "The master password is changed and your personal vault has a new key. Other devices sign in again with the new password.";
pub const PASSWORD_CHANGED_REISSUED: &str = "The master password is changed, your personal vault has a new key, and the recovery key you saved is now the only one that works. Your other devices sign in again with the new password.";
pub const LOST_QUESTION: &str = "Was this device lost or stolen?";
pub const REVOKE_ONLY: &str = "Revoke only";
pub const LOST_OR_STOLEN: &str = "Lost or stolen";
pub const LOST_TEXT: &str = "The device is signed out. Changing the password here gives you a new master password, a new vault key and a new recovery key, so the ones the device holds stop working. Nothing is wiped on it: if it was unlocked, change the passwords of your important hosts too.";
pub const LOST_NOT_CHANGED: &str = "The lost device stays signed out, but it still holds your old password and recovery key: change the password again as soon as you can.";

pub const RECOVERY_TEXT: &str = "Enter your account's recovery key and a new master password. The new password also becomes the account password; your other devices sign in again with it.";
pub const RECOVERY_KEY: &str = "Recovery key";
pub const RECOVERY_TOTP: &str = "Two-step sign-in code (only if it is on)";
pub const RECOVERY_RUN: &str = "Restore";
pub const RECOVERY_KEY_WRONG: &str = "This recovery key does not open this device's data.";
pub const RECOVERY_REFUSED: &str = "The server did not accept the recovery: the email may have changed on another device, or the key may be wrong.";
pub const RECOVER_LOCAL: &str = "Recover only this device";
pub const RECOVER_LOCAL_HINT: &str = "You can recover the data on this device only: the new password then opens the local copy, and this device is signed out of the account until you sign in with the account password or recover through the server.";
pub const RESTORE_FROM_SYNC_BOUND_HINT: &str = "With the recovery key of your account.";

pub const COPY: &str = "Copy";
pub const CONTINUE: &str = "Continue";
pub const FINISH: &str = "Finish";
pub const KEY_COPIED: &str = "Copied. The clipboard is cleared in 30 seconds.";
pub const KEY_NOT_COPIED: &str = "The key could not be copied. Write it down instead.";
pub const KEY_SAVED: &str = "I saved the recovery key";
pub const RECOVERY_KEY_SECTION: &str = "Recovery key";
pub const RECOVERY_KEY_HINT: &str = "With the recovery key you can set a new master password if you forget yours. Show it to make a copy; reissue it if someone else may know it. Both ask for the master password.";
pub const KEY_SHOW: &str = "Show…";
pub const KEY_REISSUE: &str = "Reissue…";
pub const KEY_SHOW_TITLE: &str = "Recovery key";
pub const KEY_REISSUE_TITLE: &str = "Reissue recovery key";
pub const KEY_SHOW_RUN: &str = "Show";
pub const KEY_REISSUE_RUN: &str = "Reissue";
pub const KEY_SHOW_TEXT: &str = "Enter your master password to see the recovery key.";
pub const KEY_REISSUE_TEXT: &str = "A new recovery key replaces the current one, and your personal vault gets a new key; your other devices sign in again. Enter your master password to continue.";
pub const KEY_SHOWN_TEXT: &str =
    "Keep a copy of this key outside this device, for example on paper.";
pub const KEY_NEW_TEXT: &str = "This is your new recovery key. Save it now: once you click Reissue, the old key stops working. Nothing changes before that.";
pub const KEY_NEW_WITH_PASSWORD_TEXT: &str = "The change also replaces your recovery key with this new one. Save it now: once you click Change password, the old key stops working. Nothing changes before that.";
pub const KEY_REISSUED: &str = "The new recovery key is in effect; the old one no longer works. Your other devices sign in again.";
pub const KEY_NOT_ACCEPTED: &str = "The server did not accept the change, so nothing changed: your password and recovery key are the ones from before. Discard the recovery key you were just shown: it is not valid. If another device changed the recovery key at the same time, sign in again on this device and use Show to see the valid one.";
pub const KEY_SIGNED_OUT: &str = "This device was signed out before the change was sent: the account was changed on another device, or by an earlier attempt from here. Keep the recovery key you were just shown for now and sign in again; then Show tells you which recovery key is valid.";
pub const KEY_UNKNOWN: &str = "The server did not answer, so it is not known whether the change was made. Keep the recovery key you were just shown, and remember both passwords, until this device signs in again; then Show tells you which recovery key is valid.";
pub const KEY_UNKNOWN_REISSUE: &str = "The server did not answer, so it is not known whether the new recovery key was taken. Keep both the old one and the one you were just shown until this device signs in again; then Show tells you which one is valid.";
pub const KEY_NOT_STORED: &str = "The server made the change, but this device could not store it. The recovery key you were just shown is now your account's: keep it, and sign in again with the new password.";
pub const KEY_NOT_STORED_REISSUE: &str = "The server took the new recovery key, but this device could not store it. The key you were just shown is now your account's: keep it, and sign in again.";
pub const KEY_REGISTERED_NOT_SHOWN: &str = "The recovery key could not be shown here. Open Settings ▸ Security ▸ Recovery key ▸ Show… now and save it.";
pub const KEY_REGISTERED_TITLE: &str = "Recovery key";
pub const KEY_REGISTERED_TEXT: &str = "This is the recovery key of your account. With it you can set a new master password if you forget yours. Save it now, outside this device; you can see it again in Settings ▸ Security.";
