# Shell++

English | [Русский](README.ru.md)

Shell++ is an SSH and RDP client for Windows, Linux and Apple Silicon Macs. Manage hosts, open terminals and remote desktops in tabs, and transfer files over SFTP. Your vault works locally without an account. For end-to-end encrypted sync, you can run your own [sync server](server/README.md).

## Download Shell++ 1.0.0-rc.10

| Platform | Download | Notes |
|---|---|---|
| Windows x64 | [Installer (.exe)](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-1.0.0-rc.10-windows-x64-setup.exe) | Installs for your Windows account and adds a Start menu shortcut. |
| Windows x64 | [Portable ZIP](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-1.0.0-rc.10-windows-x64.zip) | Extract and run `shellpp.exe`. Both packages use the same vault by default. |
| Linux x64 | [Desktop (.tar.gz)](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-1.0.0-rc.10-linux-x64.tar.gz) | glibc 2.35 or later, X11 or Wayland |
| macOS | [Preview (.zip)](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-1.0.0-rc.10-macos-arm64.zip) | Apple Silicon only. No Apple notarization. |
| Sync server | [Docker image](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-server-1.0.0-rc.10-docker-image.tar.gz) · [Linux x64 binary](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/shellpp-server-1.0.0-rc.10-linux-x64.tar.gz) | Optional for desktop users |

[Release notes and signatures](https://github.com/proxyboy228/shellpp/releases/tag/v1.0.0-rc.10) · [SHA256SUMS](https://github.com/proxyboy228/shellpp/releases/download/v1.0.0-rc.10/SHA256SUMS) · [Verify a download](docs/release.md#checking-a-download) · [Installation](#installing)

**Upgrading from RC7, RC8 or RC9?** Open [Settings → Updates](#updates) and choose **Check Now**. On RC6 or earlier, download RC10 above and install it manually.

## What's new in RC10

- **Verify the server at high zoom.** You can compare the full SSH host key or RDP certificate fingerprint even in a small window. SFTP temporarily gives the trust prompt the full width of a narrow tab.
- **Check the export format before saving.** The export button now says **Export unencrypted…** when you turn off password protection for JSON.
- **Navigate small windows.** Scrolling inside a picker keeps the surrounding dialog in place. When comparing conflicting changes, you can scroll through the fields without losing the choice buttons.
- **Dependency updates.** Updated the SSH and RDP dependency trees. Server images build from the checked-in lockfile with pinned base images.

[RC7](https://github.com/proxyboy228/shellpp/releases/tag/v1.0.0-rc.7) introduced signed in-app updates on Windows, Linux and Apple Silicon Macs.

## SSH and RDP in one host list

In **Hosts**, choose **RDP** to connect directly or through a saved SSH host. Choose **Save to Hosts…** to set a name, group, tags and favorite status. Search for `protocol:rdp is:favorite` to see your favorite desktops. Double-click to open a profile or press **F2** to edit it without connecting.

Enable **Remember password on this device** when saving a profile for double-click sign-in. [Profile sync](docs/guide/04-terminal.md#saved-desktops) follows the **Hosts and groups, including RDP** setting. Each device keeps its own passwords, [certificate trust](docs/guide/04-terminal.md#verify-the-rdp-certificate) and clipboard permissions.

| Dark theme | Light theme |
|---|---|
| ![SSH and RDP cards in Hosts, dark theme](docs/assets/screens/rdp-hosts-dark.png) | ![Saved RDP profile with an SSH gateway, light theme](docs/assets/screens/rdp-profile-light.png) |
| ![A terminal, dark theme](docs/assets/screens/terminal-dark.png) | ![The keychain, light theme](docs/assets/screens/keychain-light.png) |

The screenshots use fictional hosts and accounts on a test network.

## Principles

1. **Local-first.** The app works fully offline, without an account or a server. Sync is optional.
2. **No license checks. No telemetry.** There are no license or subscription checks, trials, tiers, telemetry or remote feature disabling. You can turn off [release checks](#updates).
3. **Your data always stays readable and exportable.** If your access to a shared vault is revoked, your account is deleted, you sign out or the server is unreachable, your local copy remains available and exportable. Revoking access only stops future sync. It never wipes or locks data you have already received.
4. **Open export formats.** You can export at any time to JSON (documented schema, plain or encrypted), `~/.ssh/config`, OpenSSH-format keys and `known_hosts`.
5. **Zero-knowledge sync.** The sync server stores only encrypted blobs and sync metadata. Encryption keys never leave the client in plaintext.

## Status

The [RC10 release](https://github.com/proxyboy228/shellpp/releases/tag/v1.0.0-rc.10) includes the desktop apps and the sync server. Desktop features include

- hosts and groups with tags, search and quick connect (`ssh user@host`), and Recently deleted;
- a keychain: SSH keys (generated or imported), identities, FIDO2 security keys on Windows, a built-in SSH agent, agent forwarding and Known Hosts;
- an SSH terminal with tabs, split panes, workspaces and broadcast input, a local terminal, Telnet and serial connections, highlighting rules, autocomplete from the host's history (off by default), connection logs and session recordings;
- terminal colors that follow the interface palette by default, with a choice of fixed themes for the app or a single host.
- SFTP with two panels, a transfer queue, folder comparison and image previews.
- [RDP in a desktop tab](docs/guide/04-terminal.md#remote-desktop-rdp) with saved profiles, per-route certificate verification and optional clipboard sharing for text, images and files.
- port forwarding (local, remote and dynamic), jump hosts and proxies;
- snippets and scripts on many hosts, and optional script generation through an OpenAI-compatible API or a local model you set up yourself (off by default; a description goes only to the address you set);
- import from `~/.ssh/config`, `known_hosts`, PuTTY sessions, Termix JSON, CSV and Shell++ JSON. Export to JSON (plain or encrypted), `~/.ssh/config`, OpenSSH keys and `known_hosts`.
- sync of your personal vault between devices through your own server ([server/README.md](server/README.md)): end-to-end encrypted, with conflict copies, a recovery key and optional TOTP;
- [signed desktop updates](#updates) with a separate confirmation before restart.

Not in 1.0:

- team vaults, roles and sharing (after 1.0, [docs/ROADMAP.md](docs/ROADMAP.md));
- Mosh (after the first version of the Android app);
- the archive of a previous account: signing in on a device whose vault belongs to another account is refused, and the app says what to do instead;
- FIDO2 security keys on Linux (see Known limitations);
- changing the account's email, and publishing the SSH ID again;
- SSH host certificates: `@cert-authority` lines of `known_hosts` are skipped.

**macOS** is available as an Apple Silicon preview. See the [Mac checklist](docs/testing/macos-checklist.md) for known limitations and manual checks.

**Linux** is checked in containers, not yet on a real desktop: the build and every test, and the packaged app on a clean Ubuntu 22.04 under a virtual display with Mesa's OpenGL (first run, the device key in the Secret Service, lock and unlock, SSH and SFTP to OpenSSH; the same connections in both themes with a test build on demo data; Mesa's software Vulkan driver shows only a black screen there, so these checks run on OpenGL; `scripts\verify-linux-desktop.ps1`). If something does not work on yours, please [open an issue](https://github.com/proxyboy228/shellpp/issues).

The [Android candidate](docs/mobile/README.md) is prepared separately and requires the owner's APK signature before distribution.

**Data compatibility.** Version 1.0.0 will open data created in 1.0.0-rc.1. If the database schema is newer than the app supports, Shell++ leaves the database unchanged and asks you to update.

## Installing

Each [release](https://github.com/proxyboy228/shellpp/releases) includes `SHA256SUMS` and a separate minisign signature for every file. [Check the signature](docs/release.md#checking-a-download) before running the installer or unpacking an archive.

### macOS on Apple Silicon

Verify `shellpp-<version>-macos-arm64.zip`, extract it and move `Shell++.app` to Applications.
The preview uses an ad-hoc app signature. It has no Developer ID signature
or Apple notarization. macOS may block the first launch. Keep your vault
password handy because the preview cannot remember the device key in Keychain.

### Windows

Choose either Windows x64 download. Both contain the same `shellpp.exe`. [Verify the minisign signature](docs/release.md#checking-a-download) of the file you choose. SmartScreen may warn because the installer and the app have no Authenticode signatures.

- **Installer** — Run `shellpp-<version>-windows-x64-setup.exe` to install Shell++ for your Windows account and add a Start menu shortcut. Uninstall it through **Settings → Apps → Installed apps**. Your vault and other data stay in place.
- **Portable ZIP** — Extract `shellpp-<version>-windows-x64.zip` to a folder of your choice and run `shellpp.exe`. To remove the app, close it and delete the extracted files.

Both use the same default data locations on Windows ([storage format](docs/storage-format.md), section 2).

- `%LOCALAPPDATA%\shellpp\`: the encrypted database `shellpp.db`, session recordings in `recordings\`, database backups before upgrades in `backups\`;
- `%LOCALAPPDATA%\shellpp\logs\`: diagnostic logs (no secrets, addresses, user names or terminal text);
- `%LOCALAPPDATA%\shellpp\tmp\`: files opened from SFTP while they are open;
- the Windows Credential Manager: the device key, only while "Remember on this device" is on, and the API keys of script generation, if you saved any (entries named `shellpp`).

To keep the data next to the portable app, set `SHELLPP_DATA_DIR` as shown in `README-portable.txt` in the ZIP. Back up that data before deleting the folder.

To erase local data as well, turn off **Remember on this device**, close Shell++, remove any remaining `shellpp` entries in Credential Manager and delete the data folder. This affects both versions if they share that folder.

### Linux

`shellpp-<version>-linux-x64.tar.gz` holds the program `shellpp`, `shellpp.desktop`, the icon `shellpp.png`, `LICENSE`, `THIRD_PARTY_NOTICES.md` and `README-linux.txt`.

What it needs:

- x86-64 with glibc 2.35 or later: Ubuntu 22.04 or later, Debian 12 or later, or another distribution of that age;
- an X11 or Wayland session, a Vulkan driver or OpenGL through EGL (Mesa has both; `libegl1` on Debian and Ubuntu), and the libraries `libxkbcommon`, `libxkbcommon-x11`, `libxcb`, `libX11-xcb`, `libwayland-client`, `fontconfig` and `freetype`, which desktop distributions already have;
- for "Remember on this device" and saved API keys: a Secret Service provider (GNOME Keyring, KWallet, KeePassXC). Without one the app works, and asks for the master password at every start.

Install for your user:

```sh
version=1.0.0-rc.10
tar -xzf "shellpp-$version-linux-x64.tar.gz"
cd "shellpp-$version-linux-x64"
install -Dm755 shellpp ~/.local/bin/shellpp
install -Dm644 shellpp.desktop ~/.local/share/applications/shellpp.desktop
install -Dm644 shellpp.png ~/.local/share/icons/hicolor/128x128/apps/shellpp.png
```

`~/.local/bin` has to be on your `PATH` for the menu entry to start it. The data lives in `${XDG_DATA_HOME:-~/.local/share}/shellpp/`, the logs in `${XDG_STATE_HOME:-~/.local/state}/shellpp/logs/`, temporary SFTP files in `${XDG_CACHE_HOME:-~/.cache}/shellpp/tmp/`. The device key ("Remember on this device") and saved API keys sit in the Secret Service under the service `shellpp`. To uninstall, turn "Remember on this device" off (or delete those entries), then delete the three installed files and those folders.

### The sync server

The server is optional: the app works without it. A release has it as a Docker image (`shellpp-server-<version>-docker-image.tar.gz`, `docker load -i` it) and as a static Linux binary (`shellpp-server-<version>-linux-x64.tar.gz`). [server/README.md](server/README.md) shows how to install it at home with Docker Compose ([server/deploy/](server/deploy/)), how to reach it from outside (your own domain with Caddy and Let's Encrypt, Cloudflare Tunnel, or only over a VPN), and how to back it up and restore it.

### Updates

Starting with RC9, desktop builds check for updates once a day after unlock, including while Shell++ stays open. The default source is GitHub. You can turn this off in **Settings → Updates**. A saved opt-out stays in effect. RC builds also find newer release candidates. Stable builds stay on stable releases.

When a newer version is available, choose **View update** in the notification or use the update button in the title bar. Download and installation each need a click.

To [update Shell++](docs/release.md#installing-from-the-desktop-app-after-rc6) from RC7 onwards, go to **Settings → Updates → Check Now**, then **Download update**. After verification, save your work, finish any SFTP transfers and choose **Install and restart**. Restarting closes every window and disconnects active sessions. Run Shell++ as a standard user from a writable local folder. If a system administrator manages the installation, use the same installation method to upgrade.

## Building from source

Install the Rust toolchain pinned in `rust-toolchain.toml` with `rustup toolchain install 1.99.1`. Inside the repository, `cargo` uses it automatically. On Windows, install the Windows SDK with `fxc.exe` to embed the DirectX shaders in the app. On Linux, install the development packages GPUI links (listed in `tests/linux/Dockerfile`).

Normal development build, with your permanent profile:

```sh
cargo run -p shellpp-desktop
```

The permanent profile is the data directory from [docs/storage-format.md](docs/storage-format.md), section 2.1:

- Windows: `%LOCALAPPDATA%\shellpp\`
- macOS: `~/Library/Application Support/shellpp/`
- Linux: `${XDG_DATA_HOME:-~/.local/share}/shellpp/`

Test data in a temporary folder (300 hosts, 5 groups, some hosts with tags and colors):

```sh
cargo run -p shellpp-desktop --features dev-tools -- --demo
```

- It creates a new folder `shellpp-demo-<random>` in the system temporary directory, on Windows `%TEMP%\shellpp-demo-<random>\`, and prints its path to the console.
- It unlocks the demo data automatically and deletes the folder when the app exits.
- It never touches the permanent profile.

To use another data folder, set the `SHELLPP_DATA_DIR` environment variable, for example in PowerShell:

```powershell
$env:SHELLPP_DATA_DIR = "D:\shellpp-data"; cargo run -p shellpp-desktop
```

The variable stays set until the PowerShell session ends; `Remove-Item Env:SHELLPP_DATA_DIR` returns to the permanent profile.

To build both Windows packages, put NSIS (`makensis.exe`) on your `PATH` and run `scripts\package-windows.ps1 -Installer`. Without `-Installer`, the script skips the installer. See also the packaging scripts for [Linux](scripts/package-linux.sh) and [Apple Silicon Macs](scripts/package-macos.sh) and the [release guide](docs/release.md).

## Known limitations

- **RDP profiles.** Vault exports exclude RDP profiles and passwords. To sync profiles, update both computers and enable host sync on each. Enter your password and verify the certificate on each new device.
- **RDP file transfers.** The server must allow clipboard file redirection. Each transfer supports up to 16 regular files totalling 16 MiB. Saving requires a local file system that supports hard links. Use SFTP for folders or larger transfers.
- **SFTP comparison.** Only the current folder in each panel is compared. Files with the same name and size can have different contents. The one-way copy skips subfolders, links and existing names.
- **Windows:** the executable is not code-signed (D7), so SmartScreen may warn once. Flags (regional indicator emoji) are drawn as two letters: Windows has no flag glyphs (D210). In the local panel of SFTP, renaming a file to the same name in another case (`readme` to `README`) is refused as "already there" (D224).
- **Linux:** checked in containers, not yet on a real desktop. FIDO2 security keys do not sign on Linux in 1.0: the release is built without the USB HID support that nobody could check with a real key yet (D173). Without a Secret Service provider there is no "Remember on this device" (D5).
- **Terminal:** an emoji with the emoji presentation selector (VS16) takes two cells, so a program that counts it as one can put the cursor one column off; the cells after an emoji sequence stay blank (D92, D206). More in [docs/compatibility.md](docs/compatibility.md).
- **SFTP:** a file or folder name on the server that is not valid UTF-8 is shown with the replacement character `�` (U+FFFD) and cannot be opened, renamed or downloaded; a folder transfer leaves it out and lists it at the end. The SFTP library decodes names that way (D45, D50).
- **Port forwarding rules, scripts on many hosts and "Export to host"** connect without a tab: until their dialogs exist, they reach only hosts whose key is already in Known Hosts and log in with saved credentials, the agent or key files only (D61).
- **Dates** are shown in the ISO format (`2026-10-21 18:04`) in the local time zone; the system's date format is not used (D210).
- **Sync:** one personal vault per account; team vaults come after 1.0. The known limits of the server (sign-in limits counted in memory, the size of a push answer) are in [docs/ROADMAP.md](docs/ROADMAP.md), section 2.2, and [docs/security.md](docs/security.md), section 17.

The D-numbers are entries of [docs/decisions.md](docs/decisions.md).

## Documentation

- [docs/guide/](docs/guide/README.md): the user guide.
- [CHANGELOG.md](CHANGELOG.md): what each release holds.
- [docs/release.md](docs/release.md): how releases are built, signed and checked.
- [SPEC.md](SPEC.md): product specification, covering scope, principles, data model, security and sync.
- [docs/ui-behavior-spec.md](docs/ui-behavior-spec.md): how screens, controls and user flows behave.
- [docs/design-system.md](docs/design-system.md): visual language, design tokens and components.

The specifications were originally written in Russian. The Russian originals are in [docs/ru/](docs/ru/):
[SPEC.md](docs/ru/SPEC.md), [ui-behavior-spec.md](docs/ru/ui-behavior-spec.md), [design-system.md](docs/ru/design-system.md).

Design documents:

- [docs/decisions.md](docs/decisions.md): the decisions taken during development, numbered.
- [docs/architecture.md](docs/architecture.md): components, process model and dependency policy.
- [docs/data-model.md](docs/data-model.md): entities, fields and sync behavior.
- [docs/storage-format.md](docs/storage-format.md): on-disk format, encryption envelope and export formats.
- [docs/data-format.md](docs/data-format.md): the on-disk format version 1 as implemented now.
- [docs/sync-protocol.md](docs/sync-protocol.md): the end-to-end encrypted sync protocol.
- [docs/security.md](docs/security.md): threat model and security controls.
- [docs/ROADMAP.md](docs/ROADMAP.md): the state of the project and what comes next.

## Stack

- Desktop app: [GPUI Kit](https://crates.io/crates/gpui-kit), a native Rust UI without a webview.
- Terminal: alacritty_terminal with our own GPUI element.
- Remote Desktop uses IronRDP and rustls.
- SSH and SFTP: russh (with two patches in `third_party/russh`) and russh-sftp; keys through ssh-key.
- Local storage: SQLite with record-level encryption (XChaCha20-Poly1305, keys from Argon2id), the device key in the OS keychain.
- Sync: HTTPS with rustls; the server in Rust (axum) with SQLite or PostgreSQL, shipped as a Docker image and a static binary.
- Android (in progress): Kotlin screens over the same Rust core through JNI.

## Clean-room statement

Shell++ is an independent implementation written from its own specifications. It is not affiliated with, endorsed by, or derived from any commercial product. It contains no code, assets, binaries, network protocols, storage formats or UI texts of any proprietary client.

Contributions must follow the same rules. See [Clean-room rules](CONTRIBUTING.md#clean-room-rules) in CONTRIBUTING.md.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening an issue or a pull request. All participants are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

Do not report security vulnerabilities in public issues. Report them privately as described in [SECURITY.md](SECURITY.md).

## License

Shell++ uses two licenses:

- The sync server in [`server/`](server/) is licensed under the
  [GNU Affero General Public License v3.0 only](server/LICENSE)
  (`AGPL-3.0-only`). Anyone who runs a modified server for others must
  publish their changes.
- Everything else, including the desktop app and the shared crates, is
  licensed under the [Apache License 2.0](LICENSE) (`Apache-2.0`).

Third-party components are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and, for the server, in
[server/THIRD_PARTY_NOTICES.md](server/THIRD_PARTY_NOTICES.md).
