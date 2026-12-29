//! Playlist display-name rules shared across backend read surfaces and file exports.
//!
//! Display-only: the fallback label is NEVER persisted into `playlists.name`
//! and NEVER sent to a remote provider as if it were the real playlist name.

/// Display fallback for a playlist whose name is missing, empty, or whitespace-only.
pub const UNTITLED_PLAYLIST_NAME: &str = "Untitled playlist";

/// Returns the playlist name as-is when it contains non-whitespace characters,
/// or [`UNTITLED_PLAYLIST_NAME`] when the raw name is missing, empty, or
/// contains only whitespace.
///
/// Use this on display surfaces, file/M3U8 naming, and derived local titles
/// (clone/merge/split defaults). Never write its return value back into
/// `playlists.name` during sync or send it to a remote provider.
pub fn playlist_display_name(raw: Option<&str>) -> &str {
    match raw {
        Some(value) if !value.trim().is_empty() => value,
        _ => UNTITLED_PLAYLIST_NAME,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_missing_empty_and_whitespace_names_to_untitled() {
        assert_eq!(playlist_display_name(None), UNTITLED_PLAYLIST_NAME);
        assert_eq!(playlist_display_name(Some("")), UNTITLED_PLAYLIST_NAME);
        assert_eq!(
            playlist_display_name(Some("   \t\n  ")),
            UNTITLED_PLAYLIST_NAME
        );
    }

    #[test]
    fn preserves_non_empty_names_verbatim() {
        assert_eq!(playlist_display_name(Some("Roadtrip")), "Roadtrip");
        assert_eq!(
            playlist_display_name(Some("  Late Night  ")),
            "  Late Night  "
        );
    }
}
