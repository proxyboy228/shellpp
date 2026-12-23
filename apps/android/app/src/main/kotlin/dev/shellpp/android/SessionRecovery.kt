package dev.shellpp.android

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.json.JSONObject

/** A dropped session without a countdown may have automatic reconnect disabled. */
internal fun JSONObject.sessionState(): String {
    val state = optString("state")
    return if (state == "dropped" && !isNull("reconnectIn")) "reconnecting" else state
}

internal enum class RecoveryReason(val label: Int) {
    Resume(R.string.sessions_after_return),
    Network(R.string.sessions_network_changed),
    Offline(R.string.sessions_network_lost),
}

internal enum class RecoveryStatus(val label: Int, val attention: Boolean = false) {
    Connected(R.string.session_connected),
    Recovered(R.string.session_recovered),
    Connecting(R.string.session_connecting),
    Retrying(R.string.session_reconnecting),
    Dropped(R.string.session_dropped, true),
    Failed(R.string.session_failed, true),
    Ended(R.string.session_ended, true),
    Password(R.string.session_needs_password, true),
    Passphrase(R.string.session_needs_passphrase, true),
    Username(R.string.session_needs_username, true),
    HostKey(R.string.session_check_host_key, true),
    ChangedKey(R.string.host_key_changed, true),
    Input(R.string.session_needs_input, true),
    Unknown(R.string.session_unknown, true),
}

/** Never keep a prompt body, username, terminal output or error in the summary. */
internal data class RecoveryRow(val status: RecoveryStatus, val dropped: Boolean) {
    companion object {
        fun from(view: JSONObject, wasDropped: Boolean = false): RecoveryRow {
            val state = view.sessionState()
            val dropped = wasDropped || state == "dropped" || state == "reconnecting" ||
                view.optBoolean("reconnectInProgress")
            val status = when (view.optJSONObject("prompt")?.optString("kind")) {
                "password" -> RecoveryStatus.Password
                "passphrase" -> RecoveryStatus.Passphrase
                "username" -> RecoveryStatus.Username
                "host_key_unknown" -> RecoveryStatus.HostKey
                "host_key_changed" -> RecoveryStatus.ChangedKey
                null -> when (state) {
                    "connected" -> if (dropped) RecoveryStatus.Recovered else RecoveryStatus.Connected
                    "connecting" -> if (dropped) RecoveryStatus.Retrying else RecoveryStatus.Connecting
                    "reconnecting" -> RecoveryStatus.Retrying
                    "dropped" -> RecoveryStatus.Dropped
                    "failed" -> RecoveryStatus.Failed
                    "ended" -> RecoveryStatus.Ended
                    else -> RecoveryStatus.Unknown
                }
                else -> RecoveryStatus.Input
            }
            return RecoveryRow(status, dropped)
        }
    }
}

internal data class RecoverySummary(val reason: RecoveryReason, val rows: Map<Long, RecoveryRow>) {
    val attention = rows.values.count { it.status.attention }
    val connected = rows.values.count { it.status == RecoveryStatus.Connected || it.status == RecoveryStatus.Recovered }
    val recovered = rows.values.count { it.status == RecoveryStatus.Recovered }
}

/**
 * Main-thread observer. Track only sessions open at the interruption, including
 * transitions while no activity is collecting events. A network callback alone
 * cannot tell whether an SSH connection survived or a new one succeeded.
 */
internal class SessionRecovery {
    private val current = MutableStateFlow<RecoverySummary?>(null)
    val summary: StateFlow<RecoverySummary?> = current
    private var offline = false

    fun begin(reason: RecoveryReason, views: Map<Long, JSONObject>) {
        // A stop/start can happen between loss and availability. Keep the
        // loss visible even if the SSH layer still reports the old connection.
        if (reason != RecoveryReason.Resume) offline = reason == RecoveryReason.Offline
        val previous = current.value
        val rows = views.mapValues { (id, view) ->
            // A handover can report loss and availability either side of a retry.
            val prior = previous?.rows?.get(id)
            val handover = previous?.reason == RecoveryReason.Offline && reason == RecoveryReason.Network
            val keepDrop = prior?.dropped == true && (prior.status != RecoveryStatus.Recovered || handover)
            RecoveryRow.from(view, keepDrop)
        }
        val cause = if (offline) RecoveryReason.Offline else reason
        current.value = if (rows.isEmpty()) null else RecoverySummary(cause, rows)
    }

    fun update(id: Long, view: JSONObject) {
        val before = current.value ?: return
        val row = before.rows[id] ?: return
        val next = RecoveryRow.from(view, row.dropped)
        if (row != next) current.value = before.copy(rows = before.rows + (id to next))
    }

    fun forget(id: Long) {
        val before = current.value ?: return
        val rows = before.rows - id
        current.value = if (rows.isEmpty()) null else before.copy(rows = rows)
    }

    fun dismiss() {
        current.value = null
    }
}
