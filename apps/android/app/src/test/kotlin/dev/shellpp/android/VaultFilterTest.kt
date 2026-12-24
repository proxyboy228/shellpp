package dev.shellpp.android

import org.json.JSONArray
import org.json.JSONObject

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VaultFilterTest {
    private val fields = FilterFields("East", " web ", listOf("two words", "a,b"))
    private val original = VaultFilter.read("vault", fields.json().put("record_id", "row"))

    @Test
    fun namedSearchWithTagsKeepsLiteralsAndDoesNotIncludeGroupsOrLocalToggleNames() {
        val input = hostSearch(original.fields.text, original)
        assertEquals("vault", input.getString("vault_id"))
        assertEquals("all", input.getJSONObject("scope").getString("kind"))
        assertEquals("[\"host\"]", input.getJSONArray("types").toString())
        assertEquals(" web ", input.getString("text"))
        assertEquals("[\"two words\",\"a,b\"]", input.getJSONArray("tags").toString())
        assertFalse(hostSearch("", original).has("text"))
        val cleared = hostSearch(" web ", null)
        assertFalse(cleared.has("tags"))
        assertEquals("web", cleared.getString("text"))
        assertEquals(2, cleared.getJSONArray("types").length())
    }

    @Test
    fun namedGroupSearchUsesTheWholePhraseAndExcludesGroupsForTagsAndStructuredTerms() {
        val filter = original.copy(fields = FilterFields("Servers", "Production", emptyList()))
        val group = Record(JSONObject().put("type", "group").put("data", JSONObject().put("name", "EU Production Servers")))
        val input = hostSearch("Production", filter)
        assertEquals("[\"host\",\"group\"]", input.getJSONArray("types").toString())
        assertEquals("Production", input.getString("text"))
        assertTrue(VaultQuery("Production").matches(group, emptyMap()))
        assertTrue(VaultQuery(" production SERVERS ").matches(group, emptyMap()))
        assertFalse(VaultQuery("EU Servers").matches(group, emptyMap()))
        assertFalse(VaultQuery("Production -tag:dev").matches(group, emptyMap()))
        assertEquals("[\"host\"]", hostSearch("Production", original).getJSONArray("types").toString())
        assertEquals("[\"host\"]", hostSearch("group:prod", filter).getJSONArray("types").toString())
        val groups = hostSearch(" IS:GROUP ", filter)
        assertEquals("[\"group\"]", groups.getJSONArray("types").toString())
        assertFalse(groups.has("text"))
        assertTrue(VaultQuery("is:group").matches(group, emptyMap()))
        assertFalse(VaultQuery("is:group").matches(Record(JSONObject()), emptyMap()))
        assertTrue(findHosts("is:group", original, VaultQuery("is:group")).isEmpty())
    }

    @Test
    fun favoriteUsesOnlyAsciiCaseFoldingAndPreservesLookalikes() {
        val lookalikes = listOf("Favorıte", "Favorİte")
        assertTrue(isFavoriteTag("FAVORITE"))
        assertTrue(lookalikes.none(::isFavoriteTag))
        assertEquals(lookalikes + "Favorite", lookalikes.withFavorite(true))
        assertEquals(lookalikes, (lookalikes + "fAvOrItE").withFavorite(false))
        val host = Record(JSONObject().put("data", JSONObject().put("tags", JSONArray(lookalikes))))
        assertFalse(host.favorite)
        assertFalse(VaultQuery("is:favorite").matches(host, emptyMap()))
    }

    @Test
    fun namedQueriesUseDesktopTermsAlternativesAndInheritedSshFields() {
        val data = JSONObject().put("label", "Web").put("address", "one.example.org")
            .put("tags", JSONArray().put("Prod").put("Favorite")).put("notes", "Nightly backup")
            .put("os", JSONObject().put("distro", "Ubuntu"))
        val inherited = JSONObject().put("username", JSONObject().put("value", "Deploy"))
        val host = Record(JSONObject().put("data", data).put("path", JSONArray().put("parent").put("child"))
            .put("inherited", inherited))
        fun matches(query: String) = VaultQuery(query).matches(host, mapOf("parent" to "Servers", "child" to "EU"))
        assertTrue(matches("tag:prod port:22"))
        assertFalse(hostSearch("tag:prod port:22", original).has("text"))
        assertTrue(matches("web example -tag:archive group:servers user:dep protocol:ssh"))
        assertTrue(matches("note:back OS:ubuntu is:favorite tag:test,prod -is:ungrouped"))
        assertFalse(matches("tag:pro"))
        assertFalse(matches("port:2"))
        assertFalse(matches("address:web"))
        assertFalse(matches("web -group:eu"))
        assertFalse(matches("tag:"))
        inherited.put("port", JSONObject().put("value", 2222))
        assertTrue(matches("port:22,2222"))
        assertFalse(matches("port:22"))
        data.put("ssh", JSONObject().put("port", 1234))
        assertTrue(matches("port:1234"))
        assertFalse(matches("port:2222"))
    }

    @Test
    fun unavailableDesktopPredicatesNeverSilentlyBecomeLiteralSearches() {
        for (text in listOf("since:2025-01-03", "-before:2026-01-01", "is:recent", "tag:a IS:favorite,connected", "-is:duplicate")) {
            val parsed = VaultQuery(text)
            assertTrue(text, parsed.unsupported)
            assertTrue(findHosts(text, original, parsed).isEmpty())
        }
        assertTrue(VaultQuery("2001:db8::1").literal)
        assertFalse(VaultQuery("tag:prod port:22").unsupported)
        assertFalse(VaultQuery("is:favorite,ungrouped").unsupported)
    }

    @Test
    fun writesUseRecordIdentityAndExactOriginalEvenIfNamesAreDuplicated() {
        val sibling = original.copy(id = "01924657-778b-75d8-bacc-e36912345678")
        assertEquals("12345678", sibling.shortId)
        assertEquals(sibling.id, sibling.reference().getString("record_id"))
        val changed = fields.copy(text = "west", tags = emptyList())
        val create = FilterDraft("vault", null).request(changed)
        assertFalse(create.has("expected"))
        assertFalse(create.has("record_id"))
        assertEquals("vault", create.getString("vault_id"))
        val edit = FilterDraft("vault", original).request(changed)
        val delete = original.reference()
        for (request in listOf(edit, delete)) {
            assertEquals("vault", request.getString("vault_id"))
            assertEquals("row", request.getString("record_id"))
            val expected = request.getJSONObject("expected")
            assertEquals(fields, VaultFilter.read("vault", expected.put("record_id", "row")).fields)
        }
        assertEquals("west", edit.getJSONObject("data").getString("text"))
        assertFalse(delete.has("data"))
        assertTrue(runCatching { FilterDraft("other", original) }.isFailure)
        assertFalse(original.toString().contains("two words"))
    }

    @Test
    fun limitsUseCodePointsForNamesAndUtf8BytesForQueryAndTags() {
        val valid = FilterFields("🌱".repeat(48), "я".repeat(512), List(32) { it.toString().padStart(32, '0') })
        assertNull(valid.error())
        assertEquals(R.string.filter_bad_name, valid.copy(name = valid.name + "!").error())
        assertEquals(R.string.filter_bad_name, valid.copy(name = " ").error())
        assertEquals(R.string.filter_bad_query, valid.copy(text = valid.text + "!").error())
        assertEquals(R.string.filter_bad_query, valid.copy(text = "one\ntwo").error())
        assertEquals(R.string.filter_bad_tags, valid.copy(tags = List(33) { "$it" }).error())
        assertEquals(R.string.filter_bad_tags, valid.copy(tags = listOf("я".repeat(513))).error())
        assertEquals(R.string.filter_no_query, valid.copy(text = " ", tags = emptyList()).error())
        assertNull(valid.copy(text = "").error())
        assertNull(valid.copy(tags = emptyList()).error())
    }
}
