package dev.shellpp.android

import android.content.Intent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.util.UUID

/** Only a resolved SSH link in the current vault can be selected. */
internal data class WorkspaceRow(val tab: Int, val kind: String, val savedName: String?, val host: Record?) {
    val target: Record? get() = host?.takeIf { kind == "ssh" }
}

internal fun workspaceRows(vault: String, preview: JSONObject): List<WorkspaceRow> {
    val rows = preview.getJSONArray("rows")
    return List(rows.length()) { index ->
        val row = rows.getJSONObject(index)
        val link = row.optJSONObject("link")
        val host = row.optJSONObject("host")?.takeIf {
            link != null && it.optString("type") == "host" && vault == it.optString("vault_id") &&
                vault == link.optString("vault_id") && it.text("record_id") == link.getString("record_id")
        }?.let(::Record)
        WorkspaceRow(row.getInt("tab"), row.getString("kind"), row.text("name"), host)
    }
}

internal fun workspaceTargets(rows: List<WorkspaceRow>, chosen: Set<String>): List<Record> =
    rows.mapNotNull { it.target }.filter { it.id in chosen }.distinctBy { it.id }

/** Only the one-use ticket crosses Binder. The reviewed routes can be large
 * and must never be restored from an old Activity intent after process death. */
internal class WorkspaceHandoff {
    private var pending: Pair<String, List<Record>>? = null

    @Synchronized
    fun prepare(hosts: List<Record>): String {
        val ticket = UUID.randomUUID().toString()
        pending = ticket to hosts
        return ticket
    }

    @Synchronized
    fun take(ticket: String): List<Record>? {
        val batch = pending?.takeIf { it.first == ticket } ?: return null
        pending = null
        return batch.second
    }

    @Synchronized
    fun clear() { pending = null }
}

/** A vault update invalidates an open selection as well as the preview itself. */
@Composable
private fun <T : Any> WorkspaceData(app: App, read: () -> T, content: @Composable (T, Long) -> Unit) {
    val changes by app.changes.collectAsState()
    var retry by remember { mutableStateOf(0) }
    key(changes, retry) {
        val result by produceState<Result<T>?>(null) {
            value = withContext(Dispatchers.IO) { runCatching { read() } }
        }
        val data = result?.getOrNull()
        when {
            result == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
            data == null -> Column(Modifier.padding(20.dp)) {
                Text(stringResource(R.string.workspace_error), color = Tokens.danger)
                TextButton(onClick = { retry++ }) { Text(stringResource(R.string.retry)) }
            }
            else -> content(data, changes)
        }
    }
}

@Composable
internal fun WorkspacesScreen(app: App, nav: Nav) {
    Screen(stringResource(R.string.workspaces), onClose = { nav.pop() }) {
        WorkspaceData(app, {
            val names = Core.array("workspace_names")
            List(names.length()) { names.getJSONObject(it) }
        }) { names, _ ->
            if (names.isEmpty()) {
                Text(stringResource(R.string.workspace_empty), Modifier.padding(20.dp), color = Tokens.textSecondary)
            }
            LazyColumn {
                items(names, key = { it.getString("record_id") }) { item ->
                    val id = item.getString("record_id")
                    ListCard(
                        AnnotatedString(item.getString("name")), stringResource(R.string.workspace_preview),
                        "workspace_$id", tile = { IconTile(Icons.Filled.Dashboard, 40.dp) },
                        onClick = { nav.push(Page.Workspace(item.getString("vault_id"), id)) },
                    )
                }
            }
        }
    }
}

@Composable
internal fun WorkspaceScreen(app: App, activity: MainActivity, nav: Nav, page: Page.Workspace) {
    Screen(stringResource(R.string.workspace_preview), onClose = { nav.pop() }) {
        WorkspaceData(app, {
            val link = JSONObject().put("vault_id", page.vaultId).put("record_id", page.id)
            val preview = Core.obj("workspace_preview", link)
            preview.getString("name") to workspaceRows(page.vaultId, preview)
        }) { (name, rows), generation ->
            var chosen by remember { mutableStateOf(emptySet<String>()) }
            Column {
                LazyColumn(Modifier.weight(1f)) {
                    item {
                        Text(name, Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = MaterialTheme.typography.titleLarge)
                        Text(
                            stringResource(R.string.workspace_hint), Modifier.padding(horizontal = 20.dp, vertical = 8.dp),
                            color = Tokens.textSecondary, style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                    items(rows) { row ->
                        val id = row.target?.id
                        val checked = id != null && id in chosen
                        val toggle = if (id == null) Modifier else Modifier
                            .toggleable(checked, role = Role.Checkbox) { chosen = if (it) chosen + id else chosen - id }
                            .testTag("workspace_host_$id")
                        Row(
                            Modifier.fillMaxWidth().then(toggle).heightIn(min = 64.dp).padding(horizontal = 20.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            val host = row.host
                            val detail = when {
                                row.kind == "desktop" -> stringResource(R.string.workspace_desktop)
                                host == null -> stringResource(R.string.workspace_missing)
                                row.kind == "telnet" -> "Telnet · " + stringResource(R.string.workspace_desktop)
                                else -> "SSH · " + (host.json.text("username")?.let { "$it@" } ?: "") +
                                    host.address + " · " + host.json.optInt("port", 22)
                            }
                            Column(Modifier.weight(1f)) {
                                val fallback = stringResource(R.string.workspace_tab, row.tab)
                                Text(host?.title ?: row.savedName ?: fallback)
                                Text(detail, color = Tokens.textSecondary, style = MaterialTheme.typography.bodyMedium)
                            }
                            if (id != null) Checkbox(checked, onCheckedChange = null)
                        }
                    }
                }
                Button(
                    onClick = {
                        if (app.lock.value.unlocked && app.changes.value == generation && nav.top == page) {
                            val targets = workspaceTargets(rows, chosen)
                            val ticket = app.workspaceHandoff.prepare(targets)
                            nav.popTo { it == Page.Connections }
                            activity.startActivity(
                                Intent(activity, TerminalActivity::class.java)
                                    .putExtra(TerminalActivity.EXTRA_WORKSPACE, ticket),
                            )
                        }
                    },
                    enabled = chosen.isNotEmpty(),
                    modifier = Modifier.fillMaxWidth().padding(16.dp).testTag("workspace_connect"),
                ) { Text(stringResource(R.string.workspace_connect, chosen.size)) }
            }
        }
    }
}
