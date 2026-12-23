package dev.shellpp.android

import android.app.LocaleManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.os.LocaleList
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Only the disposable API 37 emulator fixture. No global locale, font or rotation settings. */
@RunWith(AndroidJUnit4::class)
@SdkSuppress(minSdkVersion = 33)
class MobileDisplayTest {
    private fun awaitGrid(
        scenario: ActivityScenario<TerminalActivity>,
        condition: (Int, Int) -> Boolean,
    ): Pair<Int, Int> {
        val deadline = android.os.SystemClock.elapsedRealtime() + 20_000
        var size = 0 to 0
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            var ready = false
            scenario.onActivity { activity ->
                val terminal = activity.terminal
                size = terminal.size()
                val snapshot = terminal.screen
                ready = snapshot != null && snapshot.cols == size.first && snapshot.rows == size.second &&
                    condition(size.first, size.second)
            }
            if (ready) return size
            Thread.sleep(150)
        }
        error("The view and native grid did not settle at the expected size. Last grid $size")
    }

    @Test
    fun russianUiRotationLargerFontAndScrollGesture() {
        val context = E2e.instrumentation.targetContext
        assumeTrue(context.packageName == "io.github.proxyboy228.shellpp.run21migration")
        val locale = requireNotNull(context.getSystemService(LocaleManager::class.java))
        val before = locale.applicationLocales
        try {
            locale.applicationLocales = LocaleList.forLanguageTags("ru")
            E2e.awaitEngine()
            assertFalse(Core.lockStatus().firstRun)
            E2e.ensureUnlocked()
            E2e.launch()
            E2e.find("tab_settings", 30_000)
            assertTrue("Russian navigation", E2e.hasText("Настройки"))
            E2e.openSettings()
            assertTrue("Russian settings", E2e.hasText("Язык"))
            E2e.openHosts()
            E2e.click("search_open")
            assertTrue("Russian search filters", E2e.hasText("Избранное"))
            E2e.hideKeyboard()
            E2e.click("search_close")
            val host = records(
                JSONObject().put("types", JSONArray().put("host")).put("scope", JSONObject().put("kind", "all")),
            ).single { it.title == "E2E host" }
            val prefs = TerminalPrefs.of(context)
            prefs.edit().putBoolean(TerminalPrefs.DOUBLE_ROW, true).putInt(TerminalPrefs.FONT, 11).apply()
            val intent = Intent(context, TerminalActivity::class.java)
                .putExtra(TerminalActivity.EXTRA_VAULT_ID, host.vaultId)
                .putExtra(TerminalActivity.EXTRA_RECORD_ID, host.id)
                .putExtra(TerminalActivity.EXTRA_ADDRESS, host.address)
                .putExtra(TerminalActivity.EXTRA_TITLE, host.title)
            ActivityScenario.launch<TerminalActivity>(intent).use { scenario ->
                assertTrue("SSH prompt", E2e.waitForTerminal(60_000) {
                    rows -> rows.any { it.trimEnd().endsWith("$") || it.trimEnd().endsWith("#") }
                })
                E2e.hideKeyboard()
                val portrait = awaitGrid(scenario) { cols, rows -> cols > 0 && rows > 0 }
                E2e.find("extra_keys_second")
                var session = 0L
                scenario.onActivity {
                    session = it.session
                    it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
                }
                awaitGrid(scenario) { cols, rows -> cols > portrait.first && rows < portrait.second }
                assertFalse("compact layout in landscape", E2e.has("extra_keys_second", 1_000))
                scenario.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT }
                awaitGrid(scenario) { cols, rows -> cols == portrait.first && rows == portrait.second }
                prefs.edit().putInt(TerminalPrefs.FONT, 18).apply()
                scenario.recreate()
                val larger = awaitGrid(scenario) { cols, rows -> cols < portrait.first && rows < portrait.second }
                scenario.onActivity { assertEquals(session, it.session) }
                E2e.typeInTerminal("seq 1 250; echo scroll-end\r")
                assertTrue("latest output", E2e.waitForTerminal(20_000) { lines -> lines.any { it.trimEnd() == "scroll-end" } })
                var from = 0f to 0f
                var to = 0f to 0f
                scenario.onActivity {
                    from = it.terminal.cellOnScreen(larger.first / 2, larger.second / 5)
                    to = it.terminal.cellOnScreen(larger.first / 2, larger.second * 4 / 5)
                }
                assertTrue("downward swipe", E2e.device.swipe(from.first.toInt(), from.second.toInt(), to.first.toInt(), to.second.toInt(), 30))
                E2e.clickText("В конец")
                assertTrue("returned to latest", E2e.waitForTerminal(10_000) { lines -> lines.any { it.trimEnd() == "scroll-end" } })
            }
        } finally {
            locale.applicationLocales = before
        }
    }
}
