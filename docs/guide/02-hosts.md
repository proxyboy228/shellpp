# Hosts, groups and tags

English | [Русский](ru/02-hosts.md)

The **Hosts** screen (the **Vaults** tab, Ctrl+1) lists the servers you
connect to, organized in groups. Click a host to open its panel on the
right; double-click it to connect.

![The Hosts screen](images/root.png)

## Adding a host

1. Click **New host** in the action bar. The host panel opens.
2. Enter the **Address**: an IP address or a host name.
3. Optionally fill in the rest:
   - **Label**: the name on the card (the address when empty);
   - **Parent Group**, **Tags**, **Color** and **Notes**;
   - **SSH**: **Port** (22 by default), **Username** and **Password**;
   - **+** (Add identity, key or certificate): a key from the Keychain (or
     a new one pasted here), a shared identity, or a certificate. See
     [Keys](03-keys.md).
4. There is no Save button: every change is saved as you type (the forms
   under **+** save with their own **Create**, **Import** or **Attach**
   button). A field with a mistake turns red with the reason and is not
   saved. A new host is kept once its address is valid.

![The host panel](images/host-panel.png)

**Show more** in the SSH block holds the advanced settings: Agent
Forwarding ([Keys](03-keys.md#agent-forwarding)), a startup snippet that
runs when the session opens, **Host Chaining** (jump hosts, up to 8), a
proxy (HTTP or SOCKS5), environment variables, the remote charset,
keepalive, whether to record the command history and the output of this
host, the terminal theme, and **Allow legacy algorithms** for old servers
(SHA-1 and CBC; leave it off unless a server needs it).

**Add Telnet** (in the panel's **…** menu) adds a Telnet block for devices
without SSH.

## Groups

Groups work like folders, and can be nested.

- Create one: the arrow next to **New host** > **New Group**. New hosts and
  groups are created in the group you have open.
- Click a group card to open it; the path above the cards ("Hosts › A ›
  B") leads back, and Esc goes up one level.
- Move hosts into a group by dragging them onto the group's card or onto a
  part of the path, with **Move to** in the right-click menu, or with the
  host's **Parent Group** field.
- A group can set the **Port**, **Username** and **Host Chaining** for the
  hosts inside it. A host that leaves a field empty uses the value of the
  nearest group that sets it; the field then shows it as a hint, such as
  "2222 · from group Production".
- Removing a group that is not empty moves its subgroups and hosts one
  level up.

![A group](images/group.png)

## Tags

Tags label hosts across groups, for example `prod` or `db`.

- In the host panel, type a tag in **Tags** and press Enter. Existing tags
  are suggested as you type.
- **Filter by tag** in the action bar shows only the hosts that carry
  every tag you tick. The ticked tags appear as chips next to the button;
  click a chip to remove it from the filter.

![Filtering by tag](images/tag-filter.png)

## Finding and connecting

- The search bar filters hosts by label, address, user name or tag, in the
  open group and its subgroups.
- If what you type is an address (`user@host:port`, `10.0.0.5`,
  `server.example.com`, or `ssh user@host -p 2222`; a single word without a
  dot counts only as a search, except `localhost`), Enter or **Connect** connects to it right away without saving a
  host; Shell++ then offers to save it. If no host matches, **Save as
  host** saves it at once.
- Ctrl+K searches hosts and open tabs from anywhere.

![Quick connect from the search bar](images/search-address.png)

### Filters and cards

Open the bookmark beside the search bar for smart folders, operator help,
saved filters and card fields. Smart folders show the whole vault without
creating copies. **Browse folders** returns to the top level. Opening a
group in **Groups** enters that folder. Shell++ remembers the last folder
on this device and skips it if it no longer exists.

| Query | Matches |
| --- | --- |
| `group:prod user:deploy port:22 tag:web` | All four conditions, including subgroups |
| `os:ubuntu -tag:archive` | Ubuntu hosts without the archive tag |
| `tag:prod,web port:22,2222` | Either tag and either port |
| `is:favorite is:connected` | Hosts tagged **Favorite** with a live session |
| `since:2026-01-01 before:2026-02-01` | Last logged connection in January 2026, UTC |
| `is:recent` / `is:new` | Connected in the past 30 days / added in the past 7 days |
| `is:ungrouped` / `is:unconfigured` | Outside a group / SSH without a stored password or key or identity binding |
| `address:example.org protocol:ssh note:db` | Address, primary protocol and notes |

Dates use the local connection log. If logging is off, the last connection
may be missing or out of date. The credential filter checks saved settings.
A system agent or a password entered when connecting can still work.

Set the query and select any tag chips, then use an option in the bookmark
menu to save the filter.

- **Save filter…** saves the filter on this device under a unique name.
  Open **Saved filters** to apply it or **Delete filter** to remove it.
  The device stores up to 24 of these filters.
- **Save in personal vault…** saves the name, query and selected tags in
  your personal vault. Confirm the preview before saving. Use **Vault
  filters** to apply it and **Delete vault filter…** to remove it. Vault
  exports include these filters, and they sync when **Hosts and groups, including RDP**
  is enabled.

The last eight structured searches and card settings are encrypted on this
device. **Recent filters → Clear history** removes the history. Quick Connect
commands stay out of automatic history.

In **Tile fields**, choose the address, user, port, OS icon, color, favorite
mark, tags, session count, connection status and last connection time.
Hover over a card for quick actions or right-click it. With the cards
focused, use Enter to connect, S for SFTP, N for a new window, F to toggle
the Favorite tag, C to copy one address and E to edit one host.

### Review changes and duplicates

Select hosts, right-click and choose **Edit properties → Multiple
properties**. Blank fields stay unchanged. Provide a unique key label
when changing an SSH key. Hosts using an identity or certificate cannot
take the key change. Review the old and new values and untick any hosts
you want to exclude. The result counts updates, skips, conflicts and
errors. **Undo** applies only to versions that are still current.

**Compare duplicates** in the bookmark menu groups records by address,
primary protocol, port, username and credential bindings. Choose two
records in order. The first is kept. Review the differences and masked
secrets before confirming. Links move to the first record and the second
record is removed along with its settings and secrets. Cancel to keep both.

## Working with several hosts

- Drag from the gap between tiles or the blank area at the right of a row.
  Move to the edge to scroll. Hold Shift to add the enclosed cards or
  Ctrl to toggle them. Press Esc during the drag to cancel.
- Shift+F10 opens the selection menu. You can copy addresses, user@host
  lines or SSH commands and add or remove favorites for multiple hosts.
  Shell++ asks before opening more than ten connections at once.
- F2 selects the label for renaming. Alt+Enter opens details and Ctrl+D
  duplicates one host. Ctrl+/ opens the searchable list of shortcuts.
- In desktop lists, Ctrl+I inverts selection, Ctrl+Space toggles the
  current row and Ctrl+Shift+A clears the selection. Ctrl+Z undoes the
  latest removal while its Undo notification is visible (five seconds).
  F5 refreshes the list. F6 moves between the list and search, and the
  open host or group panel. Shift+F6 goes back. Use Cmd in place of Ctrl
  for list selection on macOS.

- Ctrl+F moves focus from the list to search. Press Down in the search
  field to select the first result. Home and End go to the first and last
  items. Hold Shift to extend the selection.
- Ctrl+C copies the selected host addresses in list order, one per line.
  Select several items to reveal the action bar. Click the × next to the
  count to clear the selection.
- Click a host, then press Ctrl+A to select all hosts in the current
  filtered list. Folders and hidden entries stay unselected.
- Ctrl+click toggles one entry. Shift+click or Shift+arrow selects a range.
  Ctrl+Shift+click adds a range to the selection.
- Esc clears the selection. Delete or Backspace asks for confirmation
  before removing the selected entries. Enter connects to each selected
  host in a separate tab.
- **Tiles** / **List** switches the layout; **Sort** orders by name, date
  or by hand (drag the cards while sorting by hand).
- The right-click menu of a host: **Quick Connect**, **Connect** (via SSH, SFTP or
  Telnet, hold Alt to open in a new window), **Add to Workspace**, **Edit
  Host Details**, **Move to**, **Copy to**, **Duplicate**, **Copy Link**, **Copy address**
  and **Remove**.

![The host menu](images/context-menu.png)

**Remove** asks first; a toast then offers **Undo** for a few seconds, and
removed hosts and groups stay in **Recently deleted** for 90 days
([Sync](06-sync.md#recently-deleted)).

## Importing from an OpenSSH config

If you already have hosts in `~/.ssh/config`:

1. Click the arrow next to **New host** > **Import** (on an empty Hosts
   screen: **Import OpenSSH config**).
2. Choose **OpenSSH config** and click **Next**. The file is
   `~/.ssh/config` unless you choose another one with **Choose file…**;
   click **Next** again.
3. Check the preview. It lists every host with its status (**new**,
   **already exists** or **not imported**, with the reason), the key files
   the hosts use, and the lines that could not be read. Untick hosts you do
   not want. If a key file has a passphrase, enter it (tick **Save the
   passphrases in the vault** to keep them).
4. Click **Import**. The summary shows what was added.

![The import preview](images/import-ssh-config.png)

What is imported:

- each `Host` entry becomes a host: the alias is its label, `HostName` its
  address (the alias when missing), with `Port` and `User`;
- `Host` lines with patterns (such as `Host *`) are not hosts themselves:
  their settings are applied to the hosts they match. `Include` is
  followed;
- `IdentityFile` keys are imported into the Keychain, and the first one is
  set on the host;
- `ProxyJump` becomes Host Chaining when every jump host is in the same
  file (or was imported before); otherwise the host keeps the missing hop,
  its notes say so, and it does not connect until you fix the chain;
- `ForwardAgent` turns on Agent Forwarding together with **Also offer the
  system agent's keys**, but only from your own `~/.ssh/config`: from
  any other file the host comes with Agent Forwarding off, its notes
  say so and the summary counts it, and you turn it on yourself if you trust
  the host; `ServerAliveInterval` sets the keepalive, `SetEnv` the
  environment variables;
- `LocalForward`, `RemoteForward` and `DynamicForward` become port
  forwarding rules that start when you connect to the host, except a rule
  that listens beyond this computer (not on `127.0.0.1`): it is imported
  without that, and you turn it on yourself.

What is not:

- a host with `ProxyCommand` is not imported (the command is never run);
- other options (`SendEnv`, `CertificateFile` and so on) are listed in the
  host's notes;
- hosts imported before are recognized and never overwritten, so you can
  import the same file again after you add hosts to it.

## Importing PuTTY sessions (Windows)

The arrow next to **New host** > **Import** > **PuTTY sessions** reads the
sessions PuTTY saved in the registry and shows the same preview as the
OpenSSH config import.

- The session name is the label; its host name, port and user name, its
  key file (`PublicKeyFile`, imported into the Keychain), its port
  forwardings, agent forwarding (Pageant), keepalive, environment, SOCKS 5
  or HTTP proxy, backspace key and character set come along.
- Telnet sessions become hosts with a Telnet block.
- Not imported, with the reason in the preview: raw, rlogin and serial
  sessions, sessions without a host name, SOCKS 4, Telnet or SSH proxies
  and local proxy commands (never run). `Default Settings` is a template,
  not a host.
- Sessions imported before are recognized and never overwritten.

## Importing SSH hosts from Termix

In Termix, use **Hosts → Import / Export → Export…** and select the hosts
to transfer. Include the connection details and any notes and tags you want.
In Shell++, choose **Import → Termix hosts (JSON)** and select the export.
Review the preview, then import the new hosts.

The import carries over the label, address, port, username, folder, tags,
and notes. Include credentials to transfer SSH passwords and private keys.
Shared keys are stored once in Keychain. The import links a key to a matching
existing host only when it has no configured credentials. Configure jump hosts
and proxies in Shell++ after the import.

## Importing a CSV file

**Import** > **CSV** takes a table of hosts, for example from a
spreadsheet or another manager. **Save template…** writes an example file
with the columns `label,address,port,username,group,tags,notes`.

1. Choose the file. Files over 16 MB or 100,000 rows are refused.
2. Check the mapping: the **Character set** and the **Delimiter** are
   detected (change them if the preview looks wrong), **First row is a
   header**, and for each column what it holds (label, address, port,
   username, group, tags, notes, password, or not imported). An address
   column is required.
3. Check the preview ("N new, M already exist, K not imported") and click
   **Import**.

- `group` can be a path such as `prod / web`: missing groups are created.
  Tags are separated by `,` or `;`.
- A row is "already exists" when a host has the same address, port and
  user name; existing hosts are never overwritten.
- A password column is stored encrypted in the vault, but the CSV file
  still holds the passwords in clear text: delete it after the import.

## Known hosts

The **Known Hosts** screen (in the sidebar) lists the server keys you have
accepted. Shell++ checks every connection against this list; it does not
read the system `~/.ssh/known_hosts` while connecting.

- **Import** reads a `known_hosts` file, for example the one in `~/.ssh`,
  so servers you already trust are not asked about again. Hashed entries
  are kept and still checked; `@revoked` entries become revoked keys.
- **Export** saves the list as `shellpp-known_hosts`.
- Click an entry to see its fingerprint and the saved hosts with that
  address. **Remove** makes the next connection ask again.
- As in the host list, use Ctrl+click for individual entries or Shift+click
  for a range. Ctrl+A selects all search results. Press Delete and confirm
  to remove only the selected keys.
- Ctrl+C copies the selected fingerprints, one per line. Ctrl+F focuses
  the search field and Down moves back to the results.

![Known hosts](images/known-hosts.png)
