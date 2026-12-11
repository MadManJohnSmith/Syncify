use metaflac::Tag;
use std::path::PathBuf;
use syncify_tauri_lib::services::animated_cover::validate_animated_webp_bytes;

fn create_minimal_flac(path: &std::path::Path) {
    // STREAMINFO real (48 kHz, estéreo, 24 bits) + bloque PADDING final.
    let packed: u128 = (48000u128 << 44) | (1u128 << 41) | (23u128 << 36) | 48000u128;
    let mut data = Vec::new();
    data.extend_from_slice(b"fLaC");
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // STREAMINFO, no último
    data.extend_from_slice(&4096u16.to_be_bytes());
    data.extend_from_slice(&4096u16.to_be_bytes());
    data.extend_from_slice(&[0u8; 6]);
    data.extend_from_slice(&packed.to_be_bytes()[8..16]);
    data.extend_from_slice(&[0u8; 16]); // md5
    data.extend_from_slice(&[0x81, 0x00, 0x00, 0x00]); // PADDING, último
    data.extend(vec![0xCC; 512]);
    std::fs::write(path, &data).expect("write flac skeleton");
}

/// WebP animado mínimo y válido: RIFF/WEBP + VP8X con el bit de animación +
/// ANIM + un frame ANMF. Misma forma que acepta el validador de dominio.
fn animated_webp_bytes() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(b"WEBP");
    data.extend_from_slice(b"VP8X");
    data.extend_from_slice(&10u32.to_le_bytes());
    data.push(0x02); // animation bit
    data.extend_from_slice(&[0u8; 3]);
    data.extend_from_slice(&(400u32 - 1).to_le_bytes()[..3]);
    data.extend_from_slice(&(300u32 - 1).to_le_bytes()[..3]);
    data.extend_from_slice(b"ANIM");
    data.extend_from_slice(&6u32.to_le_bytes());
    data.extend_from_slice(&[0u8; 6]);
    data.extend_from_slice(b"ANMF");
    data.extend_from_slice(&24u32.to_le_bytes());
    data.extend_from_slice(&[0u8; 16]); // cabecera del fotograma
    data.extend_from_slice(b"VP8L");
    data.extend_from_slice(&0u32.to_le_bytes());
    data
}

#[test]
fn test_flac_picture_block_and_animated_webp() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let flac_path = dir.path().join("animated-cover.flac");
    create_minimal_flac(&flac_path);

    let mut tag = Tag::read_from_path(&flac_path).expect("FLAC tags must be readable");
    tag.add_picture(
        "image/webp",
        metaflac::block::PictureType::CoverFront,
        animated_webp_bytes(),
    );
    tag.write_to_path(&flac_path)
        .expect("write PICTURE metadata block");

    let tag = Tag::read_from_path(&flac_path).expect("FLAC tags must be readable");
    let pictures: Vec<_> = tag.pictures().collect();
    assert!(
        !pictures.is_empty(),
        "FLAC must contain at least one PICTURE metadata block"
    );

    let pic = &pictures[0];
    assert_eq!(pic.picture_type, metaflac::block::PictureType::CoverFront);
    assert_eq!(pic.mime_type, "image/webp");

    let frame_count = validate_animated_webp_bytes(&pic.data)
        .expect("Embedded WebP cover must pass animated WebP container validation");
    assert!(
        frame_count > 0,
        "Embedded animated WebP must have >0 animation frames"
    );
}

#[test]
fn test_flac_country_and_region_tag_separation() {
    use syncify_metadata_domain::country::{
        plan_country_repair, resolve_country, wire_country_value, CountryResolution,
    };

    // 1. PL, US, GB, ES must be valid ISO sovereign countries
    assert_eq!(resolve_country("PL").country_code(), Some("PL"));
    assert_eq!(resolve_country("US").country_code(), Some("US"));
    assert_eq!(resolve_country("GB").country_code(), Some("GB"));
    assert_eq!(resolve_country("ES").country_code(), Some("ES"));

    // 2. Localized aliases
    assert_eq!(resolve_country("Spain").country_code(), Some("ES"));
    assert_eq!(resolve_country("España").country_code(), Some("ES"));
    assert_eq!(resolve_country("UK").country_code(), Some("GB"));
    assert_eq!(resolve_country("Great Britain").country_code(), Some("GB"));

    // 3. XE, XW, Europe, Worldwide must resolve to Region and NEVER to Country
    assert_eq!(resolve_country("XE").country_code(), None);
    assert_eq!(resolve_country("XW").country_code(), None);
    assert_eq!(resolve_country("Europe").country_code(), None);
    assert_eq!(resolve_country("Worldwide").country_code(), None);

    assert_eq!(
        resolve_country("XE"),
        CountryResolution::Region {
            region_code: Some("XE".to_string()),
            region_name: "Europe".to_string(),
        }
    );
    assert_eq!(
        resolve_country("XW"),
        CountryResolution::Region {
            region_code: Some("XW".to_string()),
            region_name: "Worldwide".to_string(),
        }
    );

    // 4. Unknown values
    assert_eq!(resolve_country("UnknownEntity123").country_code(), None);
    assert_eq!(
        resolve_country("UnknownEntity123"),
        CountryResolution::Unknown("UnknownEntity123".to_string())
    );

    // 5. Test 5 Batch Sample Tracks from real run if present on disk
    let batch_samples = [
        PathBuf::from(r"F:\Syncify-Control-1\Nothing But Thieves\Moral Panic\08 - Impossible.flac"),
        PathBuf::from(r"F:\Syncify-Control-1\Doja Cat\Vie\01 - Cards.flac"),
        PathBuf::from(r"F:\Syncify-Control-1\twenty one pilots\Breach\02 - RAWFEAR.flac"),
        PathBuf::from(r"F:\Syncify-Control-1\Maanam\Nocny Patrol\09 - Krakowski spleen.flac"),
        PathBuf::from(
            r"F:\Syncify-Control-1\Justice\One Night_All Night _ Generator\02 - Generator.flac",
        ),
    ];

    for path in &batch_samples {
        if path.exists() {
            let tag = Tag::read_from_path(path).expect("FLAC file must be readable");
            let comments = tag.vorbis_comments().expect("Vorbis comments must exist");

            let country_tag = comments
                .get("RELEASECOUNTRY")
                .and_then(|v| v.first().cloned());
            let region_tag = comments
                .get("RELEASEREGION")
                .and_then(|v| v.first().cloned());

            let plan = plan_country_repair(country_tag.as_deref(), region_tag.as_deref());

            // The repair targets exactly what the writers write (directiva 2026-08-24):
            // canonical English names, regions completing the RELEASEREGION pair.
            if let Some(ref c) = country_tag {
                assert_eq!(
                    plan.target_country.as_deref(),
                    Some(wire_country_value(c).as_str()),
                    "repair target must match the wire value written for {c}"
                );
                if c == "XE" || c == "XW" {
                    assert!(plan.needs_repair, "XE/XW must complete RELEASEREGION");
                    assert_eq!(plan.target_region.as_deref(), Some(c.as_str()));
                } else if c == "PL" {
                    assert_eq!(plan.target_country.as_deref(), Some("Poland"));
                    assert!(plan.needs_repair, "legacy alpha-2 must be upgraded");
                }
            }
        }
    }
}
