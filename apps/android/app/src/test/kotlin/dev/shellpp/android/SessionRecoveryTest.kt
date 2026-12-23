package dev.shellpp.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class SessionRecoveryTest {
    private val recovery = SessionRecovery()
    private val summary get() = requireNotNull(recovery.summary.value)
    private fun view(state: String) = JSONObject().put("state", state)
    private fun prompt(kind: String) = view("connecting").put(
        "prompt", JSONObject().put("kind", kind).put("prompt", "server text").put("username", "private user"),
    )

    @Test
    fun backgroundDropAndReconnectAreDifferentFromSurvivalAndFirstConnection() {
        recovery.begin(
            RecoveryReason.Resume,
            mapOf(1L to view("connected"), 2L to view("connected"), 3L to view("connecting")),
        )
        recovery.update(1, view("dropped").put("reconnectIn", 2))
        assertEquals(RecoveryStatus.Retrying, summary.rows.getValue(1).status)
        recovery.update(1, prompt("password"))
        assertEquals(1, summary.attention)
        recovery.update(1, view("connecting"))
        recovery.update(1, view("connected"))
        recovery.update(1, view("connected"))
        recovery.update(3, view("connected"))
        assertEquals(3, summary.connected)
        assertEquals(0, summary.attention)
        assertEquals(1, summary.recovered)
        assertEquals(RecoveryStatus.Recovered, summary.rows.getValue(1).status)
        assertEquals(RecoveryStatus.Connected, summary.rows.getValue(2).status)
        assertEquals(RecoveryStatus.Connected, summary.rows.getValue(3).status)
    }

    @Test
    fun firstObservationDuringRetryDistinguishesItFromAnInitialLogin() {
        recovery.begin(
            RecoveryReason.Resume,
            mapOf(1L to prompt("password").put("reconnectInProgress", true), 2L to prompt("password")),
        )
        assertEquals(2, summary.attention)
        recovery.update(1, view("connected"))
        recovery.update(2, view("connected"))
        assertEquals(1, summary.recovered)
        assertEquals(RecoveryStatus.Recovered, summary.rows.getValue(1).status)
        assertEquals(RecoveryStatus.Connected, summary.rows.getValue(2).status)
    }

    @Test
    fun networkHandoverPreservesAnObservedRetryButNeverInventsOne() {
        val views = mapOf(1L to view("connected"))
        recovery.begin(RecoveryReason.Offline, views)
        recovery.update(1, view("dropped"))
        recovery.update(1, view("connected"))
        recovery.begin(RecoveryReason.Network, views)
        assertEquals(1, summary.recovered)
        recovery.begin(RecoveryReason.Resume, views)
        assertEquals(0, summary.recovered)
        recovery.begin(RecoveryReason.Network, views)
        assertEquals(0, summary.recovered)
    }

    @Test
    fun returningWhileOfflineDoesNotTreatAnOldConnectedStateAsNetworkAvailability() {
        val views = mapOf(1L to view("connected"))
        recovery.begin(RecoveryReason.Offline, views)
        recovery.dismiss()
        recovery.begin(RecoveryReason.Resume, views)
        assertEquals(RecoveryReason.Offline, summary.reason)
        recovery.begin(RecoveryReason.Network, views)
        assertEquals(RecoveryReason.Network, summary.reason)
        assertEquals(0, summary.recovered)
    }

    @Test
    fun aDropWithoutCountdownDoesNotPromiseAnotherAttempt() {
        val dropped = view("dropped").put("reconnectIn", JSONObject.NULL)
        assertEquals("dropped", dropped.sessionState())
        recovery.begin(
            RecoveryReason.Network,
            mapOf(1L to dropped, 2L to view("failed"), 3L to view("ended"), 4L to view("dropped").put("reconnectIn", 0)),
        )
        assertEquals(3, summary.attention)
        assertEquals(RecoveryStatus.Dropped, summary.rows.getValue(1).status)
        assertEquals(RecoveryStatus.Failed, summary.rows.getValue(2).status)
        assertEquals(RecoveryStatus.Ended, summary.rows.getValue(3).status)
        assertEquals(RecoveryStatus.Retrying, summary.rows.getValue(4).status)
    }

    @Test
    fun promptsTakePriorityWithoutCopyingTheirContents() {
        recovery.begin(RecoveryReason.Resume, mapOf(1L to view("connecting")))
        for ((kind, status) in mapOf(
            "password" to RecoveryStatus.Password, "passphrase" to RecoveryStatus.Passphrase,
            "host_key_changed" to RecoveryStatus.ChangedKey, "host_key_unknown" to RecoveryStatus.HostKey,
            "username" to RecoveryStatus.Username, "keyboard_interactive" to RecoveryStatus.Input,
        )) {
            recovery.update(1, prompt(kind))
            assertEquals(1, summary.attention)
            assertEquals(status, summary.rows.getValue(1).status)
            assertFalse("server text" in summary.toString())
            assertFalse("private user" in summary.toString())
        }
    }

    @Test
    fun onlyExistingSessionsAreTrackedAndDismissalLastsUntilTheNextEvent() {
        recovery.begin(RecoveryReason.Resume, emptyMap())
        assertNull(recovery.summary.value)
        val views = mapOf(1L to view("connected"))
        recovery.begin(RecoveryReason.Resume, views)
        recovery.update(2, prompt("password"))
        assertEquals(setOf(1L), summary.rows.keys)
        recovery.forget(1)
        assertNull(recovery.summary.value)
        recovery.begin(RecoveryReason.Network, views)
        recovery.dismiss()
        recovery.update(1, view("dropped"))
        assertNull(recovery.summary.value)
    }
}
