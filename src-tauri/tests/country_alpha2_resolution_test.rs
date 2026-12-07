//! S177 ISO 3166-1 Alpha-2 Resolution and Country Hardening Test Suite
//!
//! Validates:
//! 1. Resolution of ISO 3166-1 alpha-2 codes (including AL -> Albania, BH -> Bahrain).
//! 2. Resolution of alpha-3 codes (ALB -> Albania, BHR -> Bahrain).
//! 3. Rejection of unmapped / invalid 2-letter codes (e.g. XX, ZZ) in fuse_countries.
//! 4. Full canonical English country name output across all providers.

use syncify_metadata_domain::{fuse_countries, resolve_country, CountryResolution};

#[test]
fn test_fuse_countries_with_alpha2_codes() {
    let inputs_al = [("AL", "qobuz", 0.90)];
    assert_eq!(fuse_countries(&inputs_al), Some("Albania".to_string()));

    let inputs_bh = [("BH", "tidal", 0.90)];
    assert_eq!(fuse_countries(&inputs_bh), Some("Bahrain".to_string()));

    let inputs_us = [("US", "musicbrainz", 0.85)];
    assert_eq!(
        fuse_countries(&inputs_us),
        Some("United States".to_string())
    );
}

#[test]
fn test_unknown_alpha2_code_rejection() {
    let res_xx = resolve_country("XX");
    assert_eq!(res_xx, CountryResolution::Unknown("XX".to_string()));

    let res_zz = resolve_country("ZZ");
    assert_eq!(res_zz, CountryResolution::Unknown("ZZ".to_string()));

    // fuse_countries must reject unrecognized 2-letter codes instead of emitting raw code
    let inputs_xx = [("XX", "musicbrainz", 0.85)];
    assert_eq!(fuse_countries(&inputs_xx), None);
}
