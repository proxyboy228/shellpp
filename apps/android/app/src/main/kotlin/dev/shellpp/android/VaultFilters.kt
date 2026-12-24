package dev.shellpp.android

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Bookmarks
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Sell
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private fun Exception.filterError() = when ((this as? CoreException)?.code) {
    "not_found" -> R.string.filter_changed
    "validation_failed" -> R.string.filter_invalid
    else -> R.string.filter_write_failed
}

private class FilterList(val vault: String, val rows: List<VaultFilter>)

/** Re-read the list on sync, but never replace a pending edit or deletion with a newer version. */
@Composable
internal fun VaultFilters(
    vaultId: String?,
    changes: Long,
    query: String,
    active: VaultFilter?,
    onApply: (VaultFilter) -> Unit,
    onDeleted: (VaultFilter) -> Unit,
    onBack: () -> Unit,
) {
    var refresh by remember { mutableStateOf(0) }
    val result by produceState<Result<FilterList>?>(null, changes, refresh, vaultId) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                val vault = vaultId ?: Core.array("vaults").getJSONObject(0).getString("vault_id")
                val rows = Core.array("host_filters", JSONObject().put("vault_id", vault))
                FilterList(vault, List(rows.length()) { VaultFilter.read(vault, rows.getJSONObject(it)) })
            }
        }
    }
    var editing by remember { mutableStateOf<FilterDraft?>(null) }
    var deleting by remember { mutableStateOf<VaultFilter?>(null) }
    var unsupported by remember { mutableStateOf<VaultFilter?>(null) }
    var busy by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<Int?>(null) }
    val scope = rememberCoroutineScope()
    fun apply(row: VaultFilter) {
        editing = null
        if (VaultQuery(row.fields.text).unsupported) unsupported = row else onApply(row)
    }
    editing?.let { draft ->
        FilterEditor(draft, query, active?.fields?.tags.orEmpty(), onBack = {
            editing = null
            refresh++
        }, onSaved = ::apply)
        return
    }
    BackHandler(onBack = onBack)
    val list = result?.getOrNull()
    Page(top = {
        TopBar(
            stringResource(R.string.search_filter),
            left = { BackButton(onBack, tag = "filters_back") },
            actions = {
                if (list != null) {
                    BarIcon(Icons.Filled.Add, stringResource(R.string.filter_new), "filter_new") {
                        editing = FilterDraft(list.vault, null)
                    }
                }
            },
        )
    }) {
        when {
            result == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            list == null -> {
                Text(stringResource(R.string.filter_load_failed), Modifier.padding(16.dp), color = Tokens.danger)
                TextButton(onClick = { refresh++ }) { Text(stringResource(R.string.retry)) }
            }
            list.rows.isEmpty() -> EmptyState(
                Icons.Filled.Bookmarks, stringResource(R.string.filter_none), stringResource(R.string.filter_hint),
            ) {
                TextButton(onClick = { editing = FilterDraft(list.vault, null) }) { Text(stringResource(R.string.filter_new)) }
            }
            else -> LazyColumn(Modifier.fillMaxSize()) {
                items(list.rows, key = { it.id }) { row ->
                    val preview = (listOf(row.shortId, row.fields.text) + row.fields.tags.map { "#$it" })
                        .filter { it.isNotBlank() }.joinToString(" · ")
                    ListCard(
                        AnnotatedString(row.fields.name), preview, "apply_filter_${row.id}",
                        tile = {}, selected = row == active, onClick = { apply(row) },
                        trailing = {
                            Row {
                                BarIcon(Icons.Filled.Edit, stringResource(R.string.filter_edit, row.fields.name), "edit_filter_${row.id}") {
                                    editing = FilterDraft(list.vault, row)
                                }
                                BarIcon(Icons.Filled.DeleteOutline, stringResource(R.string.filter_delete, row.fields.name), "delete_filter_${row.id}") {
                                    failure = null
                                    deleting = row
                                }
                            }
                        },
                    )
                }
            }
        }
    }
    unsupported?.let { row ->
        AlertDialog(
            onDismissRequest = { unsupported = null },
            title = { Text(row.fields.name, maxLines = 2) },
            text = { Text(stringResource(R.string.filter_unsupported), Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = {
                TextButton(onClick = { unsupported = null }) { Text(stringResource(R.string.close)) }
            },
        )
    }
    deleting?.let { row ->
        fun dismiss() {
            if (!busy) {
                deleting = null
                refresh++
            }
        }
        AlertDialog(
            onDismissRequest = ::dismiss,
            title = { Text(stringResource(R.string.filter_delete_title)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text(failure?.let { stringResource(it) } ?: stringResource(R.string.filter_delete_info, row.fields.name))
                    Text(
                        stringResource(
                            R.string.filter_details, row.shortId, row.fields.text.ifBlank { "—" },
                            row.fields.tags.joinToString(" · ").ifEmpty { "—" },
                        ),
                        Modifier.padding(top = 12.dp),
                    )
                }
            },
            dismissButton = {
                TextButton(enabled = !busy, onClick = ::dismiss) { Text(stringResource(R.string.cancel)) }
            },
            confirmButton = {
                TextButton(enabled = !busy && failure == null, onClick = {
                    busy = true
                    scope.launch {
                        try {
                            withContext(Dispatchers.IO) { Core.call("host_filter_delete", row.reference()) }
                            deleting = null
                            refresh++
                            onDeleted(row)
                        } catch (error: Exception) {
                            failure = error.filterError()
                        } finally {
                            busy = false
                        }
                    }
                }) { Text(stringResource(R.string.delete_selection), color = Tokens.danger) }
            },
        )
    }
}

@Composable
private fun FilterEditor(
    draft: FilterDraft,
    query: String,
    currentTags: List<String>,
    onBack: () -> Unit,
    onSaved: (VaultFilter) -> Unit,
) {
    var fields by remember(draft) { mutableStateOf(draft.original?.fields ?: FilterFields("", query, currentTags)) }
    var picking by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<Int?>(null) }
    val scope = rememberCoroutineScope()
    if (picking) {
        TagPickerPage(fields.tags, onBack = { picking = false }, vaultId = draft.vaultId) {
            fields = fields.copy(tags = it)
            failure = null
        }
        return
    }
    val close = { if (!saving) onBack() }
    BackHandler(onBack = close)
    Page(top = {
        TopBar(
            stringResource(if (draft.original == null) R.string.filter_new else R.string.filter_edit_title),
            left = { BackButton(close, tag = "filter_cancel") },
            actions = {
                TextButton(enabled = !saving, modifier = Modifier.testTag("filter_save"), onClick = {
                    val snapshot = fields
                    failure = snapshot.error()
                    if (failure == null) {
                        saving = true
                        scope.launch {
                            try {
                                val id = withContext(Dispatchers.IO) { Core.call("host_filter_save", draft.request(snapshot)) as String }
                                onSaved(VaultFilter(draft.vaultId, id, snapshot))
                            } catch (error: Exception) {
                                failure = error.filterError()
                            } finally {
                                saving = false
                            }
                        }
                    }
                }) { Text(stringResource(R.string.save)) }
            },
        )
    }) {
        failure?.let { Text(stringResource(it), Modifier.padding(horizontal = 16.dp), color = Tokens.danger) }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
            GroupedList {
                FormField(fields.name, { fields = fields.copy(name = it); failure = null },
                    stringResource(R.string.name), "filter_name", readOnly = saving)
                FormField(fields.text, { fields = fields.copy(text = it); failure = null },
                    stringResource(R.string.filter_query), "filter_text", readOnly = saving)
                GroupedRow(
                    stringResource(R.string.pick_tags), "filter_tags", Icons.Filled.Sell,
                    value = fields.tags.size.toString(), divider = false, enabled = !saving,
                ) { picking = true }
            }
            if (fields.tags.isNotEmpty()) Text(fields.tags.joinToString(" · "), Modifier.padding(16.dp))
            if (remember(fields.text) { VaultQuery(fields.text).unsupported }) {
                Text(stringResource(R.string.filter_unsupported), Modifier.padding(16.dp), color = Tokens.textSecondary)
            }
            Text(
                stringResource(R.string.filter_disclosure), Modifier.padding(16.dp),
                color = Tokens.textSecondary, style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
}
