# macOS acceptance checklist

CI runs the Rust workspace tests, including headless GPUI tests, on
macOS. Use this checklist for checks that need an actual desktop, system
services and keyboard input. This checklist covers a subset of the desktop
app. Record a skipped check and its reason separately from a pass.

## How to run it

1. On Apple Silicon, download the **shellpp-macos-arm64** artifact from
   the CI run for the commit being tested. Extract the artifact and, in
   the folder with the inner ZIP and its checksum, run

   ```sh
   shasum -a 256 -c shellpp-*-macos-arm64.zip.sha256
   ditto -x -k shellpp-*-macos-arm64.zip .
   codesign --verify --strict --verbose=2 Shell++.app
   ```

   The preview uses an ad-hoc signature. It has no Developer ID signature
   or Apple notarization. "Remember on this device" must be hidden. A
   checksum verifies the download and does not establish publisher identity.

   To build the same archive locally, run `bash scripts/package-macos.sh`
   on an Apple Silicon Mac with Xcode and Rust installed. The ZIP and
   checksum are in `target/package/`. For a native binary without the app
   bundle, use `cargo build --locked --release -p shellpp-desktop` and run
   `./target/release/shellpp` in the next step.

2. Start a dedicated shell with an empty SSH agent for this run. In
   Terminal run `ssh-agent /bin/zsh -f`, then run these commands in the
   new shell.

   ```sh
   export SHELLPP_DATA_DIR="$(mktemp -d)"
   ./Shell++.app/Contents/MacOS/shellpp &
   ```

   Keep that shell open. Use it for every restart and for section 13 so
   Shell++ and `ssh-add` use the same test agent. Use a fresh data directory
   for each build. Section 16 tests default paths in a separate disposable
   macOS user account.
3. Start the test SSH servers (below) in other Terminal windows.
4. Use only fictional test data (`CONTRIBUTING.md`, "Secrets and test data"):
   addresses from `example.com`, `example.org`, `192.0.2.0/24`,
   `198.51.100.0/24`, `203.0.113.0/24` or `2001:db8::/32`, the local test SSH
   servers on `127.0.0.1`, and a master password generated for the run (16 or
   more characters). Never enter real hosts or credentials.
5. Work through the sections in order. Mark each item `[x]` (pass) or write
   `FAIL` and a short note after it. Record the observed behavior when
   requested. Exclude credentials, recovery keys and tokens from reports.
6. Include the following details in the test report.

   | Field | Value |
   |---|---|
   | Date | |
   | Commit | |
   | macOS version | |
   | Architecture | arm64 / x86_64 |
   | Build | ad-hoc preview / local binary / Developer ID |
   | Tester | |

The checklist assumes the Mac preset. App shortcuts use Cmd. Ctrl+letter
goes to the shell when a terminal has focus
(`docs/ui-behavior-spec.md`, sections 0 and 12.5).

### Test SSH servers

SSH items use the project's russh test server (`tests/sshd`,
`shellpp-test-sshd`) on `127.0.0.1`. Its built-in shell is deterministic:
`echo <text>`, `exit [n]`, `term`, `size`, `lines <n>`, `read-secret`,
`alt-screen`, `agent-keys`, `later <s> <text>`, `bell`, `url`,
`title <text>`, `unicode`, `color`, `drop` (`tests/sshd/src/shell.rs`). The
server offers every authentication method that any of its users has, so the
keyboard-interactive user gets a server of its own. Generate the credentials
and the configurations once:

```sh
cargo build -p shellpp-test-sshd
export TEST_DIR="$(mktemp -d)"
export TEST_PASSWORD="$(openssl rand -hex 12)"
export TEST_KEY_PASSPHRASE="$(openssl rand -hex 12)"
export TEST_CODE_1="$(openssl rand -hex 3)" TEST_CODE_2="$(openssl rand -hex 3)"
./target/debug/shellpp-test-sshd keygen --type ed25519 \
  --out "$TEST_DIR/id_ed25519" --passphrase-env TEST_KEY_PASSPHRASE
cat > "$TEST_DIR/sshd.json" <<EOF
{"users": [{"name": "tester", "password": "$TEST_PASSWORD",
            "authorized_keys": ["$(cat "$TEST_DIR/id_ed25519.pub")"]}],
 "banner_comment": "Ubuntu-3ubuntu13"}
EOF
cat > "$TEST_DIR/otp.json" <<EOF
{"users": [{"name": "otp", "ki_name": "Test server", "ki_instruction": "Answer both codes.",
            "keyboard_interactive": [
              {"prompt": "First code: ", "echo": false, "answer": "$TEST_CODE_1"},
              {"prompt": "Second code: ", "echo": true, "answer": "$TEST_CODE_2"}]}]}
EOF
printf 'Test directory: %s\n' "$TEST_DIR"
# Keep the generated test values available in this terminal for the prompts.
printf '%s\n' "$TEST_PASSWORD" "$TEST_KEY_PASSPHRASE" "$TEST_CODE_1" "$TEST_CODE_2"
```

Start the main server in this window, and the keyboard-interactive server in
a second Terminal window (there, `cd` to the checkout and
set `TEST_DIR` to the directory printed above first). Run one command in
each window.

```sh
./target/debug/shellpp-test-sshd serve --config "$TEST_DIR/sshd.json"   # main server
./target/debug/shellpp-test-sshd serve --config "$TEST_DIR/otp.json"    # keyboard-interactive
```

Each server prints one line with `"port"` and `"host_key_fingerprint"`, then
reads commands from its terminal: `rotate-host-key`, `drop`, `accept off`,
`accept on`, `events` and `quit`. It stops when its terminal closes. Below,
`<port>` is the main server's port.

Use the generated values from the main server shell for the app prompts.
In the app shell, set `TEST_DIR` to the same test directory. Keep its SSH
agent empty until section 13.

## 1. Launch and first run (UI 13.1)

- [ ] The app starts without a crash dialog; the window opens centered at
      about 1280 × 800 with a minimum size of 960 × 600 logical pixels.
- [ ] The menu bar shows the app name "Shell++"; the Dock shows the app icon.
- [ ] The first-run screen is shown. Only the title bar drag area and the
      traffic lights are available; no tabs, sidebar or app content.
- [ ] Password and confirmation fields are masked; the show/hide control
      reveals and hides each value.
- [ ] Enter seven ASCII characters and move focus away. The field shows
      "At least 8 characters". The core requires at least eight Unicode
      scalar values after NFC normalization. A mismatch in Repeat password
      keeps Create vault disabled.
- [ ] The warning about losing access if the password is forgotten stays
      visible. The first-run screen also offers Restore from sync.
- [ ] The ad-hoc preview hides "Remember on this device". If the build
      offers it, check that it starts on and turn it off for the restart
      tests below.
- [ ] Enter the generated master password twice and choose Create vault.
      The local vault opens on Hosts without displaying a recovery key.
      Section 15.2 covers recovery with a test sync account.

## 2. Title bar and window (UI 1.1)

- [ ] The system traffic lights (close, minimize, zoom) are on the left of the
      custom title bar; the window has no system title text.
- [ ] The app menu button opens the Shell++ menu. No second set of window
      buttons appears on the right.
- [ ] App content starts to the right of the traffic lights; nothing is drawn
      under or over them, in both the light and the dark macOS appearance.
- [ ] Close, minimize and zoom work. Zoom toggles between the zoomed and the
      previous size.
- [ ] Dragging the empty title bar area moves the window; double-clicking it
      toggles zoom.
- [ ] Vaults is active. Its switcher shows Personal. SFTP and the "+" new
      tab button are available. Sections 8 and 9 cover session tabs.
- [ ] The notification center button is present (section 3.4). If an update
      is offered, the update button opens Settings ▸ Updates. Close it
      without downloading or installing anything.

## 3. Main window

### 3.1 Sidebar (UI 1.2)

- [ ] Above the separator the sidebar lists Hosts, Keychain, Port Forwarding,
      Snippets, Known Hosts and Logs. Recently deleted appears below the
      separator. Each selection highlights the current section.
- [ ] View ▸ Show/Hide Sidebar in the app menu hides and shows the sidebar.

### 3.2 Details panel (UI 1.3)

- [ ] Selecting a host opens the panel on the right; the host list narrows
      and is not covered by the panel.
- [ ] The header shows the title ("Host details", "New host", "Group
      details" or "New group"), the "..." menu and the collapse button;
      collapse closes the panel.
- [ ] Dragging the panel edge resizes it between about 320 and 560 px; the
      width is kept after quitting and starting the app again.
- [ ] A new host with an empty address is a draft: closing the panel discards
      it without a prompt.
- [ ] An invalid value (for example port `70000`) is highlighted with the
      reason under the field and is not saved; after reopening the panel the
      last valid value is shown.

### 3.3 App menu (UI 1.4)

- [ ] Open the menu in the title bar. Check that it offers Vaults, SFTP,
      Settings, new local terminal, serial and RDP connections, import and
      export, Edit, View, Window, Help, Lock and Exit. Check shortcut hints
      against the Mac preset.
- [ ] Edit ▸ Undo, Redo, Cut, Copy, Paste and Select All work in a text field
      of the host panel, both from the menu and with Cmd+Z, Shift+Cmd+Z,
      Cmd+X, Cmd+C, Cmd+V and Cmd+A.
- [ ] View ▸ Zoom In, Zoom Out and Reset Zoom change the interface zoom; the
      terminal stays sharp and refits after a zoom change.
- [ ] View ▸ Full Screen enters and leaves macOS full screen.
- [ ] Window ▸ New Window opens a second window with the same data. A change
      in one window (for example a new host) appears in the other. Session
      tabs are per window: the second window has none of the first window's
      tabs.
- [ ] Every menu item acts on the focused window.
- [ ] New Local Terminal and Cmd+L open a local terminal tab (section 12).
      Cmd+Shift+L locks the app, including from Settings.
- [ ] Window ▸ Next Tab and Previous Tab switch between the session tabs of
      the focused window; Window ▸ Close Tab and Cmd+W close the active
      pane or tab. Option+arrows do not switch tabs (Option types characters).
- [ ] Help ▸ Documentation and Help ▸ Report an Issue open https pages in the
      default browser; Help ▸ About shows the app version.
- [ ] Vaults (Cmd+1) shows the Vaults tab; Settings (Cmd+,) opens Settings.
- [ ] Lock shows the unlock screen (section 14).
- [ ] Exit / Cmd+Q quits the app; with an open session it asks first
      (section 9.3).
- [ ] Cmd+2 opens SFTP and Cmd+Option+S opens the serial dialog.
- [ ] In-app shortcut hints (context menus, tooltips, the new tab page) use
      Cmd, not Ctrl.

### 3.4 Notification center (UI 1.5)

- [ ] The button opens the notification list. When empty, the list shows
      its empty-state text and the button has no unread counter. If an
      update notification is present, record the version it offers.

## 4. Hosts screen (UI 2)

Create at least two groups (one nested) and three hosts for this section.
One of them is "Test server": address `127.0.0.1`, the main test server's
port, username `tester` and the generated password (`TEST_PASSWORD`).

### 4.1 Search and quick connect (UI 2.1)

- [ ] The search bar spans the width; its placeholder mentions host search and
      `ssh user@hostname`.
- [ ] Typing filters groups and hosts in real time by label, address, tag and
      username (including a username inherited from a group); results include
      hosts in nested groups; clearing the search restores the folder.
- [ ] A search with no match shows the no-results text.
- [ ] The Connect button on the right of the search bar is disabled for a
      single word such as `web`, and enabled for `host.example.com`,
      `127.0.0.1:<port>`, `tester@127.0.0.1:<port>`,
      `ssh tester@127.0.0.1 -p <port>` and for the exact label of a saved
      host (`<port>`: the main test server).
- [ ] Return or Connect with `127.0.0.1:<port>` opens a session tab without
      saving a host: the username is asked, and the password form has no
      "Save" checkbox. After connecting, a toast offers to save the host;
      its action creates the host and opens its panel.
- [ ] The exact label of a saved host connects to that host with its settings
      (no prompt when its password is saved) and shows no save offer.

### 4.2 Action bar (UI 2.2)

- [ ] "New host" opens the host panel with focus in Address; its menu item
      "New Group" creates the group in the current folder and opens the group
      panel.
- [ ] The Terminal button opens a local terminal in a new tab (section 12).
- [ ] The tiles/list toggle switches the layout; the choice is kept after a
      restart.
- [ ] The tag filter combines tags with AND; active tags show as chips that
      can be removed.
- [ ] Sort: Manual (default), Name, Created, Modified; the choice is kept
      after a restart.
- [ ] The New host menu offers Import. The Serial and RDP actions open
      their respective dialogs. Cancel both without connecting.

### 4.3 Content (UI 2.3)

- [ ] Groups are listed above hosts. Opening a group shows breadcrumbs; each
      breadcrumb returns to its level.
- [ ] A group card shows its icon, name and the number of hosts in its
      subtree.
- [ ] A host card shows the neutral OS icon until the first connection, the
      label (or the address when there is no label) and a subtitle with
      protocol, username and group or tags; long text ends with an ellipsis.
- [ ] After a connection to the test server (banner comment
      `Ubuntu-3ubuntu13`) the card shows the generic Linux icon (never a
      distribution or vendor logo); it stays after a restart.
- [ ] The grid adapts to the window width; the selected card is highlighted.
- [ ] Cmd+click toggles a card in the selection (the macOS convention for
      Ctrl+click); Shift+click selects a range; Ctrl+click opens the context
      menu, as a right click does. Record the actual behavior if it differs.
- [ ] Multi-selection offers Connect, Move to and Remove.
- [ ] In Manual sort, dragging a card reorders it and the order is kept after
      a restart; in Name sort, dragging does not reorder; dropping a host on a
      group card moves it into the group in any sort mode.
- [ ] An empty vault shows the empty state with "Create host"; an empty
      folder shows its own text.

### 4.4 Host card actions (UI 2.4)

- [ ] A click selects the card and opens its details; a double click connects
      in a new session tab.
- [ ] Option+double click opens the session in a new window (UI 2.4 names
      Alt, which is Option on a Mac keyboard). Record the behavior.
- [ ] Return on a selected card connects; with several cards selected, Return
      (and Connect in the context menu) opens one tab per host.
- [ ] E opens the selected host with focus in Address; the arrow keys move the
      selection.
- [ ] Right-click a single host. Check that Quick Connect, Connect,
      Add to Workspace, Edit Host Details, Move to, Copy to, Duplicate,
      Copy Link and Remove are reachable.
- [ ] Connect includes SSH, SFTP and RDP. Open the test SSH host in a
      new window and record the shortcut hint.
- [ ] Move to ▸ moves the host into a group and back to the top level.
- [ ] Duplicate creates "<label> Copy" right after the original.
- [ ] Copy Link puts `shellpp://host/<id>` on the clipboard (paste into
      TextEdit).
- [ ] Remove a test host and click Undo within five seconds. The host
      returns with its saved password.
- [ ] Remove it again and let the toast expire. The host is listed in
      Recently deleted and can be restored from there.

## 5. Host panel (UI 3.1-3.3)

- [ ] Address has the focus when the panel opens for a new host; the address
      row shows the host's OS icon (neutral until detected).
- [ ] The host appears in the list as soon as a valid address is typed; there
      is no save button; edits are kept after a restart.
- [ ] General: Label; Parent Group (search, and creating a group on the fly);
      Tags (Enter or comma adds a chip, autocomplete from other hosts, chips
      can be removed); Color (8 colors, graphite by default); Notes (several
      lines); Backspace (Default, `^?`, `^H`).
- [ ] SSH: the port field (placeholder 22) is on the same line as "SSH";
      username; password masked, and show reveals the saved value.
- [ ] Port and username inherited from a group show as placeholders
      "<value> (from group <name>)".
- [ ] For a host with no linked credentials, "+" offers Identity, Key and
      Certificate. Select Key and open the file picker. Use Cmd+Shift+G
      to navigate to the test key in `$TEST_DIR/id_ed25519` and enter its
      passphrase. Leave "Save passphrase" off. Check that the host shows
      the linked key and that unlinking makes Key available again.
- [ ] The Connect button is pinned to the bottom: disabled for a draft,
      connects for a saved host.
- [ ] Show more: Agent Forwarding, Environment Variables (a duplicate name is
      an error), Charset (UTF-8 default), Keepalive (empty = global; a value
      out of range is an error), Record history, Record output, terminal theme
      (preview, name, picker with default, Graphite and Paper); all are kept
      after a restart.
- [ ] The "..." menu lists Connect, Duplicate and Remove.
- [ ] Startup snippet, Host Chaining and Proxy controls are reachable.
      Leave them unset for the SSH checks.

## 6. Group panel (UI 3.4)

- [ ] A group can be created with only a name; an empty name shows the
      required-field error.
- [ ] Parent Group search excludes the group itself and its subgroups.
- [ ] Color can be chosen and is kept.
- [ ] SSH username and port are inherited by hosts and subgroups, shown as
      "from group" placeholders; the nearest group wins.
- [ ] The group menu (right click on a group card, and the panel "..." menu)
      lists Open, Edit, Move to ▸, Remove.
- [ ] Removing an empty group asks for confirmation; removing a non-empty
      group says that its subgroups and hosts move one level up, and they do.
- [ ] The group's SSH block offers a key or identity and Host Chaining.
      Leave the test server's group without credentials for section 7.

## 7. SSH sessions (UI 4.1, 4.8, 10.2)

Use the host "Test server" of section 4. For the first-connection items,
remove its Known Hosts entry first if section 4 already connected.

### 7.1 Connecting and the host key

- [ ] A double click opens a session tab with the connection screen: host
      name, address with user and port, the current step, Cancel and the
      "connecting" status dot.
- [ ] First connection: the host key dialog appears inside the tab with the
      address `[127.0.0.1]:<port>`, key type `ssh-ed25519` and the fingerprint
      of the server's first line; "Accept and save" is the default button
      (Return).
- [ ] "Connect once" connects and stores nothing: the next connection asks
      again. "Accept and save" stores the key: the next connection does not
      ask.
- [ ] Cancel at the host key step shows the failure state with Retry and
      Close.
- [ ] After connecting, the tab shows only server output (the line "Welcome to
      shellpp-test-sshd", then the prompt `tester@shellpp-test:~$ `), without
      an app banner. The terminal fills the area below the title bar with a
      small padding and no Vaults sidebar.
- [ ] Focus is in the terminal at once: typing `echo hi` and Return prints
      `hi`. UTF-8 input (`echo é ✓`) is echoed correctly.
- [ ] `term` prints `xterm-256color`. `size` prints the terminal size and
      changes after resizing the window, entering full screen or changing the
      interface zoom.
- [ ] Run `rotate-host-key` in the test server terminal and reconnect.
      The warning blocks the connection. At 960 × 600 and 150% and 200%
      zoom, check that both SHA256 fingerprints are readable in full,
      including their final characters. Scroll the dialog if needed.
- [ ] Return on the default Cancel button ends the attempt without
      replacing the saved key. Reconnect, verify the new fingerprint
      against the test server, then choose Replace saved key explicitly.
      Known Hosts shows the new fingerprint.

### 7.2 Prompts

- [ ] Clear the saved password of the host and connect: the password form
      appears in the tab (masked, Return = Continue, Cancel, "Save" off by
      default). A wrong password shows an error in the same form; the right
      one connects.
- [ ] With "Save" checked, the next connection does not ask.
- [ ] Quick connect to `127.0.0.1:<port>` asks for the username first.
- [ ] Keyboard-interactive: quick connect to `otp@127.0.0.1:<otp port>` (the
      second server). The server's name "Test server" and its instruction are
      shown in a frame above the question; the questions come one at a time;
      "First code" (`TEST_CODE_1`) is masked and "Second code"
      (`TEST_CODE_2`) is visible; right answers connect.
- [ ] A host with the linked encrypted key whose passphrase is not saved asks
      for the passphrase; a wrong one shows an error, the right one connects.
- [ ] Failure: type `accept off` in the server terminal and connect. The
      screen shows the reason (connection refused) with Retry and Close and
      makes no automatic attempts. After `accept on`, Retry connects.
- [ ] Cancelling a prompt ends in the failure state.

## 8. Terminal (UI 4.2, 4.3, 12.5)

### 8.1 Terminal rendering in GPUI

- [ ] Text is sharp on Retina and non-Retina displays (if available), in the
      Graphite and Paper themes; moving the window between displays keeps it
      sharp.
- [ ] `lines 5000` scrolls smoothly; the scrollback can be scrolled with the
      trackpad, and the scroll bar follows the theme.
- [ ] `unicode` shows `wide: 日本語 ✓ 👍` with the wide characters in two cells
      each; `color` shows 16 distinct colors.
- [ ] `alt-screen` switches to the alternate screen; `q` returns to the normal
      screen with the earlier output intact.

### 8.2 Keyboard (Mac set)

- [ ] Ctrl+C interrupts: after `sleep 30`, Ctrl+C prints `^C` and a new
      prompt. Ctrl+D on an empty line ends the session.
- [ ] Ctrl+L, Ctrl+K and Ctrl+P go to the shell; no app action fires.
- [ ] Option types characters (for example Option+e, then e gives `é` on the
      US layout) and fires no app shortcut.
- [ ] With the terminal focused, Cmd+1 shows Vaults and Cmd+2 shows SFTP.
      Cmd+3 through Cmd+9 switch to session tabs. Cmd+, opens Settings.
- [ ] Cmd+K on the Hosts screen and Cmd+Shift+K from a focused terminal open
      the search palette (section 10). Record what Cmd+K does while the
      terminal has focus.
- [ ] Cmd+C copies the selection (paste into TextEdit), Cmd+V pastes,
      Cmd+A selects all and Cmd+F opens the terminal sidebar
      on Tools with the search field focused.
- [ ] Record whether Edit ▸ Copy and Paste (Cmd+C, Cmd+V) copy and paste in
      the terminal.
- [ ] `url` prints `https://example.com/docs`; Cmd+click opens it in the
      default browser, a plain click does not.
- [ ] `bell` makes no sound (bell off by default); `title Test` does not
      change the tab title.

### 8.3 Mouse and paste (UI 4.3)

- [ ] A right click (or two-finger click) pastes a single line from the
      clipboard directly.
- [ ] Copy two lines from TextEdit; a right click opens the paste
      confirmation with a preview and the line count. Paste sends both lines,
      Cancel sends nothing.

### 8.4 Terminal sidebar (UI 4.2)

- [ ] The sidebar toggle at the right of the title bar is shown only while a
      session tab is active. The sidebar opens on the right and the terminal
      narrows (`size` reports fewer columns) instead of being covered.
- [ ] Tools, Snippets, History and Appearance are reachable.
- [ ] Tools: after `lines 200`, searching `line 150` highlights the matches
      and shows their count; next and previous move between them. Under the
      search, Autocomplete (beta): Off by default; with "This host's
      history", typing the start of an earlier command shows the rest muted
      after the cursor, and Tab or → types it (D142).
- [ ] History: after `echo one` and `echo two`, both are listed newest first.
      A click inserts the command into the terminal without running it.
- [ ] Not recorded: the secret typed after `read-secret`, a line typed while
      `alt-screen` is active, `export TOKEN=abc123`.
- [ ] An entry can be deleted; Clear removes the host's history after a
      confirmation.
- [ ] Appearance: the Font row leads to family, size and line spacing; the
      size buttons change the terminal at once and the size is kept after a
      restart. The themes Graphite and Paper have previews; the current one
      is highlighted; Paper applies at once and the host panel shows Paper
      afterwards.

## 9. Tabs, splits and session end (UI 1.1, 4.4, 4.6, 4.7)

### 9.1 Session tabs

- [ ] Session tabs appear to the right of the Vaults tab, never under the
      traffic lights, also in full screen and with ten or more tabs.
- [ ] At 960 × 600 and 200% zoom, check that the active session tab
      still shows a recognizable host name. Check that its close button
      works and that the tab strip scrolls when the tabs no longer fit.
- [ ] The active tab is marked with the accent bar, the same with the Paper
      theme (never a terminal theme color).
- [ ] The title bar between and after the tabs still moves the window and
      double-click still zooms; clicks on tabs do not move the window.
- [ ] The tab context menu offers Duplicate, Duplicate in a new window,
      Rename, Split horizontally, Split vertically and Close. With multiple
      session tabs or panes it offers Broadcast input. Keep it off for the
      independent input check below.
- [ ] Duplicate opens a second session to the same host; Duplicate in a new
      window opens it in a new window; Rename changes only the tab title (the
      host label stays).

### 9.2 Splits

- [ ] Cmd+D adds a pane to the right and Cmd+Shift+D adds one below. Each
      new pane shows the host picker with the search focused; choosing a
      recent host connects in that pane.
- [ ] Typing in one pane does not appear in the other; the divider can be
      dragged; the active pane is highlighted.
- [ ] Cmd+Option+arrows move the focus between panes; a click focuses a pane.
- [ ] `exit` in a pane closes only that pane.

### 9.3 Session end and reconnect

- [ ] `exit` closes the tab. With three session tabs, closing the middle one
      activates the left one, closing the leftmost activates the right one;
      closing the last one shows Vaults.
- [ ] `exit 3` keeps the tab with the output and "Session ended with code 3",
      Reconnect and Close; no automatic attempts.
- [ ] `drop` in the session, or `drop` in the server terminal: the output
      stays, the reason is shown with a countdown, and the automatic
      reconnect succeeds in the same tab.
- [ ] `accept off`, then `drop` in the server terminal: the attempts fail and
      the countdown grows (1, 2, 4 s ...); Cancel stops them; after
      `accept on`, Reconnect works.
- [ ] On first run and while locked, the red window button minimizes to the
      Dock. The Dock icon brings back the same window.
- [ ] With two windows, the red button minimizes only its own window.
      Reopen it and check that its SSH session and SFTP transfer continued.
- [ ] Cmd+Q and Shell++ → Quit Shell++ ask before ending sessions or transfers,
      including from an RDP tab, a dialog, the lock screen and with all windows
      minimized. Cancel keeps the sessions running. Confirm to quit every window.
- [ ] With no session or transfer running, Cmd+Q quits immediately.

## 10. New tab page and search (UI 6)

- [ ] "+" opens a tab named "New Tab" with the focus in the search field and
      the hint "Cmd+K".
- [ ] Recent connections lists the test host with its OS icon, name and the
      path "Personal / <group>"; a click connects in this tab, and so do the
      arrow keys and Return.
- [ ] Typing lists the open tabs of this window first, then hosts.
- [ ] Restore is disabled at the first launch; after quitting with session
      tabs open and starting again, Restore reopens them.
- [ ] The search palette (Cmd+K) offers the same results; Esc closes it.
- [ ] With an open session to a saved host, use Create a workspace. The
      saved name appears in Workspaces and reopens the session layout.

## 11. Known Hosts (UI 10.1)

- [ ] Known Hosts in the sidebar opens the screen; the test server is listed
      as `[127.0.0.1]:<port>` with its key type.
- [ ] A click opens the details panel: address, port, key type, SHA256
      fingerprint (monospace) with a copy button (paste into TextEdit), date
      added and the saved host with this address (a click opens it on the
      Hosts screen).
- [ ] The context menu (right click or two-finger click) offers Copy
      fingerprint and Remove; Remove asks for confirmation, and the next
      connection asks for the host key again.
- [ ] Search, the view toggle and the sort are kept after a restart.
- [ ] Import and Export are available. Use a file in `$TEST_DIR` to
      export only the test entries. Keep the system known_hosts untouched.

## 12. Local terminal (UI 2.2, 12.4)

- [ ] The Terminal button, New Local Terminal in the menu bar and
      Cmd+L each open a local terminal tab with the user's shell
      (`echo $SHELL`, zsh by default) in the home directory.
- [ ] It is a login shell: in zsh `[[ -o login ]] && echo login` prints
      `login` (in bash: `shopt -q login_shell && echo login`).
- [ ] `echo $TERM` prints `xterm-256color` and `echo $COLORTERM` prints
      `truecolor`.
- [ ] `top` and `vim` (full-screen programs) work and reflow when the window
      is resized; quitting them restores the prompt.
- [ ] Ctrl+C interrupts `sleep 30`; `exit` closes the tab; `exit 3` shows
      "Session ended with code 3".
- [ ] Commands typed in the local terminal appear in the History tab.

## 13. SSH agent and agent forwarding

- [ ] In the dedicated app shell, `ssh-add -l` reports no identities. Add
      only the test key with `ssh-add "$TEST_DIR/id_ed25519"` and its test
      passphrase. Verify that `ssh-add -l` now lists just that key.
- [ ] A host for `tester` without a saved password and without a linked key
      connects with no prompt (the key comes from the agent through
      `SSH_AUTH_SOCK`).
- [ ] With Agent Forwarding on (host panel, Show more), `agent-keys` in the
      session prints `agent keys: 1`; with it off, `agent: not forwarded`.
- [ ] Remove the test key with `ssh-add -d "$TEST_DIR/id_ed25519.pub"`.
      A new connection to the same host asks for the password.

## 14. Unlock, lock and auto-lock (UI 13.2, 13.3)

- [ ] Quit and relaunch with the same `SHELLPP_DATA_DIR` and Remember
      turned off. The unlock screen covers the window and focuses Master
      password. Unlock and Forgot password? are visible.
- [ ] A wrong password shows an error, clears the field and retains focus.
      Return with the right password unlocks.
- [ ] Lock again and choose Forgot password? With a local vault, Restore
      from sync is disabled and the dialog explains why. Start with a new
      vault opens a second confirmation. Cancel and verify that the
      original password still opens the test vault with its hosts.
- [ ] Open a second window. Lock in the app menu locks both windows.
- [ ] After unlocking, check the selected folder and host in each window.
      Previously revealed passwords must be hidden. Record which panels
      and dialogs reopen.
- [ ] Security ▸ Auto-lock defaults to Never. Select 5 minutes. Input in
      either window resets the timer. Five minutes of inactivity locks
      both windows. Restore Never after this check.

### 14.1 Lock with an open session

- [ ] In a session, run `later 5 after-lock` and lock at once: the window
      shows only the unlock screen; no session tabs and no terminal content
      are visible.
- [ ] After unlocking, the session tab is back and `after-lock` is in the
      terminal: the session kept running while locked.
- [ ] A password form that is open when the app locks is cancelled; the
      attempt shows the failure state after unlocking.
- [ ] Lock, then `drop` in the server terminal: no reconnect attempt and no
      prompt while locked; after unlocking, the reconnect resumes and
      succeeds.

## 15. Settings (UI 12.1, 13.4)

- [ ] Open Settings with `Cmd+,` and again from the app menu. Check that
      both the close button and Esc dismiss the dialog.
- [ ] Check that Account & Sync, Security, Appearance, Terminal, SFTP, Logs,
      Shortcuts, Updates and Diagnostics are reachable. On a wide window
      the navigation and content scroll independently.
- [ ] In Updates, automatic checks are on by default for a fresh profile.
      Turn them off and verify the preference survives a restart. No
      download or installation is required.
- [ ] Security ▸ Auto-lock offers Never, 5, 15, 30 and 60 minutes. A change
      applies immediately and persists after reopening Settings.
- [ ] Change master password: a wrong current password, a mismatched
      confirmation and a too short password each show an error; a valid
      change works immediately and after a restart.
- [ ] Security hides the Recovery key controls in local mode.
- [ ] The ad-hoc preview and builds without `SHELLPP_MACOS_SIGNED` hide
      "Remember on this device". Biometric unlock is absent.

### 15.1 Keychain with a signed build

Use a Developer ID build compiled with `SHELLPP_MACOS_SIGNED` and a working
macOS Keychain. Otherwise record this section as skipped.

- [ ] Turn "Remember on this device" back on after the manual unlock
      checks. The hint explains that programs running as this macOS user
      may be able to open the data.
- [ ] Keychain Access shows one item with service `shellpp` and an account
      starting with `device-key:`.
- [ ] After a restart the app unlocks without the password; Lock and
      auto-lock still ask for it.
- [ ] Turning the option off removes the Keychain item.

### 15.2 Recovery with a test sync account

Use a separate temporary profile, a disposable test account and a dedicated
test sync server. Skip this section if these are unavailable. Keep automatic
unlock off and use only generated test credentials.

- [ ] Create a local vault. In Settings ▸ Account & Sync, connect the test
      server and register an account. The registration wizard shows a key
      beginning with `RK1-`. Finish stays disabled until "I saved the
      recovery key" is checked.
- [ ] Copy the test key. If the clipboard remains unchanged, Shell++ clears
      it after about 30 seconds. Keep the key privately for the next check.
- [ ] In Settings ▸ Security, Recovery key ▸ Show asks for the master
      password and shows the same key. Reissue asks for the password and
      requires saving the replacement before confirmation.
- [ ] After a successful reissue, lock and choose Forgot password? ▸
      Restore from sync. The old key is rejected. Restore using the new key
      and a fresh password. Restart and check that only the new password
      unlocks the vault.

## 16. Files and logs

Use a disposable macOS user account with no Shell++ profile for the default
path checks. If unavailable, keep `SHELLPP_DATA_DIR` and check the isolated
profile and its `logs/` subdirectory. Mark the default paths as untested.
Use a dedicated test agent as in step 2. In the disposable account, launch
without `SHELLPP_DATA_DIR` and create a local vault with a generated password
and Remember off. In either profile, connect to the test server, run
`echo shellpp-marker` and quit.

- [ ] The data directory is `~/Library/Application Support/shellpp/` with mode
      `drwx------`; its files are `-rw-------` (`ls -la`).
- [ ] Diagnostic logs are in `~/Library/Logs/shellpp/`.
- [ ] Check the logs for the test host address, usernames, passwords,
      passphrase, keyboard-interactive codes and `shellpp-marker`. None
      should appear. Keep test credentials out of shell history and reports.
- [ ] Searching the data directory for `shellpp-marker` finds nothing.
      Command history is encrypted.
- [ ] Stop both test servers with `quit`. Quit Shell++ and exit the dedicated
      agent shell. Clean up only the temporary test directories created for
      this run. Leave any existing profiles and Keychain entries intact.
