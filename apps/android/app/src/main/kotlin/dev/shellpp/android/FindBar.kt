package dev.shellpp.android

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONArray

/** Inclusive cells in buffer coordinates. Reflow invalidates the positions. */
internal data class SearchHit(
    val count: Int, val index: Int, val truncated: Boolean, val delta: Int,
    val history: Int, val cols: Int, val startLine: Int, val startCol: Int, val endLine: Int, val endCol: Int,
    val evicted: Long, val rows: Int, val alternate: Boolean,
) {
    fun matches(screen: Screen): Boolean = screen.history == history && screen.cols == cols &&
        screen.evicted == evicted && screen.rows == rows && screen.alternateScreen == alternate

    fun span(above: Int, offset: Int, width: Int, row: Int): IntRange? {
        if (above != history || width != cols) return null
        val line = above - offset + row
        if (line !in startLine..endLine) return null
        return (if (line == startLine) startCol else 0)..(if (line == endLine) endCol else cols - 1)
    }

    companion object {
        fun parse(json: String): SearchHit? {
            val a = JSONArray(json)
            if (a.length() != 13) return null
            return SearchHit(
                a.getInt(0), a.getInt(1), a.getInt(2) != 0, a.getInt(3), a.getInt(4),
                a.getInt(5), a.getInt(6), a.getInt(7), a.getInt(8), a.getInt(9),
                a.getLong(10), a.getInt(11), a.getInt(12) != 0,
            )
        }
    }
}

/** Query and results live only in this session's open bar. Never sent to SSH. */
@Composable
internal fun FindBar(session: Long, view: TerminalView, close: () -> Unit) {
    var query by remember(session) { mutableStateOf("") }
    var requested by remember(session) { mutableStateOf(-1) }
    var hit by remember(session) { mutableStateOf<SearchHit?>(null) }
    var busy by remember(session) { mutableStateOf(false) }
    val focus = remember(session) { FocusRequester() }
    var revision by remember(session) { mutableStateOf(0) }
    DisposableEffect(view) {
        view.invalidateFind = {
            hit = null
            revision++
        }
        view.finding = true
        onDispose { view.invalidateFind = null; view.finding = false; view.searchHit = null }
    }
    LaunchedEffect(session) { focus.requestFocus() }
    LaunchedEffect(session, query, requested, revision) {
        if (query.isEmpty()) {
            hit = null
            busy = false
            view.searchHit = null
            return@LaunchedEffect
        }
        busy = true
        val text = query
        val index = requested
        if (hit == null) delay(180)
        // A cancelled query cannot scroll the terminal after it has closed.
        val result = withContext(Dispatchers.Default) {
            runCatching { SearchHit.parse(Native.search(session, text, index)) }.getOrNull()
        }
        hit = result
        busy = false
        view.showSearchHit(result)
    }
    fun step(by: Int) {
        val current = hit ?: return
        if (busy || current.count <= 0) return
        val next = (current.index + by + current.count) % current.count
        // A single match can have scrolled off screen since the last jump.
        if (requested == next) revision++ else requested = next
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        OutlinedTextField(
            value = query,
            onValueChange = {
                if (it.length <= 256) {
                    query = it
                    hit = null
                    requested = -1
                    view.searchHit = null
                }
            },
            modifier = Modifier.weight(1f).focusRequester(focus).testTag("terminal_search"),
            singleLine = true,
            label = { Text(stringResource(R.string.find_terminal), maxLines = 1) },
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { step(1) }),
        )
        val shown = hit
        if (query.isNotEmpty()) {
            Text(
                when {
                    busy -> "…"
                    shown == null -> "0"
                    else -> "${shown.index + 1}/${shown.count}" + if (shown.truncated) "+" else ""
                },
                modifier = Modifier.padding(start = 4.dp).testTag("terminal_matches"),
            )
        }
        IconButton(onClick = { step(-1) }, enabled = !busy && shown != null, modifier = Modifier.testTag("terminal_previous")) {
            Icon(Icons.Filled.KeyboardArrowUp, stringResource(R.string.previous_result))
        }
        IconButton(onClick = { step(1) }, enabled = !busy && shown != null, modifier = Modifier.testTag("terminal_next")) {
            Icon(Icons.Filled.KeyboardArrowDown, stringResource(R.string.next_result))
        }
        IconButton(onClick = close, modifier = Modifier.testTag("terminal_close_search")) {
            Icon(Icons.Filled.Close, stringResource(R.string.close))
        }
    }
}
