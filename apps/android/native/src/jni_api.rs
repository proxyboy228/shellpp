//! The JNI exports of `dev.shellpp.android.Native` (a Kotlin `object` with
//! `@JvmStatic external` functions). Each runs inside
//! `EnvUnowned::with_env`, which catches a panic, and turns an error into a
//! Java `RuntimeException` with the error's text (architecture 2). Sessions
//! are addressed by their handles, never by pointers.
//!
//! A platform module (CONTRIBUTING.md, "Unsafe code"): the exported symbols
//! (`no_mangle`) are its only unsafe code.
#![allow(unsafe_code)]

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use jni::EnvUnowned;
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::{jboolean, jint, jlong};
use secrecy::SecretString;
use shellpp_core::service::dto::SessionTarget;
use shellpp_terminal::keys::Mods;
use zeroize::Zeroizing;

use crate::android_platform::KotlinPlatform;
use crate::engine::{Engine, EngineError, Services};
use crate::input::{self, Cell, Key, KeyAction};
use crate::screen;

static ENGINE: OnceLock<Engine> = OnceLock::new();

/// An error of a native call: JNI's own, or the engine's.
#[derive(Debug)]
enum NativeError {
    Jni(jni::errors::Error),
    Engine(EngineError),
}

impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Jni(error) => write!(f, "jni: {error}"),
            Self::Engine(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for NativeError {}

impl From<jni::errors::Error> for NativeError {
    fn from(error: jni::errors::Error) -> Self {
        Self::Jni(error)
    }
}

impl From<EngineError> for NativeError {
    fn from(error: EngineError) -> Self {
        Self::Engine(error)
    }
}

fn engine() -> Result<&'static Engine, NativeError> {
    ENGINE
        .get()
        .ok_or_else(|| NativeError::Engine(EngineError("the engine is not started".to_owned())))
}

fn id(handle: jlong) -> u64 {
    u64::try_from(handle).unwrap_or(0)
}

fn cell(col: jint, row: jint) -> Cell {
    Cell {
        col: u16::try_from(col).unwrap_or(0),
        row: u16::try_from(row).unwrap_or(0),
    }
}

/// `start(filesDir, deviceName, platform)`: opens the core on the vault
/// and the session layer once per process, with the app's `Platform`
/// object behind the core's platform services (`android_platform`).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_start<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    files: JString<'caller>,
    device_name: JString<'caller>,
    platform: JObject<'caller>,
) -> jboolean {
    #[cfg(target_os = "android")]
    crate::logcat::init();
    unowned
        .with_env(|env| -> Result<jboolean, NativeError> {
            let files = files.try_to_string(env)?;
            let device_name = device_name.try_to_string(env)?;
            if ENGINE.get().is_none() {
                let kotlin = Arc::new(KotlinPlatform::new(
                    env.get_java_vm()?,
                    env.new_global_ref(&platform)?,
                ));
                let services = Services {
                    secret_store: kotlin.clone(),
                    clipboard: kotlin.clone(),
                    launcher: kotlin,
                    device_name,
                };
                let started = Engine::start(std::path::Path::new(&files), services)?;
                let _ = ENGINE.set(started);
            }
            Ok(true)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `initTls(context)`: the JNI setup of `rustls-platform-verifier` with the
/// application context, before the first TLS connection (architecture 5).
/// Until it ran, the sync commands answer `unavailable`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_initTls<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
) -> jboolean {
    unowned
        .with_env(|env| -> Result<jboolean, NativeError> {
            #[cfg(target_os = "android")]
            {
                rustls_platform_verifier::android::init_with_env(env, context)?;
                crate::dispatch::tls_initialized();
            }
            #[cfg(not(target_os = "android"))]
            let _ = (env, context);
            Ok(true)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `call(command, input)`: one command of the core's service API with a
/// JSON input (UTF-8, may be null), answered as JSON (`dispatch.rs`). The
/// input may hold secrets: it is copied into a buffer wiped after the call,
/// and the Java array is filled with zeros. Blocks; off the main thread.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_call<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    command: JString<'caller>,
    input: JByteArray<'caller>,
) -> JString<'caller> {
    unowned
        .with_env(|env| -> Result<JString<'caller>, NativeError> {
            let command = command.try_to_string(env)?;
            let bytes = if input.is_null() {
                Zeroizing::new(Vec::new())
            } else {
                let bytes = Zeroizing::new(env.convert_byte_array(&input)?);
                let zeros = vec![0i8; bytes.len()];
                input.set_region(env, 0, &zeros)?;
                bytes
            };
            let answer = engine()?.call(&command, &bytes);
            Ok(JString::from_str(env, answer)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `keyDir()`: where the app copies a picked key file.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_keyDir<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) -> JString<'caller> {
    unowned
        .with_env(|env| -> Result<JString<'caller>, NativeError> {
            let dir = engine()?.key_dir().to_string_lossy().into_owned();
            Ok(JString::from_str(env, dir)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `open(address, port, username, cols, rows, dark)`: a quick connect;
/// returns the session's handle.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_open<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    address: JString<'caller>,
    port: jint,
    username: JString<'caller>,
    cols: jint,
    rows: jint,
    dark: jboolean,
) -> jlong {
    unowned
        .with_env(|env| -> Result<jlong, NativeError> {
            let address = address.try_to_string(env)?;
            let username = username.try_to_string(env)?;
            let port = u16::try_from(port).ok().filter(|port| *port > 0);
            let cols = u16::try_from(cols).unwrap_or(80).max(1);
            let rows = u16::try_from(rows).unwrap_or(24).max(1);
            let opened = engine()?.open(&address, port, Some(&username), cols, rows, dark)?;
            Ok(jlong::try_from(opened).unwrap_or(0))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `openHost(vaultId, recordId, cols, rows, dark, reviewed)`: a session to a saved
/// host with its effective settings; returns the session's handle.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_openHost<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    vault_id: JString<'caller>,
    record_id: JString<'caller>,
    cols: jint,
    rows: jint,
    dark: jboolean,
    reviewed: JString<'caller>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<jlong, NativeError> {
            let parse = |text: String| {
                uuid::Uuid::parse_str(&text)
                    .map_err(|_| NativeError::Engine(EngineError("bad record id".to_owned())))
            };
            let target = SessionTarget::Host {
                vault_id: parse(vault_id.try_to_string(env)?)?,
                record_id: parse(record_id.try_to_string(env)?)?,
            };
            let cols = u16::try_from(cols).unwrap_or(80).max(1);
            let rows = u16::try_from(rows).unwrap_or(24).max(1);
            let reviewed = reviewed.try_to_string(env)?;
            let expected = if reviewed.is_empty() {
                None
            } else {
                Some(serde_json::from_str(&reviewed).map_err(|_| {
                    NativeError::Engine(EngineError("workspace_changed".to_owned()))
                })?)
            };
            let opened = engine()?.open_shell(target, cols, rows, dark, expected)?;
            Ok(jlong::try_from(opened).unwrap_or(0))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// One bounded Linux read for the login whose monitor the user started.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_linuxSnapshot<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    login: jlong,
    first: jboolean,
) -> JString<'caller> {
    unowned
        .with_env(|env| -> Result<JString<'caller>, NativeError> {
            match engine()?.linux_snapshot(id(session), id(login), first) {
                Some(value) => Ok(JString::from_str(env, value.to_string())?),
                None => Ok(JString::default()),
            }
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `nextEvent(timeoutMs)`: the next event (the core's or a session's) as
/// JSON, or null.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_nextEvent<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    timeout_ms: jint,
) -> JString<'caller> {
    unowned
        .with_env(|env| -> Result<JString<'caller>, NativeError> {
            let timeout = Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(0));
            match engine()?.next_event(timeout) {
                Some(event) => Ok(JString::from_str(env, event)?),
                None => Ok(JString::default()),
            }
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `reply(session, prompt, kind, text)`: answers a prompt; `text` is the
/// UTF-8 of a password or an answer, wiped on both sides after the call.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_reply<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    prompt: jlong,
    kind: JString<'caller>,
    text: JByteArray<'caller>,
) {
    unowned
        .with_env(|env| -> Result<(), NativeError> {
            let kind = kind.try_to_string(env)?;
            let text = if text.is_null() {
                None
            } else {
                let mut bytes = env.convert_byte_array(&text)?;
                let value = String::from_utf8(bytes.clone())
                    .ok()
                    .map(SecretString::from);
                bytes.fill(0);
                value
            };
            engine()?.reply(id(session), id(prompt), &kind, text)?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `key(session, code, ctrl, alt, shift)`: a key of the extra keys row or
/// a hardware keyboard (`Native.KEY_*`); Shift+Home, End, PgUp and PgDn on
/// the normal screen scroll the view (D224).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_key<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    code: jint,
    ctrl: jboolean,
    alt: jboolean,
    shift: jboolean,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            use alacritty_terminal::grid::Scroll;
            let engine = engine()?;
            let Some(key) = Key::from_code(code) else {
                return Ok(());
            };
            let terminal = engine.terminal(id(session))?;
            let modes = screen::modes(&terminal);
            let backspace = engine.backspace(id(session))?;
            let mods = Mods { shift, alt, ctrl };
            let scroll = match input::key_action(key, modes, mods, backspace) {
                KeyAction::Send(bytes) => return Ok(engine.send(id(session), bytes)?),
                KeyAction::ScrollPageUp => Scroll::Delta(screen::page(&terminal)),
                KeyAction::ScrollPageDown => Scroll::Delta(-screen::page(&terminal)),
                KeyAction::ScrollTop => Scroll::Top,
                KeyAction::ScrollBottom => Scroll::Bottom,
            };
            engine.scroll_view(id(session), scroll)?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `text(session, text, ctrl, alt)`: text from the soft keyboard.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_text<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    text: JString<'caller>,
    ctrl: jboolean,
    alt: jboolean,
) {
    unowned
        .with_env(|env| -> Result<(), NativeError> {
            let text = text.try_to_string(env)?;
            engine()?.send(id(session), input::text_bytes(&text, ctrl, alt))?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// The host a password key call names.
fn password_host(
    env: &mut jni::Env<'_>,
    vault_id: &JString<'_>,
    record_id: &JString<'_>,
) -> Result<shellpp_core::service::dto::RecordRef, NativeError> {
    let parse = |text: String| {
        uuid::Uuid::parse_str(&text)
            .map_err(|_| NativeError::Engine(EngineError("bad record id".to_owned())))
    };
    Ok(shellpp_core::service::dto::RecordRef {
        vault_id: parse(vault_id.try_to_string(env)?)?,
        record_id: parse(record_id.try_to_string(env)?)?,
    })
}

/// `passwordState(session, vaultId, recordId)`: whether the password key
/// can send now (the key's look and the reason a tap shows, D223 item 13):
/// 0 it can, else the refusal of `sendPassword` (1, 2 or 5). The password
/// is not read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_passwordState<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    vault_id: JString<'caller>,
    record_id: JString<'caller>,
) -> jint {
    unowned
        .with_env(|env| -> Result<jint, NativeError> {
            let host = password_host(env, &vault_id, &record_id)?;
            Ok(engine()?.password_state(id(session), host)? as jint)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `sendPassword(session, vaultId, recordId)`: the host's effective password
/// (its own, else its identity's, data-model 8.3) into the session once,
/// without Enter (D220: the password key, after the user confirmed it). It
/// goes from the vault to the session here and never crosses into Kotlin,
/// as injected input that the history capture never takes for a command,
/// in buffers wiped once it is written (D223). Refused when the session
/// records its output (an echoing prompt would put it in the recording) or
/// the password holds a control character (a line break would be an
/// Enter), and when the session is not connected or was opened to another
/// host; checked again here, whatever the key showed. The answer: 0 sent,
/// 1 no password, 2 recorded, 3 control character, 5 not connected to this
/// host.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_sendPassword<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    vault_id: JString<'caller>,
    record_id: JString<'caller>,
) -> jint {
    unowned
        .with_env(|env| -> Result<jint, NativeError> {
            let host = password_host(env, &vault_id, &record_id)?;
            Ok(engine()?.send_password(id(session), host)? as jint)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `pastePreview(text, confirmSetting)`: whether a paste of `text` asks
/// first, by the desktop's rule (UI 4.3, `paste::needs_confirmation`: a line
/// break and `terminal.confirm_multiline_paste` on; D223): `null` when it
/// goes at once, else the dialog's preview as JSON (`lines`, the first
/// lines as they would be pasted, and `more`, how many are not shown).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_pastePreview<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    text: JString<'caller>,
    confirm_setting: jboolean,
) -> jni::sys::jstring {
    unowned
        .with_env(|env| -> Result<jni::sys::jstring, NativeError> {
            let text = text.try_to_string(env)?;
            let clean = shellpp_terminal::paste::sanitize(&text);
            if !shellpp_terminal::paste::needs_confirmation(&clean, confirm_setting) {
                return Ok(std::ptr::null_mut());
            }
            let preview = shellpp_terminal::paste::PastePreview::new(&clean);
            let json = serde_json::json!({ "lines": preview.lines, "more": preview.more });
            Ok(env.new_string(json.to_string())?.into_raw())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// Find in scrollback without sending text or modifying the viewport.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_search<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    query: JString<'caller>,
    index: jint,
) -> jni::sys::jstring {
    unowned
        .with_env(|env| -> Result<jni::sys::jstring, NativeError> {
            let query = query.try_to_string(env)?;
            let result = screen::search(&engine()?.terminal(id(session))?, &query, index);
            Ok(env
                .new_string(serde_json::json!(result).to_string())?
                .into_raw())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `paste(session, text)`: a paste, bracketed when the program asked for it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_paste<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    text: JString<'caller>,
) {
    unowned
        .with_env(|env| -> Result<(), NativeError> {
            let text = text.try_to_string(env)?;
            let engine = engine()?;
            let terminal = engine.terminal(id(session))?;
            let bracketed = terminal
                .term()
                .lock()
                .mode()
                .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
            let clean = shellpp_terminal::paste::sanitize(&text);
            engine.send(
                id(session),
                shellpp_terminal::paste::paste_bytes(&clean, bracketed),
            )?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `putCursor(session, col, row)`: puts the cursor on the tapped cell
/// (blocks for the walk; call it off the main thread). `true` when it got
/// there or a click was sent.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_putCursor<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    col: jint,
    row: jint,
) -> jboolean {
    unowned
        .with_env(|_env| -> Result<jboolean, NativeError> {
            let wait = Duration::from_millis(400);
            Ok(engine()?.put_cursor(id(session), cell(col, row), wait)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `snapshot(session, takeBell)`: the visible screen (`screen.rs` describes
/// it); the terminal view takes the bell, a preview does not.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_snapshot<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    take_bell: jboolean,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> Result<JByteArray<'caller>, NativeError> {
            let bytes = screen::snapshot(&engine()?.terminal(id(session))?, take_bell);
            Ok(env.byte_array_from_slice(&bytes)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `awaitWake(session)`: blocks until the screen has something new;
/// `false` when the session's terminal is gone.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_awaitWake<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
) -> jboolean {
    unowned
        .with_env(|_env| -> Result<jboolean, NativeError> { Ok(engine()?.await_wake(id(session))) })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `wake(session)`: wakes one `awaitWake` of the session (does not block).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_wake<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            engine()?.wake(id(session));
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `resize(session, cols, rows)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_resize<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    cols: jint,
    rows: jint,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            let cols = u16::try_from(cols).unwrap_or(1);
            let rows = u16::try_from(rows).unwrap_or(1);
            engine()?.resize(id(session), cols, rows)?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `scroll(session, lines)`: up into the scrollback when positive, 0 to
/// the bottom.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_scroll<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    lines: jint,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            engine()?.scroll(id(session), lines)?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `close(session)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_close<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            engine()?.close(id(session));
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `setTheme(slug)`: Settings → Font & colours, the theme of new terminals
/// ("" follows the system's mode).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_setTheme<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    slug: JString<'caller>,
) {
    unowned
        .with_env(|env| -> Result<(), NativeError> {
            let slug = slug.try_to_string(env)?;
            engine()?.set_theme(Some(slug));
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `reconnectDropped()`: the network came back; dropped sessions try again
/// now (M2). How many did.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_reconnectDropped<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) -> jint {
    unowned
        .with_env(|_env| -> Result<jint, NativeError> {
            Ok(jint::try_from(engine()?.reconnect_dropped()).unwrap_or(jint::MAX))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `openSessions()`: how many sessions are open (the service's
/// notification).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_openSessions<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) -> jint {
    unowned
        .with_env(|_env| -> Result<jint, NativeError> {
            Ok(jint::try_from(engine()?.open_sessions().len()).unwrap_or(jint::MAX))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `openSftp(vaultId, recordId)`: an SFTP session to a saved host (UI spec
/// 10); its prompts come as session events. Returns its handle.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_openSftp<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    vault_id: JString<'caller>,
    record_id: JString<'caller>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<jlong, NativeError> {
            let parse = |text: String| {
                uuid::Uuid::parse_str(&text)
                    .map_err(|_| NativeError::Engine(EngineError("bad record id".to_owned())))
            };
            let target = SessionTarget::Host {
                vault_id: parse(vault_id.try_to_string(env)?)?,
                record_id: parse(record_id.try_to_string(env)?)?,
            };
            let opened = engine()?.open_sftp(target)?;
            Ok(jlong::try_from(opened).unwrap_or(0))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `sftpCall(session, command, input)`: a request of the remote panel
/// (`sftp.rs`), answered as JSON. Blocks; off the main thread.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_sftpCall<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    command: JString<'caller>,
    input: JString<'caller>,
) -> JString<'caller> {
    unowned
        .with_env(|env| -> Result<JString<'caller>, NativeError> {
            let command = command.try_to_string(env)?;
            let input = input.try_to_string(env)?;
            let answer = engine()?.sftp_call(id(session), &command, input.as_bytes());
            Ok(JString::from_str(env, answer)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `sftpDownload(session, remote, local)`: queues a download into the cache
/// file `local`; returns the transfer's id (its events: `kind` "transfer").
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_sftpDownload<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    remote: JString<'caller>,
    local: JString<'caller>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<jlong, NativeError> {
            let remote = remote.try_to_string(env)?;
            let local = std::path::PathBuf::from(local.try_to_string(env)?);
            let transfer = engine()?.sftp_download(id(session), remote, local)?;
            Ok(jlong::try_from(transfer).unwrap_or(0))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `sftpUpload(session, local, remote)`: queues an upload of the cache file
/// `local`; returns the transfer's id.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_sftpUpload<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    session: jlong,
    local: JString<'caller>,
    remote: JString<'caller>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<jlong, NativeError> {
            let local = std::path::PathBuf::from(local.try_to_string(env)?);
            let remote = remote.try_to_string(env)?;
            let transfer = engine()?.sftp_upload(id(session), local, remote)?;
            Ok(jlong::try_from(transfer).unwrap_or(0))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `transferCancel(transfer)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_shellpp_android_Native_transferCancel<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    transfer: jlong,
) {
    unowned
        .with_env(|_env| -> Result<(), NativeError> {
            engine()?.transfer_cancel(id(transfer));
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}
