# Releases

How a Shell++ release is built, signed and published, and how anyone can
check a download (run 8, D170). The workflow is
[`.github/workflows/release.yml`](../.github/workflows/release.yml).

## What a release holds

A tag `v<version>` (for example `v0.2.0`, or `v0.2.0-rc.1` for a
pre-release) builds, in a **draft** release:

| File | What it is |
|---|---|
| `shellpp-<version>-windows-x64-setup.exe` | NSIS installer for the current Windows user, available from 1.0.0-rc.5. Installs the same `shellpp.exe` as the portable ZIP, `LICENSE` and `THIRD_PARTY_NOTICES.md`. |
| `shellpp-<version>-windows-x64.zip` | the portable app for Windows (`scripts/package-windows.ps1`, default features; FIDO2 keys sign through Windows' WebAuthn): `shellpp.exe`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, `README-portable.txt` |
| `shellpp.pdb` | the symbols of that `shellpp.exe`, for crash reports |
| `shellpp-<version>-macos-arm64.zip` | the Apple Silicon preview, `Shell++.app`, signed ad hoc and checked on a macOS runner. No Developer ID signature or Apple notarization. Available from 1.0.0-rc.5. |
| `shellpp-<version>-linux-x64.tar.gz` | the app for Linux, x86-64, glibc 2.35 or later (`scripts/package-linux.sh` in the Ubuntu 22.04 image of `tests/linux/package.Dockerfile`, default features: without `fido2-hid`, D173, D225): one folder `shellpp-<version>-linux-x64/` with `shellpp`, `shellpp.desktop`, `shellpp.png`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, `README-linux.txt` |
| `shellpp-server-<version>-docker-image.tar.gz` | the sync server image (`server/Dockerfile`), tagged `shellpp-server:<version>` and `shellpp-server:latest`, with the server's license and notices in `/usr/share/doc/shellpp-server/`; `docker load -i` it |
| `shellpp-server-<version>-linux-x64.tar.gz` | the same server as a static Linux binary (taken from the image; `scripts/package-server.sh`), with `LICENSE`, `README.md`, `README.ru.md`, `THIRD_PARTY_NOTICES.md`, `install.py` and `deploy/`. The Compose installer in the archive requires the matching Docker image and `--image shellpp-server:<version>`. |
| `latest.json` | the update manifest the app reads (D97): `version`, `url` of the release page, `published`, and every file with its SHA-256 and size |
| `SHA256SUMS` | the SHA-256 of every file above |
| `<file>.minisig` | the minisign signature of each file above, `SHA256SUMS` and `latest.json` included |

The draft's notes are the version's section of [`CHANGELOG.md`](../CHANGELOG.md)
(its heading `## [<version>]`, `scripts/release-notes.sh`), followed by the
list of files and how to check them; a version without a section stops the
workflow at its first job.

Nothing is published by the workflow: the owner checks the draft and
publishes it. GitHub adds the source archives of the tag, which the
server's license (AGPL-3.0) asks for.

The release builds without a build cache, from the tag alone. Both Windows
downloads have separate minisign signatures. The installer and `shellpp.exe`
have no Authenticode signatures, so SmartScreen may warn during installation
or at first launch.

The Linux package is built in a pinned Ubuntu 22.04 image so it runs on
Ubuntu 22.04 and later and Debian 12 and later
(`scripts/package-linux.sh` refuses an executable that needs a newer glibc).

### A dry run

`scripts\release-dry-run.ps1` builds the Windows, Linux and server files
locally from a clean checkout of a commit (default `HEAD`), **without signing
or publishing**. It needs Docker, network access and NSIS (`makensis.exe`
on `PATH`).

The Windows installer, portable ZIP, symbols, Linux package, server image,
server archive, `latest.json` and `SHA256SUMS` go in
`target\release-dry-run\dist`. The script also extracts the release notes
from the changelog into `notes.md`. It checks the versions, public key,
notes, file names in the table above and archive contents. It keeps build
folders between runs. Use `-Fresh` to empty them.

On Apple Silicon, run `bash scripts/package-macos.sh --smoke` to build,
unpack, verify and launch the app with a disposable profile. The release
job includes the resulting ZIP in the signed manifest and checksums.
Android has a [separate signing process](mobile/release.md).

```
powershell -ExecutionPolicy Bypass -File scripts\release-dry-run.ps1
```

## The signing key

The release files are signed with [minisign](https://jedisct1.github.io/minisign/)
(ISC license), an Ed25519 signature tool. The key pair belongs to the
owner; the workflow only ever sees the secret half through GitHub secrets,
and the repository holds only the public half.

### Making the key (once, by the owner)

On a computer you trust, with minisign installed (`brew install minisign`,
`apt install minisign`, or on Windows the release binary from
<https://github.com/jedisct1/minisign/releases>):

```
minisign -G -p shellpp-release.pub -s shellpp-release.key
```

minisign asks for a password that encrypts the secret key. Then:

1. **Public half.** Replace the whole content of
   [`release/minisign.pub`](../release/minisign.pub) with the two lines of
   `shellpp-release.pub` (the `untrusted comment:` line first, as minisign
   reads it) and commit it. The app builds this file in: it
   checks `latest.json` with it (below), and the release workflow refuses
   to run without it.
2. **Secret half.** In the repository's GitHub settings, Environments,
   create the environment `release` (give it a required reviewer, yourself,
   so that no workflow reads the key without your approval), and add two
   environment secrets:
   - `MINISIGN_SECRET_KEY`: the whole content of `shellpp-release.key`;
   - `MINISIGN_PASSWORD`: its password.
3. Keep `shellpp-release.key` and its password offline (a password manager
   and an encrypted backup), never in the repository. Delete any other
   copy.

### If the key is lost or leaks

The public key is in every installed app, so a new key reaches users only
with a new app version, and older versions then report every update as
"not signed with the Shell++ release key" until the user updates by hand.

- Make a new key as above, replace `release/minisign.pub` and both
  secrets, and release a new version; say in its notes that it changes the
  key and that older versions have to be updated by hand.
- If the old secret key leaked, also delete the old secrets at once and
  remove releases that may have been signed by someone else.

## Making a release

1. Set the same version in `Cargo.toml` (`[workspace.package] version`) and
   `server/Cargo.toml` (`[package] version`), update both lock files
   (`cargo update -w` and `cargo update -w --manifest-path server/Cargo.toml`),
   and write the version's section in `CHANGELOG.md` (`## [<version>]`).
2. Let the change pass the main criterion of `CLAUDE.md`, the dry run
   (`scripts\release-dry-run.ps1`) and CI, and merge it into `main`.
3. Tag the commit and push the tag (the owner only):

   ```
   git tag -a v0.2.0 -m "Shell++ 0.2.0"
   git push origin v0.2.0
   ```

4. The **Release** workflow checks that the tag matches both versions,
   `release/minisign.pub` holds a key and `CHANGELOG.md` has the version's
   notes. It builds the Windows installer and portable ZIP, the macOS and
   Linux packages and the server. It writes `latest.json` and `SHA256SUMS`
   and waits for approval of the `release` environment. It then signs every
   file, verifies every signature with `release/minisign.pub` and creates
   the draft release.
5. Check the draft: download the files and check them as below, read the
   notes, then **Publish release**. A tag with a `-` (for example
   `v0.2.0-rc.1`) makes a pre-release.

Once published (and not a pre-release), the release is GitHub's "latest",
and `https://github.com/proxyboy228/shellpp/releases/latest/download/latest.json`
with its `latest.json.minisig` is what the app's update check reads.

A failed run leaves no release. A run that failed after the draft was
created (or one to repeat) needs the draft deleted first.

## How the app checks for updates

The update check (Help > **Check for Updates**, Settings > **Updates**; D97)
downloads `latest.json` and `latest.json.minisig` from the same place (the
address set in Settings with `.minisig` added), and shows an update only
when:

- the signature is a minisign signature (the prehashed kind minisign makes
  by default) of exactly that `latest.json`, made with the key of
  `release/minisign.pub` built into the app, its trusted comment included;
- the trusted comment is the workflow's for this manifest,
  `shellpp <version> latest.json` with the manifest's own version, so the
  signature of another file of a release (or a manifest signed by hand
  with minisign's default comment) does not count;
- and the manifest's `version` is newer than the app's by semver, and not
  a pre-release when the app is a stable version (D225): a stable build is
  never offered a release candidate, whatever source it reads; a release
  candidate is offered a newer one or the release.

When the latest release changes between requests, the client retries a
mismatched signature once. A missing manifest (HTTP 404) and an unavailable
source are reported separately.

### Installing from the desktop app (after RC6)

Stable builds use GitHub's latest stable release. RC builds check the 20
most recent public releases for the highest desktop stable or RC version.
The index only selects a tag. Both the signature and the version in the
signed manifest at that tag must agree before the app offers an update.
A custom HTTPS source must point to a manifest file. Place the archives and
their signatures alongside it. Use a public address without credentials
because preferences can be exported.

1. Choose **View update** in the notification or **Settings → Updates →
   Check Now**. Starting with RC9, desktop builds check by default after unlock
   and daily while open. A saved opt-out stays in effect. Checking only
   retrieves release information and verifies the signed manifest.
2. Select **Download update**. Shell++ checks the signed manifest again for
   the chosen version, fetches the matching archive and its minisign
   signature, and verifies its size, SHA-256, signature and trusted comment.
   It stages the result in a private folder beside the application.
3. Save your work and finish transfers in every window. Choose **Install
   and restart** to close the sessions and restart with the same profile.
   Active SFTP transfers block the restart. Cancelling discards the staged
   update. If spawning the updated program fails, the updater attempts to
   put the previous version back.

Both Windows distributions use the same executable from the portable ZIP.
The per-user installer registration is updated only for the registered
copy. Linux replaces the executable, and macOS replaces the complete
Apple Silicon app bundle after checking its code signature. Use a writable
local installation with the original file name and standard user rights.
For a system-managed installation, use its regular installation method.
RC6 and earlier builds still require one manual upgrade.

## Checking a download

Download the package and its matching `<file>.minisig` into the same
folder. Put the repository's [`release/minisign.pub`](../release/minisign.pub)
there as well. Run the minisign command for the file you chose.

For the Windows installer in 1.0.0-rc.10, run

```
minisign -V -p minisign.pub -m shellpp-1.0.0-rc.10-windows-x64-setup.exe
```

For the portable Windows ZIP, run

```
minisign -V -p minisign.pub -m shellpp-1.0.0-rc.10-windows-x64.zip
```

Look for `Signature and comment signature verified` and check that the
trusted comment names the expected version and file. To compare the file's
SHA-256 with `SHA256SUMS`, use `Get-FileHash <file>` in PowerShell or
`sha256sum -c SHA256SUMS --ignore-missing` on Linux.

## Going public

The owner's steps, in this order, to publish the repository and release
1.0.0-rc.1 (D225). The repository becomes public with its whole history;
run 17 checked it (nothing private to remove, no rewrite).

1. **A rewritten history, if one was prepared** (D225, item 2): replace the
   history first, before anything else is public, with a new repository on
   GitHub (or delete the old one and create it again), not a force push:
   GitHub keeps the objects a force push leaves behind reachable by their
   hash. Then push the rewritten history to `devserver` too and clone it
   afresh.
2. **The signing key.** `release/minisign.pub` holds the owner's public key
   since run 17. If it ever has no key: make one ("Making the key" above),
   commit `release/minisign.pub`, run `scripts\verify.ps1` on that commit,
   and push `main`. The secret half and its password stay offline.
3. **Check before the push:** run `scripts\verify.ps1` on the commit of
   `main` once more (it scans the history of every ref), then push only
   `main` (D225, item 18): `wip/run9-archive`, the run branches and local
   tags stay local.
4. **Clean up GitHub while it is still private:** delete the old workflow
   runs and their artifacts (Actions, each workflow, "Delete workflow run";
   or `gh run list --limit 500 --json databaseId --jq '.[].databaseId'`
   and `gh run delete <id>` for each), and check that no issue, pull
   request, release, wiki page or other branch holds anything private:
   everything there becomes public with the repository.
5. **Make the repository public:** Settings, General, "Change repository
   visibility".
6. **Turn on GitHub Actions** (Settings, Actions, General) and let CI run
   on `main`; public repositories get the standard runners free (D210).
7. **Turn on private vulnerability reporting** (Settings, Code security),
   which `SECURITY.md` points to.
8. **The environment `release`** (Settings, Environments): the owner as its
   required reviewer and the secrets `MINISIGN_SECRET_KEY` and
   `MINISIGN_PASSWORD` ("The signing key", step 2).
9. **Rules** (Settings, Rules, Rulesets): for `main`, block force pushes
   and deletion only, with no required pull request or status check, so a
   fast-forward push of a run's result still works; for tags `v*`, restrict
   creation, update and deletion to the owner (a bypass for the repository
   admin), since a tag starts the release workflow and its secrets.
10. **Tag** `v1.0.0-rc.1` on `main` ("Making a release", step 3) and approve
    the environment `release` when the workflow waits for it.
11. **Check the draft** ("Making a release", step 5): download the files,
    check them as in "Checking a download", read the notes, and publish it.
    The tag has a `-`, so it is a pre-release: it is not GitHub's "latest",
    and no installed app is offered it (D225, item 11).

## From a release candidate to 1.0.0

Release 1.0.0 follows the latest verified candidate after testing on the
owner's own installation (D225, item 15; ROADMAP 2.3, "Not obtained"):

1. Install the server of the verified candidate at home as `server/README.md` says
   (your own domain behind Caddy with Let's Encrypt, D204) and connect two
   devices: register on one, sign in on the other, edit on both, look at a
   conflict copy, show the recovery key, back the server up and restore it.
2. What the check finds goes into a fix and, if needed, another release
   candidate with a new tag.
3. Then version `1.0.0` in a commit of its own ("Making a release", steps
   1 to 5), with its section `## [1.0.0]` in `CHANGELOG.md`. It is not a
   pre-release, so it becomes GitHub's "latest", and the builds of the
   release candidates are offered it.

### Local Windows installer

Install the Windows SDK with `fxc.exe` to compile the DirectX shaders.
With NSIS (`makensis.exe`) on `PATH`, run

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -Installer
```

The script packages a single build of `shellpp.exe` into both the portable
ZIP and the installer in `target\package`. Without `-Installer` it skips the
NSIS step. Only the release workflow adds minisign signatures.

Use `-NoBuild` only with an existing `dist` build. The script rejects a
GPUI renderer that imports `D3DCompileFromFile` because it looks up shader
sources in the build machine's Cargo registry before opening the window.
The `--print-data-dir` probe exits before graphics initialization.

The [NSIS installer](../release/windows-installer.nsi) installs Shell++
for the current user in `%LOCALAPPDATA%\Programs\Shell++` by default.
It adds a Start menu shortcut and registers Shell++ under **Installed apps**
in Windows Settings. Close Shell++ before updating or uninstalling it.
Uninstalling keeps the vault and other application data.

## Public download check

Publish the draft produced by the tag workflow. Creating a second release
for the same tag can leave the downloadable files in the original draft.
The build checks every file and its signature before creating the draft.
After publication, **Public release files** downloads the assets anonymously
and verifies signatures, checksums and the version. Starting with 1.0.0-rc.5,
the check covers nine files and nine signatures, including the Windows
installer and macOS package. Run the workflow manually with a tag to recheck
an existing release.

If an empty release already exists, first compare its tag and commit with
the draft. Download the draft by its release ID and verify every signature,
checksum and the manifest version. With owner approval, attach the verified
files to the existing public release by its ID. Recheck anonymous downloads
before retiring any draft. Keep the tag and installed clients' update URLs
unchanged.
