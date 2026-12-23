//! Strings of the window shell added in stage 2b: the session tab menu
//! (UI 4.4), Rename, the close-window confirmation (UI 1.4, 4.6) and
//! Restore (UI 6). The frame's older strings are in `crate::i18n`.

/// The session tab menu (UI 4.4), in its order.
pub const MENU_DUPLICATE: &str = "Duplicate";
pub const MENU_DUPLICATE_NEW_WINDOW: &str = "Duplicate in a New Window";
pub const MENU_RENAME: &str = "Rename";
pub const MENU_SPLIT_HORIZONTALLY: &str = "Split Horizontally";
pub const MENU_SPLIT_VERTICALLY: &str = "Split Vertically";
pub const MENU_BROADCAST_INPUT: &str = "Broadcast Input";
pub const MENU_BROADCAST_STOP: &str = "Stop Broadcast Input";
/// Broadcast input asked with fewer than two connected panes (D81).
pub const BROADCAST_TOO_FEW: &str = "Broadcast input needs two connected panes";
/// The tab list of Broadcast input (D86).
pub const BROADCAST_TITLE: &str = "Broadcast input";
pub const BROADCAST_HINT: &str =
    "What you type in a connected pane of a ticked tab goes to the connected panes of all of them.";
pub const BROADCAST_START: &str = "Start";
pub const BROADCAST_CANCEL: &str = "Cancel";
pub const MENU_CLOSE: &str = "Close";

/// Accessible name of the inline Rename field.
pub const RENAME_FIELD: &str = "Tab name";

/// Closing a window while its sessions are active (UI 1.4, 4.6).
pub const CLOSE_WINDOW_TITLE: &str = "Close this window?";
pub const CLOSE_WINDOW_CANCEL: &str = "Cancel";
pub const CLOSE_WINDOW_OK: &str = "Close Window";

/// "1 session in this window is open. It will be closed."
pub fn close_window_body(sessions: usize) -> String {
    if crate::language::russian_ui() {
        return format!("Все открытые сеансы в этом окне ({sessions}) будут закрыты.");
    }
    if sessions == 1 {
        "1 session in this window is open. It will be closed.".to_owned()
    } else {
        format!("{sessions} sessions in this window are open. They will be closed.")
    }
}

/// The toast when Restore found nothing it could open (the hosts are gone).
pub const RESTORE_NOTHING: &str = "Nothing from the previous launch could be restored.";

/// A split run whose hosts were removed down to fewer than two (D81).
pub const SPLIT_RUN_TOO_FEW: &str = "A split tab needs two to four saved hosts";

/// New Serial Connection (UI 1.4, 2.2; D88, D95).
pub const SERIAL_TITLE: &str = "New Serial Connection";
pub const SERIAL_PORT: &str = "Port";
pub const SERIAL_LOOKING: &str = "Looking for ports\u{2026}";
pub const SERIAL_NO_PORTS: &str = "No serial ports found. Type the port name.";
/// Under a port name that is not among the ports found.
pub const SERIAL_NOT_FOUND: &str = "Not found now";
pub const SERIAL_TOO_LONG: &str = "The port name is too long";
/// After Connect, when the settings could not be written.
pub const SERIAL_NOT_KEPT: &str = "The serial settings were not kept for the next time";
pub const SERIAL_REFRESH: &str = "Look for ports again";
pub const SERIAL_BAUD: &str = "Baud rate";
pub const SERIAL_DATA_BITS: &str = "Data bits";
pub const SERIAL_PARITY: &str = "Parity";
pub const SERIAL_STOP_BITS: &str = "Stop bits";
pub const SERIAL_FLOW: &str = "Flow control";
pub const SERIAL_NONE: &str = "None";
pub const SERIAL_ODD: &str = "Odd";
pub const SERIAL_EVEN: &str = "Even";
pub const SERIAL_XON_XOFF: &str = "XON/XOFF";
pub const SERIAL_RTS_CTS: &str = "RTS/CTS";
pub const SERIAL_CANCEL: &str = "Cancel";
pub const SERIAL_CONNECT: &str = "Connect";
