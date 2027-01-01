# The terminal: tabs, splits, workspaces and broadcast

English | [Русский](ru/04-terminal.md)

By default, each session opens in a tab at the top, next to **Vaults** and
**SFTP**. Keyboard shortcuts below are the Windows ones (the "PC" set). A
Mac uses the "Mac" set with Cmd, where some keys differ (for example Cmd+C
and Cmd+V in the terminal, Cmd+D to split); Settings > **Shortcuts** lists
them, and you can change any of them there.

![Terminal tabs](images/terminal-tabs.png)

## Opening a session

- **From the Hosts screen**: double-click a host card, or select cards and
  press Enter (one tab per host). The card's right-click menu has **Quick
  Connect** and **Connect** > **via SSH** / **via Telnet**. Hold Alt while
  you click to open the session in a new window.
- **From the host panel**: the **Connect** button at the bottom.
- **Quick connect**: type an address in the search bar of the Hosts screen
  and press Enter: `host`, `user@host`, `user@host:port`, `host:port`, or
  even `ssh user@host -p 2222` (a single word counts as an address only
  with a dot, as an IP address, or as `localhost`). After a successful quick connect, Shell++
  offers to save the host.
- **The New tab page**: **+** in the top bar, or Ctrl+T (Ctrl+Shift+T inside
  a terminal). Its search finds hosts, open tabs and workspaces, and below
  it are your **Recent connections**. Choosing a host opens it in that tab.
- Press **Ctrl+K** (**Ctrl+Shift+K** inside a terminal) to search across
  tabs, workspaces, hosts and commands. Choosing a host opens a new tab.
  Choosing an open tab brings it to the front.
- Start the query with `>` to search only commands, or press **Ctrl+Shift+P**
  to open the command palette directly. In an SSH session to a saved host,
  try `> open sftp for current host`. Choosing a snippet shows its script
  for confirmation before it runs.

![The New tab page](images/new-tab.png)

With **Offer restore** selected, **Restore** on the New tab page reopens
the windows, tabs and splits of the previous launch once per launch.
See [Appearance and session restore](01-first-run.md#appearance-and-session-restore)
for the other restore modes.

### Local terminal, Telnet and serial

- **Local terminal**: the **Terminal** button on the Hosts screen, the app
  menu's **New Local Terminal**, or Ctrl+L (outside a terminal). It opens your
  default shell: PowerShell 7 if it is installed, otherwise Windows
  PowerShell. This version has no setting to choose another shell.
- **Telnet**: add a Telnet block to a host (host panel > **Add Telnet**),
  then use **Connect** > **via Telnet**. Telnet is not encrypted, and you
  log in interactively.
- **Serial**: app menu > **New Serial Connection**, the **Serial** button
  on the Hosts screen, or Ctrl+Alt+S (outside a terminal). Choose the port (for example COM3),
  the baud rate and the line settings; they are remembered on this device.

### Remote Desktop (RDP)

Choose **RDP** on Hosts, **New host** ▾ → **New RDP host…**, or
**New RDP Connection** in the app menu. To reuse a saved SSH host’s
address, right-click that host and choose
**Connect** > **via RDP…**. Hold Alt to open a separate window.

- If one RDP profile matches the address, Shell++ fills in the form.
  If none match, it copies just the address.
- If several match, **Choose a desktop** lists only profiles for this
  address. Click a profile or narrow the search to one result and press
  Enter. This fills in the form without connecting. **New desktop** or
  Esc opens a blank form.

#### Saved desktops

Fill in the host, port, username, optional domain and connection route.
Choose **Save to Hosts…** and give the desktop a name. You can choose a
group, add comma-separated tags and mark it as a favorite.

- After you sign in with a password you typed, choose **Save** to remember
  it on this device or **Update** to replace a different saved password.
  Saving a new desktop also adds its profile to **Hosts**. Choose **Not now**
  or press Esc to keep working without saving. The prompt closes after two
  minutes. It stays off when **Allow TLS without NLA** is selected.
- You can also enter the password before saving the profile and select
  **Remember password on this device**.
  Double-click or press Enter in **Hosts** to start a connection with the
  saved account. Without a saved password, the same action opens the form.
  The certificate check applies in both cases.
- Press **F2** or **Alt+Enter** to edit the profile without connecting.
  Clear the password checkbox and save to forget it. A change to the host,
  port, user, domain or SSH route also clears the old password on save.
  **Allow TLS without NLA** always requires manual password entry.
- The desktop appears in **Hosts** with a monitor icon.
  Click it to see the account and route. Search for `protocol:rdp` to see only desktops.
  To narrow the results, add `is:favorite` or a tag such as `tag:office`.
  If several profiles share an address, choose the one you want from the results.
- Open **Saved desktops** and search by profile name, address, username,
  domain or SSH gateway address. Click a result to load it. In this list,
  Enter loads the first match. Check the details before connecting.
- To update a profile, load it, change the fields, choose **Edit profile**
  and click **Save**. Choose **New desktop** in the list to start fresh.
- To remove a profile, right-click it in **Hosts** and choose **Remove**,
  or click **Delete** and then **Delete profile** in **Saved desktops**.
  Saved certificate trust is managed separately.

With **Hosts and groups, including RDP** enabled in [Account & Sync](06-sync.md),
Shell++ syncs each profile's name, address, port, username, domain, SSH
route, group and tags, including favorites. Deleting a profile also removes
it from other devices when they sync. Existing profiles migrate on unlock.
Enter your password and verify the certificate on each new device.
Passwords, certificate trust and clipboard permissions stay local.
Vault export excludes RDP profiles and credentials. Loading a profile clears
the password and resets clipboard sharing and **Allow TLS without NLA**.
If a saved SSH gateway is missing or its address or port changed, select
it again. Shell++ stops the connection until you choose a valid route.

#### Connect

1. Enter a DNS name or IP address that matches the server certificate. Set
   the port separately (default 3389). Enter the username and password.
   Use the **Domain** field or enter `DOMAIN\user`, once.
2. Under **Connection**, keep **Direct connection** or search for a saved
   SSH host by name or address. For example, to reach `pc.office.lan` via
   `bastion`, enter `pc.office.lan` as the RDP server and select `bastion`
   here. The SSH host must allow TCP forwarding and be able to resolve and
   reach the RDP server. Shell++ opens a dedicated channel without listening
   on a local port. An SSH failure stops the connection.
3. Leave **Allow TLS without NLA** off unless your administrator confirms
   the server needs it. Shell++ uses CredSSP with NTLM for NLA. Servers
   that require Kerberos are unsupported. Compatibility mode allows the
   server to receive the password over TLS without NLA. TLS is required
   in both modes.
4. If you want to copy and paste text, enable **Share clipboard text**.
   Click **Connect**. For a tunnel, complete any SSH host-key and sign-in
   prompts first. The RDP account and server certificate are separate.
5. Shell++ checks the RDP certificate before sending RDP credentials.
   A certificate trusted by the system needs no confirmation unless it
   conflicts with a saved fingerprint. Shell++ clears the password field
   on each attempt. A saved password never appears in the field.

#### Verify the RDP certificate

Shell++ may ask you to verify the server certificate if the issuer is unknown
or the chain ends at a private root your device doesn't trust. You may also
see this prompt for a standalone Windows server's self-issued certificate
without a Subject Alternative Name (SAN). On macOS the prompt can also
appear for a self-signed certificate with a lifetime longer than macOS
allows. Its validity dates must still include today.

Compare the **entire SHA-256 fingerprint of the server certificate** with
the one shown in a trusted server console or provided by the administrator
over an independent, trusted channel. Approving the server certificate
leaves the system's trusted roots unchanged.

- **Cancel** if the fingerprints differ or you cannot verify the certificate.
- **Connect once** accepts a verified certificate for this connection only.
- **Trust and remember** saves the verified fingerprint for this RDP address,
  port and route. Direct access and each SSH gateway have separate entries.
  On the same route, a matching certificate needs no further confirmation.

**On Windows**, open a trusted console for the server, such as your hosting
provider's console. Run this read-only PowerShell command on the server.

```powershell
Get-ChildItem 'Cert:\LocalMachine\Remote Desktop' | ForEach-Object {
    $_.Subject
    [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($_.RawData)).Replace('-', ':')
}
```

Check which certificate the RDP listener uses. If several appear or you
are unsure, ask the administrator. Compare every pair of hex digits,
ignoring line breaks. The usual Windows SHA-1 thumbprint is a different
value. Never use an unverified RDP session to obtain the reference hash.

**If a remembered certificate changes**, Shell++ blocks sign-in. Confirm
the replacement and its full SHA-256 fingerprint with the administrator.
Then open **Settings** → **Security** → **Trusted RDP servers**, find the
matching address, port and route, and click **Forget** → **Confirm removal**.
Reconnect and check the new fingerprint if prompted.

**If the address does not match the SAN**, use the DNS name listed in the
certificate and confirm that the SSH gateway can resolve it. Otherwise ask
the administrator to reissue the certificate with the correct name or IP.
An invalid date, the wrong certificate purpose or a system rejection can
also block sign-in. Changing the account domain or disabling NLA will not
fix a certificate error.

#### Use the desktop

Click the desktop to send input to it. Press **Ctrl+Alt+Home** to return
keyboard control to Shell++. The toolbar can send **Ctrl+Alt+Del** or
disconnect. Locking Shell++ or closing the tab disconnects the session.

After unlock, restored RDP tabs always wait for **Connect**, even with
**Reconnect automatically** and a saved password. Shell++ uses the latest
details of each saved profile and skips deleted profiles and unsaved forms.
The tab order and profile IDs stay on this device. They are excluded from
named workspaces, export and sync. **Do not save** clears the last tab
layout and keeps your saved profiles.

**Resolution** defaults to **Fit to tab**. To keep a fixed size, select a
resolution before connecting or click the current resolution on the toolbar.
Servers that support RDP Display Control can resize the desktop while you
work. On other servers Shell++ scales the image to fit and preserves its
proportions. Reconnect in the same tab to request the selected resolution.

Click **Full screen** on the toolbar to hide the tabs and use the whole
display. To leave full screen, click the button at the top centre or press
**Ctrl+Alt+Home**. The shortcut also returns keyboard control to Shell++.

**Auto-reconnect** is off by default. After signing in with a saved password,
use the circular arrows on the toolbar to allow up to three retries after
network loss, with delays of 3, 6 and 12 seconds. Choose **Cancel** to stop.
Disconnecting or locking Shell++ cancels any retry. Sign-in and certificate
errors require your attention.

**Clipboard sharing** is off by default. With the remote desktop focused,
use **Ctrl+C** or **Ctrl+X** to copy remote text to this computer and
**Ctrl+V** to paste local text remotely. On Mac you can also use **Cmd**.
**Send text** offers the current local text to the remote clipboard
without pressing Paste. Only send text you trust the remote computer to
read. Connecting does not upload existing clipboard contents.

To copy images, enable **Share clipboard text**, then **Also share images**
before connecting. Use **Ctrl+C** on a remote image and **Ctrl+V** to paste
a local image into the remote desktop. On Mac you can also use **Cmd**.
Local PNG, JPEG, WebP and BMP images are accepted up to 16 MiB, 2,097,152
pixels and 4096 pixels per side. The remote desktop receives an opaque
bitmap. When an image is accompanied by text, Shell++ uses the text.

#### Copy files through RDP

Before connecting, enable **Share clipboard text** and **Also share files**.
The RDP server must allow file redirection through the clipboard.

- **To the remote desktop** — copy files in your file manager, focus the
  remote folder and press **Ctrl+V** (**Cmd+V** on Mac). Check the destination
  and selection before choosing **Paste files**. If your clipboard does not
  expose files to Shell++, use **Paste files…** on the session toolbar.
  On Linux, if Shell++ cannot verify the clipboard format, it may ask
  before pasting text. Cancel if you meant to send files.
- **From the remote desktop** — select files there and press **Ctrl+C**.
  Choose a local folder and select **Save files**. Existing files are kept.
  Select **Also copy saved files to my clipboard** to paste those files into
  another local folder afterwards.

Each operation accepts up to 16 regular files totalling 16 MiB. Only file
names and contents are transferred. Choose a local folder on a file system
that supports hard links. Use SFTP for folders or larger transfers.

Both sides must support RDP clipboard redirection. Plain text is limited
to 256 KiB (UTF-8). Switching away cancels a pending paste. If the clipboard
times out, reconnect to enable it again. Content already received can
remain on the other computer.

### Connecting, host keys and passwords

While connecting, the tab shows the steps (resolving, connecting, checking
the host key, authenticating, opening the session) and a **Cancel** button.
If it fails, you see the reason with **Retry**.

The first time you connect to a server, Shell++ shows its host key
fingerprint:

- **Accept and save**: trust the key and remember it (Known Hosts);
- **Connect once**: trust it for this connection only;
- **Cancel**.

If the saved key of a server has changed, Shell++ stops with "The host key
has changed". This can mean the server was reinstalled, or that someone is
intercepting the connection: check with the server's administrator before
you choose **Replace saved key**. A revoked key never connects.

![First connection to a server](images/terminal-tofu.png)

Password, passphrase and keyboard-interactive prompts appear over the tab
that asks. You can tick **Save the password in the encrypted storage** (for
saved hosts) or **Save the passphrase in the encrypted storage**; for key
files from `~/.ssh` you can choose **Remember until Shell++ locks or exits**
instead. Nothing is saved unless you tick it.

### When a connection drops

The output stays on screen, dimmed, with **Connection lost** and the
reason. With **Autoreconnect** on (the default, Settings > **Terminal**),
Shell++ tries again after 1, 2, 4, 8, 16 and 32 seconds, then every minute;
**Reconnect now** and **Cancel** are there meanwhile. A session that ends
with exit code 0 closes its tab; another exit code shows "Session ended
with code N" with **Reconnect**.

## Tabs

- Hold **Ctrl** after **Ctrl+Tab** to see a list of nearby tabs.
  Release **Ctrl** to hide it. Hover over a session tab to check its
  connection state and pane layout. The preview omits terminal output.
- **Ctrl+Tab** switches to the next tab and **Ctrl+Shift+Tab** to the previous
  one. Both wrap around and include Vaults and SFTP. Alt+→ and Alt+← still
  work. Ctrl+1 opens Vaults, Ctrl+2 opens SFTP and Ctrl+3 to Ctrl+9 select sessions.
- Middle-click a session tab or click × to close the whole tab.
  **Ctrl+Shift+W** closes the active pane and closes the tab with its last pane.
- The dot on a tab shows its state: amber while connecting, green when
  connected, red when the connection dropped.

Right-click a tab for its menu:

![The tab menu](images/tab-menu.png)

- **Duplicate** opens another session to the same host (or the same shell)
  in a new tab; **Duplicate in a New Window** does it in a new window.
- **Rename** gives the tab a name of your own. Enter saves, Esc cancels; an
  empty name goes back to the host's name.
- **Split Horizontally** and **Split Vertically** (below).
- **Broadcast Input** (below).
- **Close** closes the tab with all its panes.

A message icon indicates new output in a background tab. Select the tab
to clear it. **Pin tab** moves a tab to the front and protects it from
bulk closing. **Mark in amber** adds a colored line. **Reopen closed tab**
opens fresh sessions using the most recently closed layout. Each window
keeps up to ten layouts while it is open. Running processes and scrollback
cannot be recovered this way.

Open the arrow menu beside **+** and choose **Vertical session tabs** to
show tabs down the left side of a session. Shell++ remembers this choice
for the window. Narrow windows and the **Vaults** and **SFTP** screens
keep tabs at the top. **Group tabs by color** sorts the tabs once, keeping
pinned tabs first and preserving the order within each color.

## Splits

Split a tab into panes to see several sessions at once:

- Ctrl+Shift+D: a new pane to the right;
- Ctrl+Shift+E: a new pane below;
- or the tab menu's **Split Vertically** / **Split Horizontally**.

The new pane asks which host to open. Its first row is the host of the pane
you split, then come your recent connections; type to search. Enter
connects, Esc closes the new pane again.

![A tab with four panes](images/terminal-splits.png)

- Move between panes with a click or Ctrl+Alt+←/→/↑/↓. The active pane has
  an accent line along its top.
- Drag the line between two panes to resize them.
- Ctrl+Shift+W closes the active pane; the tab closes with its last pane.
- A tab holds up to 16 panes.

Right-click the tab and choose **Maximize active pane** to focus on one
pane. **Show all panes** restores the layout. **Swap with next pane** moves
the active session without reconnecting. **Equalize panes** centers each
divider. In the command palette, **Focus next pane** cycles through the
panes even while one is maximized. Starting broadcast shows all panes.

## Workspaces

A workspace is a saved set of tabs and splits that you open in one go.

- **Save the current window**: on the New tab page, click **Create a
  workspace** and give it a name. Tabs of saved hosts and local terminals
  are kept, with their splits and names. A tab with a quick-connect session
  is left out, and so are serial sessions.
- **Add hosts to a workspace**: on the Hosts screen, right-click hosts >
  **Add to Workspace** > a workspace (or **New Workspace**). Each host
  becomes a tab of its own.
- **Open**: the **Workspaces** block of the New tab page, or search for the
  workspace with Ctrl+K. Its tabs open in the current window and connect.
- **Rename or remove**: the pencil and × next to the workspace's button.
  Removing offers **Undo** for a few seconds; it never touches your hosts.

If hosts of a workspace no longer exist, the workspace shows "N hosts not
found", and opening it skips them.

## Broadcast input

Broadcast input sends what you type to several sessions at once, for
example to run the same command on a few servers.

- **Ctrl+Shift+B** turns it on for the panes of the current tab.
- The tab menu's **Broadcast Input** lets you tick several tabs: what you
  type in a connected pane of a ticked tab goes to the connected panes of
  all of them. It needs at least two connected panes.

![Broadcast input across tabs](images/broadcast-marks.png)

While it is on, broadcasting tabs show an amber tower icon, and the panes
that receive your input have an amber border. Pasting several lines always
asks first and says how many other panes get them. Input is not mirrored
while a pane waits for a password. Ctrl+Shift+B again, or **Stop Broadcast
Input** in the tab menu, turns it off.

## The terminal sidebar

The **Terminal sidebar** button in the top bar (on session tabs) opens a
panel next to the terminal with four pages:

- **Tools**: search in the output and the scrollback (Ctrl+Shift+F opens
  it). Enter and Shift+Enter go to the next and previous match. Here, and
  in Settings > **Terminal**, **Autocomplete (beta)** can be set to
  **This host's history**: while you type, the rest of a command you ran
  on this host before appears dimmed after the cursor, and Tab or →
  accepts it. It works in shells that mark their prompt (bash 5.1 and
  later, zsh, fish) on saved hosts, never at a password prompt or in
  full-screen programs, and never suggests commands that look like
  secrets.
- **Snippets**: click a snippet to insert it without running it, or use
  its run button to insert it and press Enter. Variables such as
  `{{name}}` are asked first ([Snippets](05-sftp-forwarding-snippets.md#snippets)).
- **History**: the commands you ran on this host (saved hosts only). Click
  one to insert it. **Clear history** and the delete button on each row
  remove commands. Turn the history off in Settings > **Terminal** >
  **Record command history**.
- **Appearance**: the terminal themes and the **Font** page (family, text
  size, line spacing). A theme picked here applies to this session and is
  saved for the host. Select **As in settings** in the host's terminal theme
  list to use the application default again.

![The Snippets page of the terminal sidebar](images/sidebar-snippets.png)

In Ctrl+Shift+F, try `case:Error` for exact case, `word:failed` for a whole
word or `re:HTTP [45][0-9]{2}` for a regular expression. These modes skip
logical lines over about 64 KiB. Use `literal:re:test` to find the text
`re:test`. Before confirming a multiline paste, check the destination
names. If the broadcast group changes, paste again after checking the group.

## Copy, paste and the mouse

- Ctrl+Shift+C copies, Ctrl+Shift+V pastes, Ctrl+Shift+A selects all.
- Drag to select; double-click selects a word, triple-click a line.
- **Right-click pastes by default.** With **Copy on select** on (Settings >
  **Terminal**), a selection is copied as soon as you release the mouse.
- Pasting text with a line break asks first ("Paste several lines?", or
  "Paste and run?" for one line that ends with a line break) and shows
  what will be pasted, so a command is not run by accident.
- When a full-screen program such as `htop` or `mc` uses the mouse, hold
  Shift to select or paste.
- The scrollback keeps 10,000 lines. Shift+PageUp and Shift+PageDown scroll
  a page; Shift+Home and Shift+End jump to the top and bottom.

### Links, actions and session information

Hover over an HTTP or HTTPS link to see its destination. Ctrl+click shows
the actual address and asks before opening it in the browser. For an OSC 8
hyperlink this can differ from the displayed label. Use **Copy link** in
the menu to copy the destination. Other schemes, embedded credentials and
ambiguous addresses are rejected.

Ctrl+right-click opens the terminal menu. Enable **Right-click opens menu**
there to replace the default paste action. Hold Shift as well when a
full-screen program captures the mouse. The menu includes search, copy,
paste, select all, clear screen and clear scrollback. Clearing changes
only the local display. **Save output** exports the current buffer in
plain text to a new file, which can include passwords or other sensitive
output. Choose the destination carefully.

The menu can also duplicate or split the active session, reconnect after a
drop, open SFTP for a saved SSH host and open terminal settings.
**Session information** shows a snapshot of the connection and the totals
for terminal data in both directions. These counters exclude secret input
and transport overhead. The app does not probe saved hosts.

After interruption, open **Show session recovery…** from the command
palette or use the recovery button in the window bar. Select a row to go
to an SSH session that reconnected or still needs input, or to open an
SFTP transfer queue.

**Command alerts (OSC 133)** is off by default. On shells that already
emit OSC 133 start (`C`) and completion (`D;number`) markers, the option
shows an in-app alert for commands lasting at least ten seconds. It gives
the duration and exit code without the command text. A pause in output
never triggers an alert. The markers come from terminal output and a
remote program can imitate them.

### From the terminal to an SFTP folder

1. Connect to a saved SSH host and change directory, for example with `cd /var/log`.
2. Press **Ctrl+Shift+P** or Ctrl+right-click and choose **Open folder in SFTP**. A new tab opens the active pane's folder on the right. **Open SFTP** still uses your usual start folder.
3. If you see **Set up SFTP folders…**, the shell hasn't reported its folder yet. For Bash 5.1 or later, choose **Copy Bash script**, review [the script](../../scripts/shellpp-osc7.bash) and paste it at the remote Bash prompt with broadcast input off. It lasts until you exit Bash. To make it permanent, add it to the remote `~/.bashrc`.

Shell++ uses the last path received via OSC 7. Any terminal program can report a path. Check it before editing files. The SFTP connection always goes to the saved host. A nested SSH session, container or tmux may show another filesystem or hide directory reports. If the folder is unavailable, **Alt+Home** opens the SFTP home. After reconnecting, wait for a new prompt. Subsequent `cd` commands leave existing SFTP tabs alone.

### Rejoin tmux after an interruption

On a saved SSH host, choose **Open tmux in new tab…** from the menu or palette. Enter a name such as `build-1`. The host needs tmux installed. Shell++ joins the named session or creates one, leaving the original tab open. The host's startup snippet is skipped.

Enable **Autoreconnect** for automatic retries after a connection drops. To detach manually with the default tmux bindings, press **Ctrl+B**, then **D**. Duplicating the tab opens a separate SSH shell.

### Rejoin tmux after restarting Shell++

1. Use **Open tmux in new tab…**. Shell++ remembers the host and session name for each pane, including panes in a split tab. It does not track `tmux` commands typed into an ordinary shell.
2. Choose **Settings → Appearance → Workspace after unlock → Reconnect automatically**. Leave the tabs open when quitting Shell++. The first unlock on the next launch restores the panes and attaches to their sessions. This setting applies to saved terminal tabs. With **Offer restore**, use **Restore** on the New tab page. With **Layout only**, start the tab manually.
3. To reopen the same set of tabs on demand, save a workspace containing these panes. Check the host and tmux name in its preview, then choose **Connect**. Save older workspaces again with tmux tabs to include their names.

Restore requires the exact session name on the saved host. If the session has ended, Shell++ leaves it closed. Use the menu to start a new one. If you rename a session in tmux, open it under the new name and update the workspace. The last launch snapshot stays on this device. Session names in named workspaces travel with them during sync and export.

### Protect input and inspect the connection

- **Lock terminal input** keeps selection, copy and search available. It blocks typing, pastes, snippets and history insertion. Locking a broadcast participant stops the broadcast. The lock survives reconnects. Choose **Unlock** above the terminal to resume input. This guard applies to one pane. Permissions, previously submitted commands, other panes and SFTP are unaffected.
- **Session information** shows stage timings for the latest SSH attempt. They include time spent answering prompts and combine repeated stages across jump hosts. The failure screen shows the last stage reached.
- The palette also offers **Search host command history** and **Open Linux monitor**. **Ctrl+Shift+M** toggles the monitor. To edit an SFTP file, press **F4**, then **Ctrl+S** and **Save with backup** to keep the previous version.

## Settings > Terminal

The main options: **Autoreconnect**, **Record command history**, **Copy on
select**, **Bell sound**, **Keyword highlighting** (errors, warnings,
addresses and your own regular expressions in color), the terminal type
(`xterm-256color` by default), the font, the default terminal theme and the
**Keepalive** interval (30 seconds by default; 0 turns it off).

**Zoom**: View > **Zoom In** / **Zoom Out** / **Actual Size** in the app
menu, or Ctrl+=, Ctrl+- and Ctrl+0 outside a terminal, scales the whole
interface from 80 % to 200 %. The terminal's own text size is set apart, in
the font settings.

**Flags on Windows** are shown as two letters (🇺🇦 as `UA`): Windows has no
flag glyphs, and Windows Terminal shows them the same way. This is a known
limitation (`docs/compatibility.md`).

## Keyboard shortcuts

Search Settings > **Shortcuts** by action name or keys such as `Ctrl+Tab`.
The **Conflicts** filter lists actions that share keys. Each row names
the other actions using those keys. Click an action's keys and
press new ones (with Ctrl, Alt or an F-key); × leaves an action without
keys; **Reset all** goes back to the defaults. While a terminal has the
focus, keys without Shift (such as Ctrl+L or Ctrl+K) go to the program in
the terminal.

| Action | Keys (Windows) |
|---|---|
| New tab | Ctrl+T, Ctrl+Shift+T |
| Search tabs, workspaces, hosts and commands | Ctrl+K, Ctrl+Shift+K |
| Command palette | Ctrl+Shift+P |
| Close tab or pane | Ctrl+Shift+W |
| Rename the session tab | Ctrl+Shift+R |
| Open another session to the same target (except serial ports) | Ctrl+Shift+N |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab, Alt+→ / Alt+← |
| Vaults, SFTP, tabs 3–9 | Ctrl+1, Ctrl+2, Ctrl+3–9 |
| New local terminal | Ctrl+L |
| New serial connection | Ctrl+Alt+S |
| Lock Shell++ | Ctrl+Shift+L |
| Search keyboard shortcuts outside the terminal | Ctrl+/ |
| Settings | Ctrl+, |
| Zoom in / out / actual size | Ctrl+= / Ctrl+- / Ctrl+0 |
| Copy / paste / select all | Ctrl+Shift+C / Ctrl+Shift+V / Ctrl+Shift+A |
| Split right / down | Ctrl+Shift+D / Ctrl+Shift+E |
| Move to the pane left / right / above / below | Ctrl+Alt+← / → / ↑ / ↓ |
| Search in the terminal | Ctrl+Shift+F |
| Broadcast input on or off | Ctrl+Shift+B |
