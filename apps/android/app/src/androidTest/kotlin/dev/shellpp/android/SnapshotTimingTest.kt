package dev.shellpp.android

import android.content.Intent
import android.os.Bundle
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The screen snapshot's profile (plan of run 16, 3.3; D224): the terminal
 * floods with output (`seq`, a big file through `cat`) while the session
 * screen is seen, and the snapshot's and the drawing's times per frame are
 * reported as instrumentation status (`INSTRUMENTATION_STATUS: ...`) and held
 * to the frame budget on average. The numbers are the emulator's (x86_64 on
 * the computer), not the S25's.
 * `scripts\verify-android.ps1 -Emulator -Programs` runs it.
 */
@RunWith(AndroidJUnit4::class)
class SnapshotTimingTest {
    @get:Rule
    val permissions: GrantPermissionRule = GrantPermissionRule.grant(
        TerminalActivity.ACCESS_LOCAL_NETWORK,
        android.Manifest.permission.POST_NOTIFICATIONS,
    )

    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    @Before
    fun unlocked() = E2e.ensureUnlocked()

    private fun quickConnect(): Intent {
        val args = InstrumentationRegistry.getArguments()
        return Intent(instrumentation.targetContext, TerminalActivity::class.java)
            .putExtra(TerminalActivity.EXTRA_ADDRESS, args.getString("sshHost") ?: "10.0.2.2")
            .putExtra(TerminalActivity.EXTRA_PORT, args.getString("sshPort")?.toInt() ?: error("sshPort argument"))
            .putExtra(TerminalActivity.EXTRA_USERNAME, args.getString("sshUser") ?: error("sshUser argument"))
            .putExtra(TerminalActivity.EXTRA_TEST_PASSWORD, (args.getString("sshPassword") ?: error("sshPassword argument")).toByteArray())
            .putExtra(TerminalActivity.EXTRA_TEST_ACCEPT_HOST_KEY, true)
    }

    private fun ActivityScenario<TerminalActivity>.waitFor(
        what: String,
        timeoutMs: Long = 60_000,
        intervalMs: Long = 100,
        test: (Screen) -> Boolean,
    ): Screen {
        val deadline = android.os.SystemClock.elapsedRealtime() + timeoutMs
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            var frame: Screen? = null
            onActivity { frame = it.terminal.drawnScreen }
            frame?.let { if (test(it)) return it }
            Thread.sleep(intervalMs)
        }
        error("Timed out waiting for $what")
    }

    private fun connected(run: ActivityScenario<TerminalActivity>.() -> Unit) {
        var session = 0L
        try {
            ActivityScenario.launch<TerminalActivity>(quickConnect()).use { s ->
                s.waitFor("a prompt") { frame ->
                    frame.logicalLines().any { it.trimEnd().endsWith("$") || it.trimEnd().endsWith("#") }
                }
                s.onActivity { session = it.session }
                // Wait out the activity's deferred resize before measuring.
                Thread.sleep(500)
                var size = 0 to 0
                s.onActivity { size = it.terminal.size() }
                s.waitFor("settled window") { (it.cols to it.rows) == size }
                run(s)
            }
        } finally {
            FrameTiming.reset()
            if (session != 0L) {
                Native.close(session)
                instrumentation.runOnMainSync { E2e.app.forget(session) }
            }
        }
    }

    private fun ActivityScenario<TerminalActivity>.type(command: String) {
        onActivity { it.terminal.typeText("$command\r") }
    }

    private fun ActivityScenario<TerminalActivity>.flood(
        name: String,
        command: String,
        lastLine: String,
        during: () -> Unit = {},
    ) {
        val marker = "flood-$name-done"
        // Process-wide ART allocation counter, including test polling and UI.
        fun allocated() = android.os.Debug.getRuntimeStat("art.gc.bytes-allocated")?.toLongOrNull()
        FrameTiming.reset(percentiles = true)
        val before = allocated()
        val started = android.os.SystemClock.elapsedRealtime()
        lateinit var report: Map<String, Long>
        try {
            type("$command && echo $marker")
            during()
            val end = waitFor("$name completion marker", 600_000, 200) { frame ->
                frame.scrollOffset == 0 && marker in frame.logicalLines()
            }
            val lines = end.logicalLines()
            assertTrue("$name final line precedes marker", lines.getOrNull(lines.indexOf(marker) - 1) == lastLine)
        } finally {
            // Emit the partial profile even on a timeout or data mismatch.
            val elapsed = android.os.SystemClock.elapsedRealtime() - started
            val after = allocated()
            // Do not sample between releasing the pump and finishing onDraw.
            instrumentation.runOnMainSync { report = FrameTiming.report() }
            val status = Bundle()
            if (after != null && before != null && after >= before) status.putLong("$name.artAllocatedBytes", after - before)
            for ((key, value) in report) status.putLong("$name.$key", value)
            status.putLong("$name.seconds", elapsed / 1000)
            status.putLong("$name.markerDetectionMs", elapsed)
            instrumentation.sendStatus(0, status)
        }
        assertTrue("$name: stable window ($report)", report.getValue("resizes") == 0L)
        assertTrue("$name: frames drawn ($report)", report.getValue("snapshots") > 0 && report.getValue("draws") > 0)
        assertTrue("$name: multiple fresh frames ($report)", report.getValue("freshFrames") > 1)
        assertTrue("$name: at most one snapshot pending ($report)", report.getValue("snapshots") <= report.getValue("freshFrames") + 1)
        assertTrue("$name: the snapshot within 2 ms on average ($report)", report.getValue("snapshotAvgUs") <= SNAPSHOT_BUDGET_US)
        assertTrue("$name: the drawing within 8 ms on average ($report)", report.getValue("drawAvgUs") <= DRAW_BUDGET_US)
    }

    @Test
    fun seq() = connected {
        flood("seq", "seq 1 300000", "300000")
    }

    @Test
    fun cat() = connected {
        val suffix = " the quick brown fox jumps over the lazy dog 0123456789"
        type("f=\$(mktemp) && seq 1 200000 | sed 's/$/${suffix}/' > \"\$f\" && echo file-ready")
        waitFor("cat input file") { "file-ready" in it.logicalLines() }
        flood("cat", "cat \"\$f\"", "200000$suffix")
    }

    @Test
    fun scroll() = connected {
        type("seq 1 4000 && echo history-ready")
        val full = waitFor("full history") {
            it.history == 2000 && it.evicted > 0 && "history-ready" in it.logicalLines()
        }
        // Pace the bursts so even a fast host receives output while scrolled.
        val command = "for i in \$(seq 1 80); do seq 1 200; sleep 0.05; done"
        flood("scroll", command, "200") {
            waitFor("incoming output", intervalMs = 25) { it.evicted >= full.evicted + 200 }
            onActivity { it.terminal.scrollByLines(700) }
            val up = waitFor("scroll into history", intervalMs = 25) { it.scrollOffset > 0 }
            waitFor("more output while reading history", intervalMs = 25) {
                it.scrollOffset > 0 && it.evicted >= up.evicted + 200
            }
            onActivity { it.terminal.jumpToLatest() }
            val resumed = waitFor("jump to latest", intervalMs = 25) { it.scrollOffset == 0 }
            waitFor("live output after the jump", intervalMs = 25) {
                it.scrollOffset == 0 && it.evicted >= resumed.evicted + 200
            }
        }
    }

    private companion object {
        const val SNAPSHOT_BUDGET_US = 2_000L
        const val DRAW_BUDGET_US = 8_000L
    }
}
