//! The texts of the Port Forwarding screen (UI 8).

// Action bar (8.1).
pub const NEW_RULE: &str = "New forwarding";
pub const NEW_RULE_MENU: &str = "New forwarding of a type";
pub const NEW_LOCAL: &str = "Local forwarding";
pub const NEW_REMOTE: &str = "Remote forwarding";
pub const NEW_DYNAMIC: &str = "Dynamic (SOCKS) forwarding";
pub const SEARCH_PLACEHOLDER: &str = "Search rules";

pub(super) fn selected(count: usize) -> String {
    if crate::language::russian_ui() {
        return format!("Выбрано {count}");
    }
    format!("{count} selected")
}

// Cards (8.2).
pub const STOPPED: &str = "Stopped";
pub const STARTING: &str = "Starting";
pub const RUNNING: &str = "Running";

pub fn running_with_connections(count: usize) -> String {
    let noun = if crate::language::russian_ui() {
        match (count % 100, count % 10) {
            (11..=14, _) => "подключений",
            (_, 1) => "подключение",
            (_, 2..=4) => "подключения",
            _ => "подключений",
        }
    } else if count == 1 {
        "connection"
    } else {
        "connections"
    };
    format!("{} · {count} {noun}", crate::language::label(RUNNING))
}

pub fn traffic_labels() -> [&'static str; 2] {
    if crate::language::russian_ui() {
        ["На SSH-хост", "С SSH-хоста"]
    } else {
        ["To SSH host", "From SSH host"]
    }
}

pub const EMPTY_TITLE: &str = "No forwarding rules";
pub const EMPTY_BODY: &str =
    "A rule opens a port here or on a server and carries its connections through SSH.";
pub const NO_MATCHES: &str = "No rules match the search";
pub const NO_HOSTS: &str = "Add a host first: a rule goes through one of your SSH hosts.";

/// "Reconnecting (attempt 2)".
pub fn reconnecting(attempt: u32) -> String {
    if crate::language::russian_ui() {
        return format!("Повторное подключение (попытка {attempt})");
    }
    format!("Reconnecting (attempt {attempt})")
}

/// "Port 8080 is busy. Choose another port." (UI 8.4.)
pub fn port_busy(port: u16) -> String {
    if crate::language::russian_ui() {
        return format!("Порт {port} занят. Выберите другой.");
    }
    format!("Port {port} is busy. Choose another port.")
}

/// "Port 80 needs administrator rights. Choose a port above 1023."
pub fn port_denied(port: u16) -> String {
    if crate::language::russian_ui() {
        return format!("Порт {port} требует прав администратора. Выберите порт выше 1023.");
    }
    format!("Port {port} needs administrator rights. Choose a port above 1023.")
}

pub const ADDRESS_UNAVAILABLE: &str = "This computer has no such address.";
pub const REFUSED: &str =
    "The server refused to listen on that port: it is in use or forwarding is off there.";
pub const DISCONNECTED: &str = "The connection is closed.";
pub const TIMEOUT: &str = "The server did not answer in time.";

// Menu (8.2).
pub const START: &str = "Start";
pub const STOP: &str = "Stop";
pub const EDIT: &str = "Edit";
pub const DUPLICATE: &str = "Duplicate";
pub const REMOVE: &str = "Remove";
pub const CANCEL: &str = "Cancel";
pub const REMOVE_TITLE: &str = "Remove forwarding rule?";
pub const REMOVED: &str = "Forwarding rule removed";
pub const REMOVE_FAILED: &str = "The rule could not be removed";
pub const UNDO_FAILED: &str = "The rule could not be brought back";
pub const SAVE_FAILED: &str = "The rule could not be saved";
pub const COPY_SUFFIX: &str = "Copy";

/// "Remove "Database"? Its port closes now."
pub fn remove_body(title: &str, running: bool) -> String {
    if crate::language::russian_ui() {
        return if running {
            format!("Удалить «{title}»? Порт закроется сразу.")
        } else {
            format!("Удалить «{title}»?")
        };
    }
    if running {
        format!("Remove \"{title}\"? Its port closes now.")
    } else {
        format!("Remove \"{title}\"?")
    }
}

pub(super) fn remove_many_body(count: usize, active: usize) -> String {
    if crate::language::russian_ui() {
        let rules = crate::language::counted(count, ["правило", "правила", "правил"]);
        let mut body = format!("Будет удалено {rules}. Активных правил — {active}.");
        if active > 0 {
            body.push_str(" Их порты сразу закроются.");
        }
        return body;
    }
    let mut body = format!("This will remove {count} forwarding rules.");
    match active {
        0 => body.push_str(" None are active."),
        1 => body.push_str(" 1 active rule will stop immediately."),
        _ => body.push_str(&format!(
            " The {active} active rules will stop immediately."
        )),
    }
    body
}

pub(super) fn removed(count: usize) -> String {
    if count == 1 {
        return crate::language::label(REMOVED).to_owned();
    }
    if crate::language::russian_ui() {
        let rules = crate::language::counted(count, ["правило", "правила", "правил"]);
        return format!("Удалено {rules}");
    }
    format!("{count} forwarding rules removed")
}

pub(super) fn remove_failed(count: usize) -> &'static str {
    if count == 1 {
        return crate::language::label(REMOVE_FAILED);
    }
    crate::language::tr(
        "The rules could not be removed",
        "Не удалось удалить правила",
    )
}

pub(super) fn undo_failed(count: usize) -> &'static str {
    if count == 1 {
        return crate::language::label(UNDO_FAILED);
    }
    crate::language::tr(
        "The rules could not be restored",
        "Не удалось восстановить правила",
    )
}

// Form (8.4).
pub const PANEL_NEW: &str = "New forwarding";
pub const PANEL_EDIT: &str = "Forwarding rule";
pub const TYPE: &str = "Type";
pub const TYPE_LOCAL: &str = "Local";
pub const TYPE_REMOTE: &str = "Remote";
pub const TYPE_DYNAMIC: &str = "Dynamic";
pub const EXPLAIN_LOCAL: &str =
    "A port on this computer leads to a service that the SSH host can reach.";
pub const EXPLAIN_REMOTE: &str =
    "A port on the SSH host leads back to a service that this computer can reach.";
pub const EXPLAIN_DYNAMIC: &str =
    "A SOCKS proxy on this computer: every connection through it goes via the SSH host.";
pub const HOST: &str = "Via host";
pub const HOST_NONE: &str = "Choose a host";
pub const LABEL: &str = "Label";
pub const LABEL_PLACEHOLDER: &str = "Database";
pub const LISTEN_HERE: &str = "Listen on this computer";
pub const LISTEN_THERE: &str = "Listen on the SSH host";
pub const SOCKS_HERE: &str = "SOCKS proxy on this computer";
pub const DEST_THERE: &str = "Destination, as the SSH host sees it";
pub const DEST_HERE: &str = "Destination, as this computer sees it";
pub const ADDRESS: &str = "Address";
pub const PORT: &str = "Port";
pub const AUTOSTART: &str = "Start automatically";
pub const ON_CONNECT: &str = "When I connect to the host";
pub const ON_LAUNCH: &str = "When the app starts";
pub const ON_LAUNCH_NOTE: &str = "While the app is locked, the rule waits for unlock.";
pub const WIDE_LOCAL: &str =
    "The port opens to every network this computer is on, not only to this computer.";
pub const WIDE_REMOTE: &str = "The port opens to every network of the SSH host. The server allows it only with \
     GatewayPorts yes or clientspecified in its sshd_config.";
pub const CREATE: &str = "Create";
pub const CREATE_AND_START: &str = "Create and start";
pub const SAVE: &str = "Save";

// Wizard (8.3).
pub const CONTINUE: &str = "Continue";
pub const BACK: &str = "Back";
pub const SKIP_WIZARD: &str = "Skip wizard";
pub const VAULT_NOTE: &str = "The rule is saved in your personal vault.";
pub const ASK_TYPE: &str = "What should the rule do?";
pub const ASK_HOST: &str = "Which SSH host does it go through?";
pub const ASK_LISTEN_LOCAL: &str = "Where does the port open on this computer?";
pub const ASK_LISTEN_REMOTE: &str = "Where does the port open on the SSH host?";
pub const ASK_LISTEN_DYNAMIC: &str = "Where does the SOCKS proxy listen on this computer?";
pub const ASK_DEST_LOCAL: &str = "Where do its connections go, as the SSH host sees it?";
pub const ASK_DEST_REMOTE: &str = "Where do its connections go, as this computer sees it?";
pub const ASK_SUMMARY: &str = "Name the rule and check it";
pub const SUMMARY: &str = "The rule";
pub const NODE_COMPUTER: &str = "This computer";
pub const NODE_FIREWALL: &str = "Firewall";
pub const NODE_HOST: &str = "SSH host";
pub const NODE_SERVICE: &str = "Service";
pub const NODE_INTERNET: &str = "Internet";
pub const PORT_MARK: &str = "port";
pub const SOCKS_MARK: &str = "SOCKS";

/// "Step 2 of 5".
pub fn step_of(number: usize, total: usize) -> String {
    if crate::language::russian_ui() {
        return format!("Шаг {number} из {total}");
    }
    format!("Step {number} of {total}")
}

// Field errors.
pub const ERROR_HOST: &str = "Choose the host the rule goes through.";
pub const ERROR_PORT: &str = "Enter a port from 1 to 65535.";
pub const ERROR_ADDRESS: &str = "Enter an IP address or localhost.";
pub const ERROR_DEST: &str = "Enter the destination address.";
pub const ERROR_TOO_LONG: &str = "This is too long.";
pub const ERROR_INVALID: &str = "This value is not valid.";
