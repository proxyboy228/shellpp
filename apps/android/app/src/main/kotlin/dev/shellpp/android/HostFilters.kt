package dev.shellpp.android

/** Same synchronized tag as the desktop. Editing goes through the host editor's revision-aware save. */
internal fun isFavoriteTag(tag: String) = tag.equals("Favorite", ignoreCase = true)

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
