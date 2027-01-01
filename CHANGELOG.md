# Changelog

What each release of Shell++ holds. The desktop app and the sync server
share one version. Each section below is the text of its release's notes:
the release workflow takes the section whose heading names the tag's
version (`docs/release.md`). The Android app has versions of its own
([docs/mobile/](docs/mobile/README.md)).

## [1.0.0-rc.10]

### Security and trust

- Updated russh to 0.67.1, ssh-key to 0.7.1 and heapless to 0.9.4.
  The RDP smart-card dependency now uses the same fixed heapless version.
- SSH host keys and RDP certificate fingerprints are easier to compare at
  high zoom. On small screens you can scroll through the trust details.
- The plain JSON export now explicitly warns that the file is unencrypted
  and requires confirmation. Encrypted export remains the default.

### Desktop

- Terminal colors now follow the interface palette by default, including
  custom colors and light or dark mode. Manually selected themes stay fixed.
  Choose **Auto** in **Settings → Terminal** to follow the interface again.
- On macOS, the red window button minimizes to the Dock and keeps sessions
  running. **⌘Q** quits Shell++ and asks first about active sessions and transfers.
- Scrolling inside a picker or dialog keeps the surrounding view in place.
- At high zoom, active session names and RDP connection options remain
  accessible. The sync conflict dialog keeps its choices visible while
  you scroll through the comparison.

### Sync server

- Server images build with the checked-in dependency lockfile. Deployment
  images are pinned by digest. See [the server guide](server/README.md)
  for instructions on updating pinned images.

## [1.0.0-rc.9]

### Automatic update notifications

- Shell++ on Windows, Linux and Apple Silicon Macs now checks for updates
  by default. It checks after unlock when due and once a day while the app
  stays open. If you previously turned off automatic checks, they stay off.
- By default, Shell++ checks GitHub and verifies the signed release
  manifest. Only a version newer than the running app triggers a notification.
  RC builds also find newer release candidates.
- Choose **View update** in the notification or use the update button in
  the title bar. The package downloads only when you choose **Download
  update**. Save your work before choosing **Install and restart**.
- You can turn off automatic checks in **Settings → Updates** and still
  check manually.

### Linux

- Updated zbus to 5.19.3 for [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html).

On RC7 or RC8, choose **Settings → Updates → Check Now**. On RC6 or earlier,
download and install RC9 manually. The [Apple Silicon ZIP](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.9/shellpp-1.0.0-rc.9-macos-arm64.zip)
is signed ad hoc and has no Apple notarization.

## [1.0.0-rc.8]

### Remote Desktop

- After a successful RDP sign-in with a manually entered password, Shell++
  offers to **Save** it on this device or **Update** the saved password.
  Saving a new desktop also adds its profile to **Hosts**. Only the profile
  can sync. Choose **Not now** or press Esc to continue without saving.
  This prompt is disabled when **Allow TLS without NLA** is selected.
- On macOS, Shell++ can now show the fingerprint of a self-signed RDP
  certificate whose lifetime exceeds the macOS limit. The certificate must
  still be within its validity dates. Verify the entire SHA-256 fingerprint
  with your administrator before accepting it. **Trust and remember** saves
  the fingerprint separately from the password.

On RC7, open **Settings → Updates → Check Now**. On RC6 or earlier, download
the app manually. The [Apple Silicon ZIP](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.8/shellpp-1.0.0-rc.8-macos-arm64.zip)
is signed ad hoc and has no Apple notarization.

## [1.0.0-rc.7]

**Upgrading from RC6 or earlier?** Download and install RC7 manually once.
For Windows x64, choose the [per-user installer](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.7/shellpp-1.0.0-rc.7-windows-x64-setup.exe)
or the [portable ZIP](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.7/shellpp-1.0.0-rc.7-windows-x64.zip).

### Update Shell++ from the desktop app

- Open **Settings → Updates → Check Now** to find future releases on Windows
  x64, Linux x64 and macOS on Apple Silicon. RC builds also find newer
  release candidates. The optional daily startup check only notifies you.
- Select **Download update** to see progress or cancel. Shell++ verifies
  the signed manifest and package, including the file size and SHA-256.
- Save your work and finish SFTP transfers in all windows, then choose
  **Install and restart**. Restarting disconnects sessions. If the new
  process cannot start, Shell++ attempts to restore the previous version.

Use a writable local installation and standard user rights.
[Read the update guide](https://github.com/proxyboy228/shellpp/blob/v1.0.0-rc.7/docs/release.md#installing-from-the-desktop-app-after-rc6).

### RDP and Linux fixes

- On macOS, if an RDP certificate chain ends at an untrusted private root,
  Shell++ can now show the server's SHA-256 fingerprint before sign-in.
  Verify it with the administrator before choosing **Connect once** or
  **Trust and remember**.
- Updated the Linux Secret Service backend and desktop integrations to
  zbus 5.19.2 and zvariant 5.15.2 to address
  [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html),
  [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html)
  and [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html).

The macOS preview is signed ad hoc without Apple notarization. This release
also includes the sync server as a Docker image and a Linux x64 archive.
Android has its own release process.

## [1.0.0-rc.6]

- Sync [RDP profiles](https://github.com/proxyboy228/shellpp/blob/v1.0.0-rc.6/docs/guide/04-terminal.md#remote-desktop-rdp)
  across devices with **Hosts and groups, including RDP**. Existing profiles
  migrate automatically. Review edits made on two devices in Conflicts.
  Remembered RDP passwords, certificate trust and clipboard permissions stay
  on each device. Vault exports still exclude RDP profiles.
- [Copy files in either direction](https://github.com/proxyboy228/shellpp/blob/v1.0.0-rc.6/docs/guide/04-terminal.md#copy-files-through-rdp)
  via the RDP clipboard. Enable **Share clipboard text** and **Also share files**
  before connecting. Confirm each upload and choose where to save incoming
  files. Each transfer can contain up to 16 regular files totalling 16 MiB.
  Images have a separate permission.
- Use full screen, adjust RDP resolution and opt in to reconnecting after
  a network interruption. Save a password on this device to connect by
  double-clicking a host. Restored tabs wait for you to connect.
- Compare folders in SFTP, preview images and retry failed transfers.
- Choose a colour scheme for the whole app, edit your own colours and
  transfer themes and preferences between devices. The terminal palette
  remains independent. Settings adapt to smaller windows and show the
  current interface scale with a reset to 100%.
- Windows builds embed the graphics shaders needed at startup. Choose
  the per-user installer or the portable ZIP. Both contain the same app.
- Update `rustix` to 1.1.6 for [RUSTSEC-2026-0486](https://rustsec.org/advisories/RUSTSEC-2026-0486.html)
  in the desktop and sync server workspaces.

The macOS preview runs on Apple Silicon and is signed ad hoc without Apple
notarization. The Android app is versioned and distributed separately.

## [1.0.0-rc.5]

- Open [Remote Desktop](https://github.com/proxyboy228/shellpp/blob/v1.0.0-rc.5/docs/guide/04-terminal.md#remote-desktop-rdp) in a
  tab, directly or through a saved SSH host. The SSH host resolves the
  destination. RDP uses TLS and requires NLA by default.
- Save RDP profiles alongside SSH hosts. Search for `protocol:rdp` to see
  desktops, then double-click a card to open that account and route.
  **Connect** → **via RDP…** on an SSH host fills in the form if one profile
  matches the address and asks you to choose if several match. Enter the
  RDP password each time.
- Verify the full SHA-256 fingerprint of an unfamiliar RDP certificate,
  including a standalone Windows server's certificate without a SAN.
  Choose **Connect once** or **Trust and remember** for this address, port
  and route. If a remembered certificate changes, sign-in stops. Review
  saved fingerprints in **Settings** → **Security**.
- RDP profiles and remembered fingerprints are encrypted on this device
  and excluded from sync and export.
- RDP tabs can now present up to 60 frame updates per second when the server
  and network can supply them.
- Opt in to copying and pasting text between Shell++ and an RDP desktop.
  The local clipboard stays private until you paste or click **Send text**.
- Choose the Windows x64 installer (`-setup.exe`) or the portable ZIP.
  Both contain the same `shellpp.exe` and have separate minisign signatures.
  The installer adds Shell++ to the Start menu for your Windows account.
  The installer and app have no Authenticode signatures.
- Try the Apple Silicon build on macOS. This preview uses an ad-hoc app
  signature and has no Apple notarization. Verify the archive before opening.
  Saving the device key in Keychain is disabled in this build.
- Use native macOS keyboard shortcuts consistently at startup and after
  changing the shortcut preset.

Android is being prepared separately. This release contains desktop apps and
the sync server.

## [1.0.0-rc.4]

- Open a named tmux session from the SSH menu and rejoin it after a disconnect, restart or workspace restore. Choose **Reconnect automatically** to rejoin after unlocking Shell++. Save older workspaces again with the tmux tabs open. Restore leaves sessions that have ended closed.
- Open the terminal's reported folder in SFTP, with optional Bash integration. Lock input in an SSH pane, inspect connection stage timings and open host history or the Linux monitor from the command palette.
- Select filtered results across seven desktop lists with Ctrl+A, extend a range with Shift, or toggle individual rows. Review the selected records before deleting. Undo a recent removal with Ctrl+Z while its notification is visible.
- Drag a selection rectangle in Hosts. Open the context menu with Shift+F10, copy a list of addresses or SSH commands, and add or remove favorites in bulk. Opening more than ten connections asks for confirmation.
- Press F2 to rename, Ctrl+D to duplicate a host, snippet or forwarding rule, and Ctrl+/ to look up shortcuts. Text fields and terminals keep their editing keys.
- Switch tabs with Ctrl+Tab or Ctrl+Shift+Tab. Hold Ctrl to see the tab list. Rename a session with Ctrl+Shift+R or duplicate it with Ctrl+Shift+N.
- Review a filtered selection in Recently deleted before restoring it. If the records change during confirmation, review the new selection first.
- Set up a new sync server with the Compose installer and check services, recent backups and local metrics with `python3 status.py`. The server now limits concurrent pushes, request body read time and the database queue.

## [1.0.0-rc.3]

- Switch between vertical and horizontal session tabs. Middle-click a session tab to close it. Host lists now distinguish column headers, rows and quick actions on hover.
- Save and restore workspaces. Review connections before opening them and recheck host settings when reconnecting.
- Open the Linux resource monitor with Ctrl+Shift+M. Inspect CPU, memory, network and disk activity. Port forwards now show active connections and traffic.
- Browse multiple SFTP folders, search recursively, pause and reorder transfers, and inspect large remote files in read-only pages. The editor adds line navigation, syntax highlighting and regular expression search.
- Preview expanded snippets, validate parameters and copy a diagnostic summary without account data or host addresses.
- Android source changes include workspace selection and Linux monitoring. Android builds are distributed separately.

- See a new output indicator on background terminal tabs.
- Pin or mark a tab, move live terminal tabs between windows, reopen a closed layout, close other terminals with confirmation, maximize one pane, swap panes and reset their sizes. On Windows, drag terminals between windows or drag a tab out to detach it.
- Search terminal output with `case:`, `word:` and `re:`. Use `literal:` to search for a prefix itself. Inspect HTTP and HTTPS links, save terminal output as plain text, or enable long-command alerts for shells that emit OSC 133 markers. Multiline broadcast paste lists the destinations and cancels if they change.
- Combine host filters such as `group:prod user:deploy port:22 tag:web`. Save a filter on the device or in the personal vault, preview bulk edits, and compare duplicate hosts before merging. Vault filters sync and export with other host data. Older clients cannot display vault filters and skip them when importing JSON.
- Use Ctrl+Shift+P to find commands and settings. Choose the theme, language, zoom, list density and session restore mode. **Offer restore** remains the default. **Layout only** restores tabs without starting SSH connections or local shells.
- Review interrupted SSH sessions and see which have reconnected or still need input. Open the corresponding SFTP queues from the recovery summary.
- Use SFTP path entry, folder bookmarks, linked browsing, batch rename and a remote text editor. Prioritize transfers and retry failed jobs together. Eligible file and folder transfers between the computer and one SFTP server can be recovered for seven days, including after an app restart. Continuing checks the source file and the copied bytes. Folder recovery asks before merging and skips identical files.
- Duplicate snippets as drafts, filter results, copy output, stop queued work and retry failed targets with confirmation.
- **Android:** search terminal scrollback, jump to the latest output, customize two key rows when space allows, and combine host filters. See which SSH sessions recovered or need input after returning to the app or changing networks. Android 13 and later offer System, English and Russian language settings. Version reporting uses the Android app version.
- **Distribution:** check that the signed desktop and server assets are present before creating a draft, then verify anonymous downloads after publication. Build a local amd64 Debian package from the Linux archive.

## [1.0.0-rc.2]

- **Desktop:** import SSH hosts from a Termix JSON export, with a preview
  and duplicate detection. The import copies connection details, folders,
  tags, notes, SSH passwords and shared private keys when included in the export.
- **Sync server:** stop at malformed forwarded address fields when
  resolving client addresses behind a trusted proxy for rate limits.
  Apply the pull byte limit before loading encrypted records into memory.
- **Dependencies:** update bundled SQLite for RUSTSEC-2026-0459 and replace the
  yanked async-executor release.
- **Windows packaging:** an optional NSIS setup build for local testing
  installs per user and adds a Start menu shortcut.

## [1.0.0-rc.1]

The release candidate of Shell++ 1.0: the first release, for Windows and
Linux. It becomes 1.0.0 once it has been checked on a real installation
with a sync server and two devices.

### Desktop app

- **Hosts and groups:** cards and a list, tags, colors, search, quick
  connect by typing `ssh user@host`, sorting, multi-select, Recently deleted
  (90 days).
- **Keychain:** SSH keys generated in the app or imported (OpenSSH and PuTTY
  formats, certificates), identities, FIDO2 security keys on Windows
  (signing and creating keys through the system's authenticator), a
  built-in SSH agent, agent forwarding (off by default per host) and Known
  Hosts with the host key dialogs.
- **Terminal:** SSH sessions, a local terminal, Telnet and serial
  connections; tabs, split panes, workspaces and broadcast input; jump
  hosts and SOCKS or HTTP proxies; highlighting rules; autocomplete from the
  host's history (off by default); connection logs and encrypted session
  recordings; command history with a secret filter.
- **SFTP:** a local and a remote panel, a transfer queue, folder transfers,
  opening a remote file in a local program.
- **Port forwarding:** local, remote and dynamic (SOCKS) rules, started by
  hand, with a session to their host, or after unlock.
- **Snippets:** saved commands, scripts on many hosts at once, and optional
  script generation through an OpenAI-compatible API or a local model that
  you set up (off by default).
- **Import and export:** import from `~/.ssh/config`, `known_hosts`, PuTTY
  sessions, CSV and Shell++ JSON; export to JSON (plain or encrypted with a
  password), `~/.ssh/config`, OpenSSH keys and `known_hosts`.
- **Security:** everything stored is encrypted with a key that your master
  password or recovery key opens (Argon2id, XChaCha20-Poly1305);
  auto-lock; "Remember on this device" keeps the device key in the OS
  keychain; secrets never reach the logs.
- **Settings:** the interface follows the system's light or dark mode;
  interface scale, terminal themes and fonts, shortcuts that can be
  changed.
- **Updates:** Help > Check for Updates shows a new release only when its
  manifest is signed with the release key built into the app, and opens its
  page; nothing is downloaded or installed. A release candidate is never
  offered to a stable version, and a release candidate sees no update until
  1.0.0 is published.

### Sync

- Optional sync of the personal vault between devices through a server you
  host yourself; end-to-end encrypted, the server sees only encrypted
  records and sync metadata.
- Registration and sign-in with a merge of what the device already has,
  conflict copies instead of lost edits, Recently deleted across devices, a
  recovery key shown at registration and reissued on demand, password
  changes and "Lost or stolen" device revocation, optional TOTP.
- Certificates: the system's roots, or for one server a pinned certificate
  or a CA you add.

### Sync server

- Rust (axum) with SQLite or PostgreSQL; invite-only registration by
  default; sign-in limits; a Docker image and a static Linux binary.
- Docker Compose deployment with an encrypted backup and a rotation that
  keeps good backups; three ways of access: your own domain with Caddy and
  Let's Encrypt, Cloudflare Tunnel, or only over a VPN
  (`server/README.md`).

### Known limitations

- No macOS build, no team vaults, no Mosh; the archive of a previous
  account, changing the account's email, publishing the SSH ID again and
  SSH host certificates (`@cert-authority`) come later.
- No theme choice in Settings yet: the interface follows the system.
- Linux is checked in containers, not yet on a real desktop; FIDO2 security
  keys do not sign on Linux in this release.
- The rest is in the README, "Known limitations", and in
  `docs/security.md`, section 17.
