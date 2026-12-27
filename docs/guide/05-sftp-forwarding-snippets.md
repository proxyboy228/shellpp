# SFTP, port forwarding and snippets

English | [Русский](ru/05-sftp-forwarding-snippets.md)

## SFTP

The **SFTP** tab (Ctrl+2) is a file manager with two panels. The left one
starts on your computer's files; open a host in either panel and copy files
between them.

![The SFTP tab](images/sftp-local.png)

### Opening a host

From a saved SSH host you can [open the terminal folder](04-terminal.md#from-the-terminal-to-an-sftp-folder) in a new SFTP tab.

1. In an empty panel, click **Choose host…** (or, in a panel that shows
   files, its source button > **Host…**).
2. Pick a saved host; the search filters by label or address.
3. The panel connects. Password, passphrase and host key questions appear
   in the panel itself.

The source button switches a panel back to **Local files**; **Close** in
the panel's **…** menu disconnects it.

### Moving around

- Double-click a folder to open it; double-click the **..** row (or press
  Backspace in the list) to go up. The arrows above the list go back and
  forward through the folders you opened, and every part of the path is
  clickable; on Windows the first part lists the drives.
- **Filter** (Ctrl+F in the list) narrows the list by name. Click a column header to sort.
- Ctrl+click and Shift+click select several items; Ctrl+A selects all.
- **Show Hidden Files** in the **…** menu, or for every panel in Settings >
  **SFTP**.

Press **Ctrl+L** in the list to type an absolute path. Suggestions come
from visible child folders, bookmarks and recent folders. **Alt+Home**
opens the home folder, **Alt+Up** goes up, **Alt+Left** and **Alt+Right**
go back and forward. **F5** refreshes the list.

Choose **… > New folder tab**, or right-click a directory and choose
**Open in new folder tab**. Each panel supports up to 12 folder tabs
on its current connection. Each tab keeps its own history and filter.
Switching sources closes the panel’s folder tabs. Switching folder tabs
stops linked navigation.

Press **Ctrl+Shift+F** in the list or click the magnifying glass to
search the current folder. You can include subfolders, match part of
a name, set minimum and maximum sizes in bytes, and limit results to
files modified in the last few days. Hidden files follow the panel
setting. Search skips symbolic links. Select a result to open its
parent folder and select the file. **Stop** cancels the search.

The search checks up to 50,000 entries in 2,048 directories, descends
up to 32 levels and returns up to 500 matches. It has a two-minute
time limit. Remote search needs a separate SFTP channel on the same
connection. If the server refuses another channel, use **Filter** in
the current folder.

The star saves the first bookmark. Click it elsewhere to return, or at
the bookmark to remove it. In **… > Folders and bookmarks**, name and
manage up to 24 bookmarks per host or local computer. Sort order and
bookmarks stay on this device in the encrypted personal vault. **Remember
recent folders** is off by default. Turn it on to keep the last 12 folders
for this source. You can then enable **Reopen last folder**. Turning
history off clears recent folders and disables restoration.

Open a folder on each side and choose **Link folder navigation**. Enter a
real subfolder or go up one level to make the other panel follow. Links,
manual jumps, missing folders and connection changes stop linked browsing.

### Comparing folders

Open a folder in each panel, clear both filters and press **Shift+F3**
in either file list. You can also choose **… > Compare folders…**. If
files have changed elsewhere, refresh both lists with **F5** first.

Shell++ compares the listed names (case-sensitive), file and folder types
and exact file sizes. A dash means that the name is absent from that panel.
The comparison skips links, hidden entries excluded by either panel,
special files and ambiguous names. Each panel can have up to 50,000 entries.
The comparison does not examine file contents or descend into subfolders.

Click a row to select the corresponding items in the panels. The buttons
**Only on left**, **Only on right** and **Different** select a whole group.
Selection replaces the previous selection in both panels. Copying or
deleting files requires a separate action.

For a one-way copy, choose **Copy missing files…**, select **Left → right**
or **Right → left**, check the folders, file count and total size, then
choose **Add to queue**. Only regular files missing from the destination
are included. Subfolders, existing names and names that Windows would have
to change are excluded. Refreshing either panel invalidates the comparison.

This action never deletes or replaces files, even with the **Replace**
conflict setting. If a target appears later, its transfer stops with an error and
the other files continue. Retrying preserves the same protection.

### Previewing images

Select a PNG, JPEG or WebP file in either panel and press **F3** or choose
**Preview image…** in the context menu. Shell++ reads the file into memory
and displays a still image in the app. It does not launch a viewer or save a
temporary copy. The limits are 8 MiB per file, 12 megapixels, 8192 pixels
per side and 64 MiB of decoded pixel data. Press **Esc** to close.

### Copying files

To make a copy beside a regular file, choose **Duplicate file**. Shell++
chooses a free name such as `report (2).txt`. The original stays in place.

To copy to the folder the **other** panel shows:

- drag them from one panel onto the other;
- right-click > **Copy to target directory**;
- or drop files from Windows Explorer onto a panel.

Folders are copied with everything inside. Between two hosts, only files
can be copied in this version.

![The transfer queue](images/sftp-queue.png)

The queue shows files copied and total bytes, progress, speed, average
speed (Ø) for this attempt and estimated time left (ETA) when available.
Hover over a failed item for its reason. The up arrow moves a waiting item
to the front. Pause, resume, cancel, **Retry failed** and **Clear finished**
are available in the queue. Check unfinished transfers before closing the
tab or quitting.

Choose **All transfers…** to see queues in this window, including tabs
kept in the background. Click a tab name to return to its queue and
resolve any waiting conflict. The controls beside each name pause,
resume or retry jobs in that tab. Drag a waiting job onto another
waiting job in the same queue to reorder them. Hover over the file name
to see the route. For a completed copy, the folder button opens its
destination if the original panel is still connected.

The queue keeps recovery entries on this device for up to seven days for
eligible files and folders transferred between the computer and one SFTP
server. When closing a tab with unfinished work, choose **Keep in
background** to continue in this window or **Stop and close** to stop it.
After an interruption or app
restart, unlock Shell++ and reconnect to the same saved host with the same
SSH username and server key. In the queue, select **Resume…**, check the
source and destination, then confirm **Continue**. You can also choose
**Start over** or **New name**.

Continuing a file transfer checks that the source is unchanged and that
the partial copy matches its beginning. To continue a folder transfer into
an existing folder, confirm **Merge**. Identical files are skipped, and a
file that differs stops the transfer. Local copies and server-to-server
copies start over. Interrupted or cancelled transfers can leave hidden
`.shellpp-*.part` files in the destination folder. Removing a queue entry
or starting over leaves its partial files on disk.

Three transfers run at once by default (Settings > **SFTP** >
**Transfers at the same time**). The **3×** button in the queue sets a
temporary limit for the tab, from 1 to 10 parallel jobs, and a speed cap
for each transfer. Lowering the parallel limit lets active transfers finish.

When a file with the same name exists, Shell++ asks: **Skip**, **Keep both**
(the copy becomes `name (2).ext`) or **Replace**; tick **Apply to all** for
the rest of the transfer. Settings > **SFTP** can make it always replace,
skip or rename instead. Only the item you copy is checked: copying a folder
onto a folder of the same name with **Replace** merges them, and files
inside that have the same names are replaced without asking. While
Shell++ is locked, transfers with recovery entries are interrupted.
Other transfers can continue, and questions wait until you unlock.

### Editing a remote file

Select a regular file and press **F4** or choose **Edit as text…**.
The editor keeps its draft in memory. It recognizes UTF-8 with or without
a BOM, and UTF-16 LE or BE with a BOM. It preserves the encoding and LF or
CRLF endings. Mixed endings are read-only. Files over 1 MiB open in
read-only pages of 64 KiB. Search and line numbers refer to the current
page. Shell++ checks size, timestamp, owner and permissions before loading a
new page. This is a live view, so an edit that leaves those fields unchanged
may appear between pages. Binary files are rejected.

**Ctrl+G** jumps to a line. **Ctrl+F** finds text and **Ctrl+H** replaces it.
Toggle **Aa** for case sensitivity or **.*** for a regular expression.
Replacement text is literal. Empty regex matches and partial result sets
cannot be replaced. Basic coloring covers shell scripts, Dockerfiles,
JSON and common configuration formats up to 256 KiB.

Press **Ctrl+S** to review differences by line number and **Save** to
confirm. Choose **Save with backup** to keep the previous version in the same folder. The editor shows the backup name. The preview shows excerpts from up to 80 differing lines.
Closing a changed draft asks before discarding it. **Save before locking
or quitting.** A lock closes dialogs and discards unsaved drafts.

If the original changed on the server, copy your edits before reopening.
Saving needs write access to the file and its folder. Shell++ checks
the original bytes, ownership and mode, stages the new version alongside
it, and preserves owner, group and Unix mode. It refuses privileged modes.
SFTP v3 cannot guarantee atomic replacement against concurrent writers or
preserve extended attributes, ACLs and hard links. Avoid this editor when
these matter. On an interrupted save, check the original and the hidden
`.shellpp-*.old` and `.shellpp-*.new` files before retrying.

### Other file actions

In the local panel, choose **Open local terminal here** on a folder or on
the current directory. The working directory is passed to the shell when
it starts. Reconnecting that terminal keeps the location. Workspaces omit
this path. **Duplicate** creates a free sibling name and never overwrites
an earlier copy. After reconnecting, request the duplicate again.

**… > Select area** lets you drag a rectangle over rows. **Esc** exits.
With 2–500 regular files selected, **Batch rename…** previews a pattern.
Use `{n}` for the position in list order and `{name}` for the original
name, including extension. Duplicate or occupied targets are refused.
An error stops the batch and leaves completed changes in place.

**Copy path** copies full paths or names relative to the current folder.
**New file…** creates an empty file without replacing an existing one.
**Calculate folder size** counts regular files recursively, skipping links
and special files, up to 250,000 entries. The permissions dialog offers
600, 644, 700 and 755 presets.


The right-click menu has **Open**, **Open with…**, **Rename…**,
**Delete…**, **New Folder…** and **Edit Permissions…** (read, write and
execute for owner, group and others, or an octal value, also for
everything inside a folder; not for local files on Windows).

![File actions](images/sftp-actions.png)

**Open** on a server file downloads a copy into
`%LOCALAPPDATA%\shellpp\tmp\` and opens it with its program (or the one set
in Settings > **SFTP** > **Program for Open**). When you save the file
there, Shell++ uploads it back; if the file changed on the server in the
meantime, it asks which one to keep. The copy is not encrypted. It is
deleted when its SFTP session ends (if nothing is waiting to be uploaded),
and the whole `tmp` folder is emptied when Shell++ starts or exits, without
asking: save and close the file in its program before you quit Shell++.
**Open** on a program file (`.exe`, `.ps1`, `.sh` and so on) asks first,
because it would run on your computer; so does a link on the server that
points to one, whatever its own name.

> File names on a server that are not valid UTF-8 are shown with `�` and
> cannot be opened, renamed or downloaded.

## Port forwarding

The **Port Forwarding** screen (in the sidebar) keeps forwarding rules that
carry connections through an SSH host:

- **Local**: a port on this computer reaches a service behind the SSH
  host, for example a database that only listens on the server
  (`127.0.0.1:5432` there, through `localhost:8080` here);
- **Remote**: a port on the SSH host reaches a service on this computer
  or your network;
- **Dynamic** (SOCKS): a SOCKS proxy on this computer sends any
  connection through the SSH host.

![Forwarding rules](images/forwarding-cards.png)

### Creating a rule

**New forwarding** starts a wizard:

1. the type, with a picture of where the connection goes;
2. the SSH host it goes through;
3. where the port opens (address and port): on this computer, or for a
   Remote rule on the SSH host. `127.0.0.1` keeps the port to that machine;
   another address shows a warning;
4. where its connections go (not for SOCKS);
5. a label, and a one-line summary such as
   `127.0.0.1:8080 → 127.0.0.1:5432 via web-1`. **Create** saves the rule;
   **Create and start** also starts it.

![The forwarding wizard](images/forwarding-wizard-type.png)

**Skip wizard**, or the arrow next to **New forwarding**, opens the full
form instead. The full form also has **Start automatically**: **When I
connect to the host** or **When the app starts**.

### Using rules

- Double-click a card, or select it and press Enter, to start or stop the
  rule. The card shows **Running**, **Stopped**, a reconnect attempt, or
  why it failed (for example "Port 8080 is busy. Choose another port.").
- Click a card to edit the rule; saving a running rule restarts it.
- The right-click menu has **Start**/**Stop**, **Edit**, **Duplicate** and
  **Remove** (with **Undo**).
- In the rule list, Ctrl+F focuses search. Ctrl+click toggles a card.
  Shift+click or Shift+arrow selects a range. Ctrl+A selects all rules
  matching the search. Esc clears the selection.
- To remove several rules, press Delete or Backspace, or click **Remove…**.
  Check how many rules are active before confirming. Their ports close
  immediately. **Undo** restores the selected rules. Start and stop one
  rule at a time.

> A rule connects without a tab, so it cannot ask you anything. Before you
> start one, connect to its host (and its jump hosts) once in a tab and
> choose **Accept and save** for the host key (**Connect once** is not
> enough). The rule then signs in with the host's saved password or key,
> the SSH agent, or your `~/.ssh` key files (one with a passphrase only if
> you let Shell++ remember it in this run). Prompts such as one-time codes
> cannot be answered.

## Snippets

Snippets are commands and scripts you keep at hand: on the **Snippets**
screen (in the sidebar), in a session's terminal sidebar, and on several
hosts at once.

![Snippets](images/snippets.png)

### Selecting and removing snippets

Click a snippet, then Ctrl+click to toggle individual cards. Shift+click
or Shift+arrow selects a range. Ctrl+Shift+click adds a range. Ctrl+A
selects the snippets in the current view, leaving packages unselected.
Ctrl+F focuses search across all packages. Check the selection count before
pressing Delete or Backspace. Confirm to remove the selection. **Undo**
restores the whole batch. Esc clears the selection.

### Creating a snippet

1. Click **New snippet**.
2. Enter an **Action description** (for example "Restart nginx") and the
   **Script**. Optionally put it in a **Package** (a folder of snippets) and
   add tags.
3. Use `{{name}}` for a value that changes: Shell++ asks for it each time
   the snippet runs, and does not store it. The same name is asked once.
   The value is inserted exactly as typed, so quote it in the script if it
   can contain spaces.
4. Optionally add **Targets for execution**: the hosts the snippet runs on.
5. Click **Create**.

![A snippet](images/snippet-panel.png)

Use the button beside a variable to select Text, Integer, Port (1–65535)
or IP address validation for this run. Check the command preview before
continuing. Values are substituted literally, including shell punctuation.
The expanded script must fit within 64 KiB.

### Generating a script from a description (beta)

Shell++ can write a snippet's script from a description, with an
OpenAI-compatible service you choose: a hosted one (OpenAI and many
others) or a local model (Ollama, llama.cpp, LM Studio). It is off by
default.

1. Settings > **Terminal** > **Script generation (beta)**: turn it on, enter
   the **Address** of the API (empty means `https://api.openai.com/v1`; a
   local model is for example `http://localhost:11434/v1`) and the
   **Model**. For a hosted service, enter the **API key** and click **Save
   key**: it is kept in the system's credential store for that address's
   host and sent only there; a local model needs none.
2. In the snippet form, the **Generate from a description (beta)** row
   appears. Describe what the script should do and click **Generate**. The
   line under it names the host the description goes to.
3. The script is added to the **Script** field. It is never run or saved
   by itself: read it, then **Create** or **Save**.

The description is sent only when you press **Generate**, and only the
description (no hosts, passwords or keys). An Import Data file never
changes these settings.

### Using a snippet in a session

Open the **Terminal sidebar** in a session tab and its **Snippets** page.
Click a snippet to type it at the prompt without running it, or use its run
button to type it and press Enter. A script of several lines in a shell
that would run each line at once can only be run, not inserted.

### Running a snippet on several hosts

**Run** (in the snippet's panel, its card menu, or a double-click on its
card) runs the script on its targets and shows the results: for each host,
success, error or timed out, and the exit code; click a host to see what
the script printed. With two or
more hosts Shell++ lists them and asks first; for two to four hosts, **Run
in split tab** instead opens one pane per host and types the script in
each.

![Run results](images/snippet-results.png)

Runs on several hosts connect without a tab, like port forwarding rules,
with the same conditions (host keys saved with **Accept and save**, saved
credentials, the agent or key files). Up to 8 hosts run at a time, each for
at most a minute.

Filter the results to see failures and use **Copy output** for one host.
**Retry failed** uses the current snippet and only failed hosts still in
its target list. Confirm the hosts and enter variables again. Stopping a
batch cancels queued work. Submitted commands can keep running remotely.
Check the server before running them again. Rows marked **Stopped** are
excluded from the retry.

### Shell history

**Shell History** on the Snippets screen lists the commands you typed in
sessions to saved hosts, newest first. The **Save as snippet** button of a
command opens a new snippet with it, for that host; click **Create** to
keep it. Commands that look like secrets (tokens, passwords
in a command line) are never kept. Turn the history off in Settings >
**Terminal** > **Record command history**, or per host in the host panel.

## Logs

The **Logs** screen lists your SSH and SFTP sessions to hosts (SFTP ones
show as SSH): when, to which host and as whom, and how each one ended.
Port forwarding rules and snippet runs on several hosts are not listed. Click an entry for its details.
Settings > **Logs** sets how long entries are kept (90 days by default;
entries you mark as saved stay).

Press Ctrl+F to search by host title, protocol or local date. Enter or
Down selects the first result. Esc in the search field clears the query.
Search also works with the saved filter enabled.

Click a row, then Ctrl+click individual entries. Use Shift+click or
Shift+arrow for a range. Ctrl+A selects all rows in the current view.
The saved filter limits the selection to saved entries. Ctrl+C copies one line
per selected session in display order, with the date, times, host title
and protocol. Recordings stay out of the clipboard. Esc clears the selection.

**Record session output** (Settings > **Logs**, off by default) records the
output of SSH sessions, encrypted and on this device only. A recording
opens from its log entry (**Open recording**), with search and an export to
a text file.
