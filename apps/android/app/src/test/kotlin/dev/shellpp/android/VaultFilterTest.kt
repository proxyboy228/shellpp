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
        assertEquals(" web ", input.getString("text"))
        assertEquals("[\"two words\",\"a,b\"]", input.getJSONArray("tags").toString())
        assertEquals("", hostSearch("", original).getString("text"))
        val cleared = hostSearch(" web ", null)
        assertFalse(cleared.has("tags"))
        assertEquals("web", cleared.getString("text"))
        assertEquals(2, cleared.getJSONArray("types").length())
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
    }

    @Test
    fun unavailableDesktopPredicatesNeverSilentlyBecomeLiteralSearches() {
        for (text in listOf("since:2025-01-03", "-before:2026-01-01", "is:recent", "tag:a IS:favorite,connected", "-is:unknown")) {
            val parsed = VaultQuery(text)
            assertTrue(text, parsed.unsupported)
            assertTrue(findHosts(text, original, parsed).isEmpty())
        }
        assertFalse(VaultQuery("2001:db8::1").unsupported)
        assertFalse(VaultQuery("-is:duplicate is:new,unconfigured").unsupported)
        assertFalse(VaultQuery("is:group").unsupported)
        assertTrue(VaultQuery("is:group tag:web").unsupported)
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
