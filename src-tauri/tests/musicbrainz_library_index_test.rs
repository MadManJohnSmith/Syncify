//! Offline coverage for the ISRC normalization used as the key of the
//! library-scoped MusicBrainz index (`mb_library_index`, migration `0094`).
//! Zero network I/O.

use syncify_tauri_lib::services::musicbrainz::MusicBrainzClient;

#[test]
fn normalization_is_the_key_format_without_changing_l1_or_l2_keys() {
    // The index key is uppercase and separator-free, matching how `db.rs`
    // normalizes `tracks.isrc`.
    assert_eq!(
        MusicBrainzClient::normalize_isrc(" us-rc1 7607-839 "),
        "USRC17607839"
    );
    // L1/L2 keys keep the raw, caller-supplied ISRC untouched for parity.
    assert_eq!(
        MusicBrainzClient::isrc_cache_key("us-rc1-7607-839"),
        "isrc:us-rc1-7607-839"
    );
}
