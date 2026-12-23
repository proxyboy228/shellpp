package dev.shellpp.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Counts are derived from events, never a network probe or a request to reconnect. */
@Composable
private fun RecoverySummary.label(): String = when {
    reason == RecoveryReason.Offline -> stringResource(reason.label)
    attention > 0 -> stringResource(R.string.sessions_review, attention)
    connected < rows.size -> stringResource(R.string.sessions_pending, rows.size - connected)
    recovered > 0 -> stringResource(R.string.sessions_recovered, recovered)
    else -> stringResource(R.string.sessions_connected, connected)
}

/** The same details from the lists and the active terminal/SFTP chip. */
@Composable
internal fun WithRecovery(
    app: App,
    onOpen: (Long) -> Unit,
    content: @Composable (label: String?, show: () -> Unit) -> Unit,
) {
    val lock by app.lock.collectAsState()
    val latest by app.recovery.summary.collectAsState()
    val summary = latest?.takeIf { lock.unlocked }
    var details by remember(summary != null) { mutableStateOf(false) }
    content(summary?.label()) { details = true }
    if (!details || summary == null) return

    val views by app.sessionViews.collectAsState()
    val ids = summary.rows.keys.sortedWith(compareByDescending<Long> { summary.rows.getValue(it).status.attention }.thenBy { it })
    AlertDialog(
        onDismissRequest = { details = false },
        title = { Text(stringResource(summary.reason.label)) },
        text = {
            LazyColumn(Modifier.testTag("recovery_sessions")) {
                item {
                    Text(stringResource(R.string.sessions_last_report), style = MaterialTheme.typography.bodySmall)
                }
                items(ids, key = { it }) { id ->
                    val view = views[id] ?: return@items
                    val status = summary.rows.getValue(id).status
                    val protocol = if (id in app.sftpSessions) "SFTP" else "SSH"
                    Column(
                        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable {
                            details = false
                            if (app.lock.value.unlocked && id in app.sessions) onOpen(id)
                        }.padding(vertical = 8.dp).testTag("recovery_session_$id"),
                    ) {
                        Text(
                            "$protocol #$id · " + view.optString("title"), color = Tokens.text,
                            maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                        Text(stringResource(status.label), color = if (status.attention) Tokens.danger else Tokens.textSecondary)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = app.recovery::dismiss) { Text(stringResource(R.string.sessions_hide_summary)) }
        },
        dismissButton = {
            TextButton(onClick = { details = false }) { Text(stringResource(R.string.close)) }
        },
    )
}

@Composable
internal fun RecoveryBar(app: App, activity: MainActivity) {
    WithRecovery(app, { openSession(activity, it) }) { label, show ->
        if (label != null) {
            Row(
                Modifier.fillMaxWidth().background(Tokens.accentSubtle),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    Modifier.weight(1f).clickable(onClick = show).padding(horizontal = 16.dp, vertical = 6.dp)
                        .testTag("recovery_summary"),
                ) {
                    Text(stringResource(R.string.sessions_status), style = MaterialTheme.typography.labelSmall)
                    Text(label, color = Tokens.accent, style = MaterialTheme.typography.titleSmall)
                }
                IconButton(onClick = app.recovery::dismiss) {
                    Icon(Icons.Filled.Close, contentDescription = stringResource(R.string.sessions_hide_summary))
                }
            }
        }
    }
}
