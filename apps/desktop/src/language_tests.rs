use super::{counted, russian};

#[test]
fn count_uses_russian_teen_exceptions() {
    for (n, expected) in [
        (0, "0 хостов"),
        (1, "1 хост"),
        (2, "2 хоста"),
        (4, "4 хоста"),
        (5, "5 хостов"),
        (11, "11 хостов"),
        (14, "14 хостов"),
        (21, "21 хост"),
        (22, "22 хоста"),
        (101, "101 хост"),
        (112, "112 хостов"),
    ] {
        assert_eq!(counted(n, ["хост", "хоста", "хостов"]), expected);
    }
}

#[test]
fn all_static_ui_labels_have_a_russian_translation() {
    // Each screen keeps its English constants in strings.rs. Inspect the
    // literal declarations, including Rust line continuations and escapes.
    let sources = [
        (
            "terminal_sidebar/history.rs",
            include_str!("terminal_sidebar/history.rs"),
        ),
        ("i18n.rs", include_str!("i18n.rs")),
        (
            "data_transfer/strings.rs",
            include_str!("data_transfer/strings.rs"),
        ),
        (
            "forwarding/strings.rs",
            include_str!("forwarding/strings.rs"),
        ),
        ("hosts/strings.rs", include_str!("hosts/strings.rs")),
        (
            "import_sources/strings.rs",
            include_str!("import_sources/strings.rs"),
        ),
        ("keychain/strings.rs", include_str!("keychain/strings.rs")),
        (
            "known_hosts/strings.rs",
            include_str!("known_hosts/strings.rs"),
        ),
        ("lock/strings.rs", include_str!("lock/strings.rs")),
        ("logs/strings.rs", include_str!("logs/strings.rs")),
        ("new_tab/strings.rs", include_str!("new_tab/strings.rs")),
        ("panels/strings.rs", include_str!("panels/strings.rs")),
        (
            "session_ui/strings.rs",
            include_str!("session_ui/strings.rs"),
        ),
        ("settings/strings.rs", include_str!("settings/strings.rs")),
        ("sftp/strings.rs", include_str!("sftp/strings.rs")),
        ("shell/strings.rs", include_str!("shell/strings.rs")),
        ("snippets/strings.rs", include_str!("snippets/strings.rs")),
        ("sync_ui/strings.rs", include_str!("sync_ui/strings.rs")),
        (
            "terminal_sidebar/strings.rs",
            include_str!("terminal_sidebar/strings.rs"),
        ),
        ("trash/strings.rs", include_str!("trash/strings.rs")),
        ("updates/strings.rs", include_str!("updates/strings.rs")),
    ];
    // Technical names, example values, file names and punctuation.
    let unchanged = [
        "Shell++",
        " / ",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "..",
        "22",
        "23",
        "Backspace",
        "CSV",
        "E",
        "ECDSA",
        "Ed25519",
        "Enter",
        "FIDO2",
        "HTTP",
        "Keepalive",
        "Mac",
        "OK",
        "P-256",
        "P-384",
        "P-521",
        "RDP",
        "RSA",
        "RTS/CTS",
        "SFTP",
        "SOCKS",
        "SOCKS5",
        "SSH",
        "SSH ID",
        "Telnet",
        "XON/XOFF",
        "^? (DEL)",
        "^H",
        "gpt-4o-mini, llama3.1 …",
        "session.txt",
        "shellpp-known_hosts",
        "timeout|refused",
        "utf-8",
        "~ $ ls",
        "~/.ssh",
        "~/.ssh/config",
        "~/.ssh/known_hosts",
        "›",
    ];
    let continuation = regex::Regex::new(r"\\\r?\n\s*").unwrap();
    let unicode = regex::Regex::new(r"\\u\{([0-9a-fA-F]+)\}").unwrap();
    let declaration =
        regex::Regex::new(r#"pub const (\w+): &str =\s*("(?:[^"\\]|\\.)*");"#).unwrap();
    let mut missing = Vec::new();
    for (file, source) in sources {
        let source = continuation.replace_all(source, "");
        let source = unicode.replace_all(&source, |m: &regex::Captures<'_>| {
            char::from_u32(u32::from_str_radix(&m[1], 16).unwrap())
                .unwrap()
                .to_string()
        });
        assert!(declaration.is_match(&source), "no labels in {file}");
        for m in declaration.captures_iter(&source) {
            let en: String = serde_json::from_str(&m[2]).unwrap();
            if !unchanged.contains(&en.as_str()) && (russian(&en) == en || russian(&en).is_empty())
            {
                missing.push(format!("{file} {} ({en})", &m[1]));
            }
        }
    }
    assert!(missing.is_empty(), "Missing translations: {missing:#?}");
}
