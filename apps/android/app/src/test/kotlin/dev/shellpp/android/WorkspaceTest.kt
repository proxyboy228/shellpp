package dev.shellpp.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkspaceTest {
    @Test
    fun workspaceTicketIsOneUseAndExpiresOnLockOrNewSelection() {
        val handoff = WorkspaceHandoff()
        val host = Record(row("db").getJSONObject("host"))
        val old = handoff.prepare(listOf(host))
        val current = handoff.prepare(listOf(host))
        assertNull(handoff.take(old))
        assertEquals(listOf(host), handoff.take(current))
        assertNull(handoff.take(current))
        val pending = handoff.prepare(listOf(host))
        handoff.clear()
        assertNull(handoff.take(pending))
    }

    private fun row(id: String, kind: String = "ssh", vault: String = "v"): JSONObject {
        val link = JSONObject().put("vault_id", vault).put("record_id", id)
        val data = JSONObject().put("label", "Host $id").put("address", "example.org")
        return JSONObject().put("kind", kind).put("tab", 1).put("link", link)
            .put("host", JSONObject(link.toString()).put("type", "host").put("data", data))
    }

    @Test
    fun onlyExplicitlyChosenSshLinksOpenOnceInLayoutOrder() {
        val missing = row("missing").put("name", "former.example").also { it.remove("host") }
        val mismatch = row("wrong").also { it.getJSONObject("host").put("record_id", "another") }
        val input = JSONArray().put(row("db")).put(row("web")).put(row("db")).put(row("other"))
            .put(missing).put(row("old", "telnet")).put(row("local", "desktop"))
            .put(row("remote", vault = "different")).put(mismatch)
        val rows = workspaceRows("v", JSONObject().put("rows", input))
        assertTrue(workspaceTargets(rows, emptySet()).isEmpty())
        assertEquals("former.example", rows[4].savedName)
        assertNull(rows[4].host)
        assertTrue(rows.drop(4).all { it.target == null })
        val chosen = setOf("web", "db", "missing", "old", "local", "remote", "another")
        assertEquals(listOf("db", "web"), workspaceTargets(rows, chosen).map { it.id })
    }

    @Test
    fun searchCombinesSessionNameProtocolAndExactNumber() {
        assertTrue(matchesSession("  Москва sFtP #7", "МОСКВА 2", 7, true))
        assertTrue(matchesSession("SSH web", "Web server", 45, false))
        assertFalse(matchesSession("ssh", "Web server", 45, true))
        assertFalse(matchesSession("#4", "Web server", 45, false))
        assertTrue(matchesSession("", "Web server", 45, true))
    }

    @Test
    fun editingAKeyGroupKeepsTapOrderAndCapsAtFour() {
        val original = listOf("esc", "ctrl", "tab", "enter")
        assertEquals(original, XKey.toggle(original, "shift"))
        val three = XKey.toggle(original, "ctrl")
        assertEquals(three, XKey.toggle(three, "unknown"))
        assertEquals(listOf("esc", "tab", "enter", "ctrl"), XKey.toggle(three, "ctrl"))
    }

    @Test
    fun eachTransferHasOneStatusFilter() {
        val states = mapOf(
            "queued" to TransferGroup.Active, "running" to TransferGroup.Active,
            "done" to TransferGroup.Finished, "cancelled" to TransferGroup.Finished,
            "failed" to TransferGroup.Failed,
        )
        for ((state, expected) in states) {
            val transfer = JSONObject().put("state", state)
            assertEquals(listOf(TransferGroup.All, expected), TransferGroup.entries.filter { it.includes(transfer) })
        }
    }
}
