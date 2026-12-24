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

/** Static clauses from desktop state/hosts_view.rs. Never treat unavailable predicates as literals. */
internal class VaultQuery(text: String) {
    private class Clause(token: String, ssh: Boolean) {
        val excluded = token.startsWith('-')
        private val raw = token.removePrefix("-")
        val key = raw.substringBefore(':', "").takeIf { it in keys }.orEmpty()
        val values = if (key.isEmpty()) listOf(raw) else raw.substringAfter(':').split(',').filter { it.isNotEmpty() }
        val structured = key.isNotEmpty() || (excluded && !(ssh && (raw.startsWith('p') || raw.startsWith('l'))))
    }

    private val query = text.trim().lowercase()
    private val clauses = query.split(space).filter { it.isNotEmpty() }.let { tokens ->
        val ssh = tokens.firstOrNull() == "ssh"
        tokens.map { Clause(it, ssh) }
    }
    // Groups match the complete phrase, whereas host fields may match separate words.
    val onlyGroups = query == "is:group"
    val showGroups = onlyGroups || (query.isNotEmpty() && clauses.none { it.structured })
    val needsGroups = clauses.any { it.key == "group" }
    val unsupported = !onlyGroups && clauses.any { clause ->
        clause.key == "since" || clause.key == "before" ||
            (clause.key == "is" && clause.values.any { it !in supportedFlags })
    }
    val literal = clauses.isEmpty() || clauses.singleOrNull()?.let { it.key.isEmpty() && !it.excluded } == true

    fun matches(host: Record, groupNames: Map<String, String>): Boolean {
        if (unsupported) return false
        if (host.isGroup) return onlyGroups || (showGroups && host.title.lowercase().contains(query))
        if (onlyGroups) return false
        val tags = host.data.optJSONArray("tags")
        val path = host.json.optJSONArray("path")
        fun String?.containsWord(value: String) = value.isNotEmpty() && this?.lowercase()?.contains(value) == true
        fun tagMatches(value: String, exact: Boolean) = (0 until (tags?.length() ?: 0)).any {
            val tag = tags?.optString(it)
            if (exact) tag?.lowercase() == value else tag.containsWord(value)
        }
        fun term(key: String, value: String): Boolean = when (key) {
            "tag" -> tagMatches(value, true)
            "port" -> {
                val port = host.data.optJSONObject("ssh")?.optInt("port", -1)?.takeIf { it >= 0 }
                    ?: host.inherited.optJSONObject("port")?.optInt("value", 22) ?: 22
                value.toIntOrNull() == port
            }
            "group" -> path != null && (0 until path.length()).any { groupNames[path.optString(it)].containsWord(value) }
            "user" -> host.username.containsWord(value)
            "address" -> host.address.containsWord(value)
            "protocol" -> value == if (host.protocol == "telnet" && host.data.optJSONObject("telnet") != null) "telnet" else "ssh"
            "note" -> host.data.text("notes").containsWord(value)
            "os" -> host.os?.text("family").containsWord(value) || host.os?.text("distro").containsWord(value)
            "is" -> when (value) {
                "all" -> true
                "favorite" -> host.favorite
                "ungrouped" -> (path?.length() ?: 0) == 0
                else -> false
            }
            else -> host.title.containsWord(value) || host.address.containsWord(value) ||
                host.username.containsWord(value) || tagMatches(value, false)
        }
        return clauses.all { clause ->
            clause.values.isNotEmpty() && clause.excluded != clause.values.any { term(clause.key, it) }
        }
    }

    private companion object {
        val keys = setOf("tag", "port", "group", "user", "address", "protocol", "note", "os", "is", "since", "before")
        val supportedFlags = setOf("all", "favorite", "ungrouped")
        val space = Regex("[\\s\\p{Z}]+")
    }
}

/** The core applies selected tags and single literal searches. Structured text is matched separately. */
internal fun hostSearch(text: String, filter: VaultFilter?, parsed: VaultQuery? = filter?.let { VaultQuery(text) }): JSONObject {
    val types = JSONArray()
    val input = JSONObject().put("types", types).put("scope", JSONObject().put("kind", "all"))
    if (filter == null) {
        types.put("host").put("group")
        if (text.isNotBlank()) input.put("text", text.trim())
    } else {
        if (parsed?.onlyGroups != true) types.put("host")
        if (filter.fields.tags.isEmpty() && parsed?.showGroups == true) types.put("group")
        input.put("vault_id", filter.vaultId).put("tags", JSONArray(filter.fields.tags))
        if (parsed?.literal == true && text.isNotBlank()) input.put("text", text)
    }
    return input
}

internal fun findHosts(text: String, filter: VaultFilter?, parsed: VaultQuery?): List<Record> {
    if (parsed?.unsupported == true) return emptyList()
    if (parsed?.onlyGroups == true && !filter?.fields?.tags.isNullOrEmpty()) return emptyList()
    val hosts = records(hostSearch(text, filter, parsed))
    if (filter == null || parsed == null || parsed.literal) return hosts
    val groups = if (parsed.needsGroups) {
        records(
            JSONObject().put("vault_id", filter.vaultId).put("types", JSONArray().put("group"))
                .put("scope", JSONObject().put("kind", "all")),
        ).associate { it.id to it.title }
    } else emptyMap()
    return hosts.filter { parsed.matches(it, groups) }
}
