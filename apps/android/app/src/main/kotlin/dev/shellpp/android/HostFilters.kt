package dev.shellpp.android

import org.json.JSONArray
import org.json.JSONObject

/** Same synchronized tag as the desktop. Editing goes through the host editor's revision-aware save. */
internal fun isFavoriteTag(tag: String) = tag.all { it.code < 128 } && tag.equals("Favorite", ignoreCase = true)

internal fun List<String>.withFavorite(enabled: Boolean): List<String> = when {
    !enabled -> filterNot(::isFavoriteTag)
    any(::isFavoriteTag) -> this
    else -> this + "Favorite"
}

internal val Record.favorite: Boolean
    get() {
        val tags = data.optJSONArray("tags") ?: return false
        return (0 until tags.length()).any { isFavoriteTag(tags.optString(it)) }
    }

internal enum class HostFilter(val title: Int) {
    Favorite(R.string.favorite), Connected(R.string.connected), Ungrouped(R.string.ungrouped), Tagged(R.string.tagged),
}

internal fun Record.matches(filters: Set<HostFilter>, connected: Set<String>) = filters.all {
    when (it) {
        HostFilter.Favorite -> favorite
        HostFilter.Connected -> id in connected
        HostFilter.Ungrouped -> data.text("group_id").isNullOrEmpty()
        HostFilter.Tagged -> (data.optJSONArray("tags")?.length() ?: 0) > 0
    }
}

/** The three literal fields of a vault filter (data-model 7.8). */
internal data class FilterFields(val name: String, val text: String, val tags: List<String>) {
    fun json(): JSONObject = JSONObject().put("name", name).put("text", text).put("tags", JSONArray(tags))

    fun error(): Int? = when {
        name.isBlank() || name.codePointCount(0, name.length) > 48 || name.any(Char::isISOControl) ->
            R.string.filter_bad_name
        text.isBlank() && tags.isEmpty() -> R.string.filter_no_query
        text.toByteArray().size > 1024 || text.any(Char::isISOControl) -> R.string.filter_bad_query
        tags.size > 32 || tags.sumOf { it.toByteArray().size } > 1024 ||
            tags.any { it.isBlank() || it.any(Char::isISOControl) } -> R.string.filter_bad_tags
        // The core checks tag uniqueness using the same folding rules as the search.
        else -> null
    }

    override fun toString() = "FilterFields(…)"
}

/** Keep the exact snapshot the user saw, including tag order, across sync and confirmation. */
internal data class VaultFilter(val vaultId: String, val id: String, val fields: FilterFields) {
    // UUIDv7 starts with a timestamp that nearby records can share.
    val shortId get() = id.takeLast(8)

    fun reference(): JSONObject = JSONObject().put("vault_id", vaultId).put("record_id", id)
        .put("expected", fields.json())

    companion object {
        fun read(vaultId: String, row: JSONObject): VaultFilter {
            val tags = row.getJSONArray("tags")
            return VaultFilter(
                vaultId, row.getString("record_id"),
                FilterFields(row.getString("name"), row.getString("text"), List(tags.length()) { tags.getString(it) }),
            )
        }
    }
}

internal class FilterDraft(val vaultId: String, val original: VaultFilter?) {
    init {
        require(original == null || original.vaultId == vaultId)
    }

    fun request(fields: FilterFields): JSONObject =
        (original?.reference() ?: JSONObject().put("vault_id", vaultId)).put("data", fields.json())
}

/** Gate filters that require desktop session or log data. Rust evaluates the query. */
internal class VaultQuery(text: String) {
    private val query = text.trim().lowercase()
    val unsupported = query != "is:group" && query.split(space).any { token ->
        val term = token.removePrefix("-")
        when (term.substringBefore(':', "")) {
            "since", "before" -> true
            "is" -> term.substringAfter(':').split(',').any { it !in supportedFlags }
            else -> false
        }
    }

    private companion object {
        val supportedFlags = setOf("all", "favorite", "ungrouped", "duplicate", "new", "unconfigured")
        val space = Regex("[\\s\\p{Z}]+")
    }
}

internal fun hostSearch(text: String, filter: VaultFilter?): JSONObject {
    if (filter != null) return JSONObject().put("vault_id", filter.vaultId)
        .put("text", text).put("tags", JSONArray(filter.fields.tags))
    val input = JSONObject().put("types", JSONArray().put("host").put("group"))
        .put("scope", JSONObject().put("kind", "all"))
    if (text.isNotBlank()) input.put("text", text.trim())
    return input
}

internal fun findHosts(text: String, filter: VaultFilter?, parsed: VaultQuery?): List<Record> {
    if (parsed?.unsupported == true) return emptyList()
    val request = hostSearch(text, filter)
    if (filter == null) return records(request)
    val rows = Core.array("host_search", request)
    return List(rows.length()) { Record(rows.getJSONObject(it)) }
}
