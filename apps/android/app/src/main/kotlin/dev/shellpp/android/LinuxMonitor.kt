package dev.shellpp.android

import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Reconnects reuse the session id. Consent never carries to a new login. */
internal data class MonitorTarget(val session: Long, val login: Long) {
    companion object {
        fun forSession(active: Long, view: JSONObject?, terminal: Boolean, unlocked: Boolean): MonitorTarget? {
            if (!unlocked || !terminal || active <= 0 || view == null || view.optLong("id") != active ||
                view.optString("state") != "connected") return null
            val login = view.optLong("login")
            return if (login > 0) MonitorTarget(active, login) else null
        }
    }
}

internal data class MonitorPoint(val at: Long, val sample: JSONObject) {
    /** Ratios avoid multiplying KiB counters until display. Zero swap is legitimate. */
    fun fraction(field: String): Float? {
        if (field == "cpu") {
            val cpu = sample.optDouble("cpu")
            return if (cpu in 0.0..100.0) (cpu / 100).toFloat() else null
        }
        val pair = sample.optJSONArray(field) ?: return null
        val used = pair.optDouble(0)
        val total = pair.optDouble(1)
        return if (total.isFinite() && total > 0 && used in 0.0..total) (used / total).toFloat() else null
    }
}

/** At most one peak per column. Gaps remain visible after a pause. */
internal fun monitorTrend(history: List<MonitorPoint>, field: String, minutes: Int): FloatArray {
    val result = FloatArray(60) { -1f }
    val last = history.lastOrNull()?.at ?: return result
    for (point in history.asReversed()) {
        val age = last - point.at
        if (age >= minutes * 60_000L) break
        val index = 59 - (age / (minutes * 1_000L)).toInt()
        val fraction = point.fraction(field) ?: continue
        result[index] = maxOf(result[index], fraction)
    }
    return result
}

private enum class MonitorState { Ready, Running, Paused, Failed }

/** A cancelled effect can still be in a blocking JNI read. Keep its slot
 * until it actually returns, including across dialog or Activity recreation.
 * The UI thread owns the map and checks consent again after every wait. */
internal class MonitorReads {
    private class Slot(val lock: Mutex = Mutex(), var users: Int = 0)
    private val slots = mutableMapOf<Long, Slot>()

    suspend fun read(session: Long, allowed: () -> Boolean, request: () -> JSONObject?): JSONObject? {
        val slot = slots.getOrPut(session) { Slot() }
        slot.users++
        return try {
            slot.lock.withLock {
                if (!allowed()) return@withLock null
                withContext(Dispatchers.IO) { request() }
            }
        } finally {
            if (--slot.users == 0) slots.remove(session)
        }
    }
}

private val monitorReads = MonitorReads()

@Composable
internal fun LinuxMonitor(target: MonitorTarget, title: String, current: () -> Boolean, onClose: () -> Unit) {
    var state by remember(target) { mutableStateOf(MonitorState.Ready) }
    var run by remember(target) { mutableStateOf(0) }
    var seconds by remember(target) { mutableStateOf(5) }
    var minutes by remember(target) { mutableStateOf(5) }
    var history by remember(target) { mutableStateOf(emptyList<MonitorPoint>()) }
    val allowed by rememberUpdatedState(current)
    // Only the visible dialog owns this loop. Each read is already bounded in
    // Rust. Cancellation drops a pending result and never schedules a second read.
    LaunchedEffect(target, state, run) {
        if (state != MonitorState.Running) return@LaunchedEffect
        val started = run
        fun eligible() = started == run && state == MonitorState.Running && allowed()
        var first = true
        while (eligible()) {
            val sample = monitorReads.read(target.session, ::eligible) {
                runCatching { Native.linuxSnapshot(target.session, target.login, first)?.let(::JSONObject) }.getOrNull()
            }
            if (!eligible()) break
            if (sample == null) {
                state = MonitorState.Failed
                break
            }
            val now = SystemClock.elapsedRealtime()
            history = history.dropWhile { now - it.at >= 900_000L }.takeLast(899) + MonitorPoint(now, sample)
            first = false
            delay(seconds * 1000L)
        }
    }
    AlertDialog(
        onDismissRequest = onClose,
        title = {
            Column {
                Text(stringResource(R.string.linux_monitor))
                Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleSmall)
            }
        },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (state == MonitorState.Ready) Text(stringResource(R.string.monitor_consent))
                if (state == MonitorState.Failed) Text(stringResource(R.string.monitor_failed), color = Tokens.danger)
                if (state == MonitorState.Paused) Text(stringResource(R.string.monitor_paused))
                if (state == MonitorState.Running && history.isEmpty()) LinearProgressIndicator(Modifier.fillMaxWidth())
                if (history.isNotEmpty()) MonitorReadings(history, minutes)
                Text(stringResource(R.string.monitor_interval), style = MaterialTheme.typography.labelMedium)
                MonitorChoices(listOf(1, 2, 5, 10, 30), seconds, R.string.monitor_seconds) { seconds = it }
                if (history.isNotEmpty()) {
                    Text(stringResource(R.string.monitor_window), style = MaterialTheme.typography.labelMedium)
                    MonitorChoices(listOf(1, 5, 15), minutes, R.string.monitor_minutes) { minutes = it }
                }
            }
        },
        confirmButton = {
            val label = when (state) {
                MonitorState.Ready -> R.string.monitor_start
                MonitorState.Running -> R.string.monitor_pause
                MonitorState.Paused -> R.string.monitor_resume
                MonitorState.Failed -> R.string.retry
            }
            TextButton(
                onClick = {
                    run++
                    state = if (state == MonitorState.Running) MonitorState.Paused else MonitorState.Running
                },
                modifier = Modifier.testTag("monitor_toggle"),
            ) { Text(stringResource(label)) }
        },
        dismissButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.close)) } },
    )
}

@Composable
private fun MonitorChoices(values: List<Int>, selected: Int, label: Int, onSelect: (Int) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for (value in values) {
            FilterChip(selected == value, onClick = { onSelect(value) }, label = { Text(stringResource(label, value)) })
        }
    }
}

@Composable
private fun MonitorReadings(history: List<MonitorPoint>, minutes: Int) {
    val last = history.last()
    val sample = last.sample
    val accent = Tokens.accent
    val surface = Tokens.bgInput
    for ((field, label) in listOf("cpu" to "CPU", "memory" to "RAM", "swap" to "Swap", "root" to "/")) {
        val fraction = last.fraction(field)
        val ratio = fraction?.let { "%.1f%%".format(it * 100) } ?: "—"
        val pair = sample.optJSONArray(field)
        val amount = if (pair != null && fraction != null) {
            (0..1).joinToString(" / ") { humanSize((pair.getDouble(it) * 1024).toLong()) }
        } else ""
        Text("$label   $ratio   $amount", style = MaterialTheme.typography.labelMedium)
        val trend = remember(history, field, minutes) { monitorTrend(history, field, minutes) }
        Canvas(Modifier.fillMaxWidth().height(20.dp)) {
            drawRect(surface)
            val width = size.width / trend.size
            for ((i, value) in trend.withIndex()) {
                if (value < 0f) continue
                val height = maxOf(1f, size.height * value)
                drawRect(accent, Offset(i * width, size.height - height), Size(width * 0.85f, height))
            }
        }
    }
    val net = sample.optJSONArray("network")
    val rates = if (net == null) "—" else stringResource(
        R.string.monitor_rates, humanSize(net.getDouble(0).toLong()), humanSize(net.getDouble(1).toLong()),
    )
    val load = (0..2).joinToString(" · ") { "%.2f".format(sample.getJSONArray("load").getDouble(it)) }
    val rtt = if (sample.isNull("rtt")) "—" else stringResource(R.string.monitor_ms, sample.getDouble("rtt"))
    val uptime = sample.getLong("uptime")
    Text(stringResource(R.string.monitor_summary, rates, load, rtt, sample.getLong("reconnects"), uptime / 3600, uptime / 60 % 60),
        style = MaterialTheme.typography.bodySmall)
}
