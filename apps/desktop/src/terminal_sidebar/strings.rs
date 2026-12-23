//! Strings of the terminal sidebar (UI 4.2), catalog `en`.

// The icon tabs.
pub const TOOLS: &str = "Tools";
pub const SNIPPETS: &str = "Snippets";
pub const HISTORY: &str = "History";
pub const APPEARANCE: &str = "Appearance";

// Tools: search in the terminal output.
pub const SEARCH: &str = "Search in output";
pub const SEARCH_PLACEHOLDER: &str = "Find text";
pub const SEARCH_HINT: &str = "Search output and scrollback. Prefix with case: for exact case, word: for whole words or re: for regex.";
pub const SEARCH_NO_SESSION: &str = "Open a session in this pane to search its output.";
pub const NO_MATCHES: &str = "No matches";
pub const PREVIOUS_MATCH: &str = "Previous match (Shift+Enter)";
pub const NEXT_MATCH: &str = "Next match (Enter)";

/// "3 of 12", or "3 of 10000+" when the search stopped counting.
pub fn match_counter(current: Option<usize>, count: usize, truncated: bool) -> String {
    let more = if truncated { "+" } else { "" };
    if crate::language::russian_ui() {
        return match current {
            Some(current) => format!("{current} из {count}{more}"),
            None => format!("Совпадений: {count}{more}"),
        };
    }
    match current {
        Some(current) => format!("{current} of {count}{more}"),
        None => format!("{count}{more} matches"),
    }
}

// Snippets (stage 5, D66).
pub const SNIPPETS_SEARCH: &str = "Search snippets";
pub const SNIPPET_RUN: &str = "Run: insert and press Enter";
pub const SNIPPETS_HINT: &str = "Click a snippet to put it at the prompt without running it.";
pub const SNIPPETS_EMPTY: &str = "No snippets yet. Create them on the Snippets screen.";
pub const SNIPPETS_NO_MATCHES: &str = "No snippets match the search";
pub const SNIPPETS_NO_SESSION: &str = "Open a session in this pane to insert snippets.";
pub const SNIPPET_NEEDS_RUN: &str =
    "This shell would run each line at once: use Run for a script of several lines.";

// Appearance.
pub const FONT: &str = "Font";
pub const FONT_FAMILY: &str = "Family";
pub const FONT_SIZE: &str = crate::settings::strings::FONT_SIZE;
pub const LINE_HEIGHT: &str = crate::settings::strings::LINE_HEIGHT;
pub const FONT_SEARCH_PLACEHOLDER: &str = crate::settings::strings::FONT_SEARCH_PLACEHOLDER;
pub const FONT_BUNDLED: &str = crate::settings::strings::FONT_BUNDLED;
pub const FONTS_LOADING: &str = crate::settings::strings::FONTS_LOADING;
pub const FONT_SCOPE: &str = "Applies to all terminals.";
pub const BACK: &str = "Back";
pub const THEMES: &str = "Themes";
pub const THEME_SAVED_FOR_HOST: &str =
    "A theme you pick is used for this session and saved for this host.";
pub const THEME_SESSION_ONLY: &str = "A theme you pick is used for this session only.";
pub const THEME_NO_SESSION: &str = "Open a session in this pane to change its theme.";
pub const THEME_NOT_SAVED: &str =
    "The theme is used for this session, but it was not saved for the host.";
pub const SETTING_NOT_SAVED: &str = crate::settings::strings::FAILED;

/// "JetBrains Mono, 14 px, spacing 1.2" under the Font row.
pub fn font_summary(family: &str, size: u32, line_height: &str) -> String {
    if crate::language::russian_ui() {
        return format!("{family}, {size} пкс, интервал {line_height}");
    }
    format!("{family}, {size} px, spacing {line_height}")
}

pub const AUTOCOMPLETE: &str = "Autocomplete (beta)";
pub const AUTOCOMPLETE_OFF: &str = "Off";
pub const AUTOCOMPLETE_HISTORY: &str = "This host's history";
pub const AUTOCOMPLETE_HINT: &str =
    "Suggests the rest of a command from this host's history; Tab or → accepts it.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_read_naturally() {
        assert_eq!(match_counter(Some(3), 12, false), "3 of 12");
        assert_eq!(match_counter(Some(1), 10_000, true), "1 of 10000+");
        assert_eq!(match_counter(None, 4, false), "4 matches");
        assert_eq!(
            font_summary("JetBrains Mono", 14, "1.2"),
            "JetBrains Mono, 14 px, spacing 1.2"
        );
    }
}
