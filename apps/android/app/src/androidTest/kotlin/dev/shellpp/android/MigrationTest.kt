package dev.shellpp.android

import android.content.Intent
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.util.UUID

/** Run only after replacing M1 in the disposable migration package. */
@RunWith(AndroidJUnit4::class)
class MigrationTest {
    @Test
    fun savedCredentialAndHostTrustSurviveTheUpgrade() {
        assumeTrue(
            InstrumentationRegistry.getInstrumentation().targetContext.packageName ==
                "io.github.proxyboy228.shellpp.run21migration",
        )
        E2e.awaitEngine()
        assertFalse("M1 vault must already exist", Core.lockStatus().firstRun)
        E2e.launch()
        E2e.type("unlock_password", E2e.vaultPassword)
        E2e.click("unlock")
        E2e.openHosts()
        assertTrue("saved M1 server key", Core.array("known_hosts_list").length() > 0)
        // M1 had keys_list but no key generation, import or sync commands.
        // Confirm the upgraded vault accepts a new key and reopens it below.
        generateKey(
            JSONObject().put("label", "Upgrade key").put("kind", "ed25519").put("save_passphrase", false),
            charArrayOf(),
        )
        E2e.click("group_E2E servers")
        E2e.connectTo("E2E host")
        // No password injection, no automatic host key acceptance, no test extras.
        assertTrue("session reopened without new credentials or trust prompts", E2e.waitForTerminal(60_000) {
            rows -> rows.any { it.trimEnd().endsWith("$") || it.trimEnd().endsWith("#") }
        })
        val marker = "run21-" + UUID.randomUUID().toString().take(8)
        E2e.typeInTerminal("echo $marker\r")
        assertTrue("the upgraded connection ran a command", E2e.waitForTerminal(30_000) {
            rows -> rows.count { it.contains(marker) } >= 2
        })
    }
}

/** A fresh process in the same disposable package after MigrationTest. */
@RunWith(AndroidJUnit4::class)
class MobileFlowsTest {
    @Test
    fun upgradedVaultSupportsKeysSearchAndResume() {
        val context = E2e.instrumentation.targetContext
        assumeTrue(context.packageName == "io.github.proxyboy228.shellpp.run21migration")
        E2e.awaitEngine()
        assertFalse(Core.lockStatus().firstRun)
        E2e.ensureUnlocked()
        val keys = Core.array("keys_list")
        assertTrue("new key saved after upgrade", (0 until keys.length()).any {
            keys.getJSONObject(it).optString("label") == "Upgrade key"
        })
        val host = records(
            JSONObject().put("types", JSONArray().put("host")).put("scope", JSONObject().put("kind", "all")),
        ).single { it.title == "E2E host" }
        val intent = Intent(context, TerminalActivity::class.java)
            .putExtra(TerminalActivity.EXTRA_VAULT_ID, host.vaultId)
            .putExtra(TerminalActivity.EXTRA_RECORD_ID, host.id)
            .putExtra(TerminalActivity.EXTRA_ADDRESS, host.address)
            .putExtra(TerminalActivity.EXTRA_TITLE, host.title)
        TerminalPrefs.of(context).edit().putBoolean(TerminalPrefs.DOUBLE_ROW, true).apply()
        ActivityScenario.launch<TerminalActivity>(intent).use { scenario ->
            assertTrue("SSH prompt", E2e.waitForTerminal(60_000) {
                rows -> rows.any { it.trimEnd().endsWith("$") || it.trimEnd().endsWith("#") }
            })
            E2e.find("extra_keys_second")
            var session = 0L
            scenario.onActivity { session = it.session }
            val needle = "target-" + UUID.randomUUID().toString().take(6)
            E2e.typeInTerminal("echo $needle; sleep 2; seq 1 250; echo resumed-21\r")
            scenario.moveToState(Lifecycle.State.CREATED)
            Thread.sleep(500)
            FrameTiming.reset()
            Thread.sleep(3_000)
            assertEquals("no terminal snapshots while stopped", 0L, FrameTiming.report()["snapshots"])
            scenario.moveToState(Lifecycle.State.RESUMED)
            assertTrue("catch up on resume", E2e.waitForTerminal(20_000) {
                rows -> rows.any { it.trimEnd() == "resumed-21" }
            })
            scenario.recreate()
            scenario.onActivity { assertEquals("same session after recreation", session, it.session) }
            E2e.click("session_plus")
            E2e.clickText("Find in terminal")
            E2e.type("terminal_search", needle)
            assertTrue("command and its output", E2e.hasText("2/2", 10_000))
            assertTrue("scrollback reached", E2e.waitForTerminal(10_000) { rows -> rows.any { it.contains(needle) } })
            E2e.click("terminal_previous")
            assertTrue("previous match", E2e.hasText("1/2", 10_000))
            E2e.click("terminal_next")
            assertTrue("next match", E2e.hasText("2/2", 10_000))
            E2e.click("terminal_close_search")
            E2e.clickText("Jump to latest")
            assertTrue("latest output visible again", E2e.waitForTerminal(10_000) {
                rows -> rows.any { it.trimEnd() == "resumed-21" }
            })
            // Fill the 2,000-line scrollback. The command echo must be gone.
            val anchor = "scroll-" + UUID.randomUUID().toString().take(6)
            E2e.typeInTerminal("seq 1 2500; echo $anchor; seq 1 250; echo filled-21\r")
            assertTrue("history filled", E2e.waitForTerminal(20_000) {
                rows -> rows.any { it.trimEnd() == "filled-21" }
            })
            E2e.click("session_plus")
            E2e.clickText("Find in terminal")
            E2e.type("terminal_search", anchor)
            assertTrue("only the output remains", E2e.hasText("1/1", 10_000))
            fun waitForAnchor(after: Long): SearchHit {
                val deadline = android.os.SystemClock.elapsedRealtime() + 15_000
                while (android.os.SystemClock.elapsedRealtime() < deadline) {
                    var found: SearchHit? = null
                    scenario.onActivity { activity ->
                        val terminal = activity.terminal
                        val frame = terminal.screen ?: return@onActivity
                        val current = terminal.searchHit ?: return@onActivity
                        assertTrue("no stale highlights", current.matches(frame))
                        if (current.evicted <= after) return@onActivity
                        val row = current.startLine - frame.history + frame.scrollOffset
                        if (row in 0 until frame.rows && frame.logicalLines().any { it.contains(anchor) }) {
                            found = current
                        }
                    }
                    found?.let { return it }
                    Thread.sleep(100)
                }
                error("Could not locate highlighted search result")
            }
            val old = waitForAnchor(-1L)
            // Simulate arriving output while focus stays on the search field.
            Native.text(session, "seq 1 5\r", false, false)
            val fresh = waitForAnchor(old.evicted)
            assertEquals("same absolute line", old.evicted + old.startLine, fresh.evicted + fresh.startLine)
            E2e.click("terminal_close_search")
            // Repeated Activity stops must keep the session and resume the screen pump.
            repeat(2) { pass ->
                scenario.moveToState(Lifecycle.State.CREATED)
                Thread.sleep(500)
                FrameTiming.reset()
                Native.text(session, "echo stop-$pass\r", false, false)
                Thread.sleep(750)
                assertEquals(0L, FrameTiming.report()["snapshots"])
                scenario.moveToState(Lifecycle.State.RESUMED)
                scenario.onActivity { assertEquals(session, it.session) }
                assertTrue("resumed after repeated stops", E2e.waitForTerminal(15_000) {
                    rows -> rows.any { it.trimEnd() == "stop-$pass" }
                })
            }
            // Lock in the background. Resuming must route to the unlock UI
            // without briefly enabling any of the stopped terminal views.
            scenario.moveToState(Lifecycle.State.CREATED)
            Thread.sleep(500)
            E2e.app.setLock(LockStatus.from(Core.obj("lock")))
            assertFalse(Core.lockStatus().unlocked)
            FrameTiming.reset()
            // The locked terminal finishes during onStart. Request the same
            // session through the normal intent path instead of waiting for
            // ActivityScenario to reach a state it deliberately never holds.
            context.startActivity(
                Intent(context, TerminalActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
                    .putExtra(TerminalActivity.EXTRA_SESSION, session),
            )
            E2e.find("unlock_password", 20_000)
            assertTrue(E2e.terminalLines().isEmpty())
            assertEquals(0L, FrameTiming.report()["snapshots"])
            E2e.type("unlock_password", E2e.vaultPassword)
            E2e.click("unlock")
            E2e.find("tab_vaults", 60_000)
        }
    }
}
