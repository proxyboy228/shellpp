package dev.shellpp.android

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class LinuxMonitorTest {
    @Test
    fun immediateResumeWaitsForCancelledReadAndRechecksConsent() = runBlocking {
        val reads = MonitorReads()
        val started = CompletableDeferred<Unit>()
        val release = CountDownLatch(1)
        val original = launch {
            reads.read(7, { true }) {
                started.complete(Unit)
                check(release.await(10, TimeUnit.SECONDS))
                JSONObject()
            }
        }
        withTimeout(5_000) { started.await() }
        original.cancel()
        var consent = true
        val obsolete = async(start = CoroutineStart.UNDISPATCHED) {
            reads.read(7, { consent }) { error("consent revoked while waiting") }
        }
        val resumed = async(start = CoroutineStart.UNDISPATCHED) {
            reads.read(7, { true }) {
                check(release.count == 0L)
                JSONObject().put("cpu", 20)
            }
        }
        try {
            assertTrue(obsolete.isActive && resumed.isActive)
            consent = false
            val other = withTimeout(5_000) { reads.read(8, { true }) { JSONObject() } }
            assertTrue(other != null)
        } finally {
            release.countDown()
        }
        assertNull(obsolete.await())
        assertEquals(20, resumed.await()?.getInt("cpu"))
    }

    @Test
    fun onlyActiveUnlockedSshAndTheOriginalLoginAreEligible() {
        val session = JSONObject().put("id", 7L).put("login", 1L).put("state", "connected")
        val target = MonitorTarget.forSession(7, session, terminal = true, unlocked = true)
        assertEquals(MonitorTarget(7, 1), target)
        assertNull(MonitorTarget.forSession(7, session, terminal = false, unlocked = true))
        assertNull(MonitorTarget.forSession(7, session, terminal = true, unlocked = false))
        assertNull(MonitorTarget.forSession(8, session, true, true))
        assertNull(MonitorTarget.forSession(7, null, true, true))
        assertNull(MonitorTarget.forSession(7, session.put("state", "dropped"), true, true))
        session.put("state", "connected").put("login", 2L)
        assertNotEquals(target, MonitorTarget.forSession(7, session, true, true))
    }

    @Test
    fun chartsKeepPeaksGapsAndTheSelectedWindow() {
        val points = listOf(0L to 1, 49_800L to 80, 50_000L to 30, 60_000L to 15)
            .map { (at, cpu) -> MonitorPoint(at, JSONObject().put("cpu", cpu)) }
        val minute = monitorTrend(points, "cpu", 1)
        assertEquals(0.8f, minute[49], 0.0001f)
        assertEquals(0.15f, minute[59], 0.0001f)
        assertEquals(2, minute.count { it >= 0 })
        assertEquals(3, monitorTrend(points, "cpu", 5).count { it >= 0 })
    }

    @Test
    fun unavailableCountersAreGapsNotZeros() {
        val sample = JSONObject()
            .put("memory", JSONArray(listOf(1024, 4096)))
            .put("swap", JSONArray(listOf(0, 0)))
            .put("root", JSONArray(listOf(3, 2)))
            .put("cpu", JSONObject.NULL)
        val point = MonitorPoint(0, sample)
        assertEquals(0.25f, point.fraction("memory"))
        assertNull(point.fraction("swap"))
        assertNull(point.fraction("root"))
        assertNull(point.fraction("cpu"))
    }
}
