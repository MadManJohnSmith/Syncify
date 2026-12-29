//! FLAC PICTURE Block Extraction and Sidecar Zero-Byte Guard (TASK-147)
//!
//! Provides robust sidecar validation, extraction of embedded cover artwork
//! from FLAC containers, and automatic recovery of 0-byte truncated sidecars
//! (`cover.webp`, `folder.webp`, `animated.webp`, `cover.jpg`).
//!
//! Preserves the Symfonium invariant: CoverFront (0x03) = image/webp animated.

use metaflac::block::PictureType;
use metaflac::Tag;
use std::path::{Path, PathBuf};
use syncify_core_domain::byte_validators::WebpByteValidator;
use syncify_core_domain::cover_rules::CoverType;
#[cfg(any(test, feature = "test-helpers"))]
use tracing::info;
use tracing::{debug, warn};

/// Check if a sidecar file exists, is a regular file, and has positive byte length (> 0).
pub fn is_valid_sidecar<P: AsRef<Path>>(path: P) -> bool {
    let p = path.as_ref();
    p.is_file() && p.metadata().map(|m| m.len() > 0).unwrap_or(false)
}

/// Extracted picture information from a FLAC file.
#[derive(Debug, Clone)]
pub struct FlacPictureInfo {
    pub mime_type: String,
    pub picture_type: PictureType,
    pub data: Vec<u8>,
    pub cover_type: CoverType,
}

/// Extract cover picture from a FLAC file.
/// Prioritizes `PictureType::CoverFront` (0x03). If not present, falls back to the first available picture.
pub fn extract_cover_picture<P: AsRef<Path>>(flac_path: P) -> Option<FlacPictureInfo> {
    let tag = Tag::read_from_path(flac_path.as_ref()).ok()?;
    let pictures: Vec<_> = tag.pictures().collect();
    if pictures.is_empty() {
        return None;
    }

    let selected = pictures
        .iter()
        .find(|p| p.picture_type == PictureType::CoverFront)
        .or_else(|| pictures.first())
        .copied()?;

    let cover_type = WebpByteValidator::detect_cover_type(&selected.data);

    Some(FlacPictureInfo {
        mime_type: selected.mime_type.clone(),
        picture_type: selected.picture_type,
        data: selected.data.clone(),
        cover_type,
    })
}

/// Extract the best static (non-WebP) cover picture embedded in a FLAC file (ADR-0032).
///
/// Order of preference:
/// 1. `CoverFront` when its payload is static (JPEG/PNG).
/// 2. Secondary `PictureType::Other` with description `Syncify Static Cover` (`both_embedded` mode).
/// 3. Any other non-WebP embedded PICTURE block.
///
/// Returns `None` when the FLAC contains only an animated WebP (`animated_in_static_out` mode)
/// or no picture blocks at all.
pub fn extract_static_cover_picture<P: AsRef<Path>>(flac_path: P) -> Option<FlacPictureInfo> {
    let tag = Tag::read_from_path(flac_path.as_ref()).ok()?;
    let pictures: Vec<_> = tag.pictures().collect();
    if pictures.is_empty() {
        return None;
    }

    let is_static = |p: &&metaflac::block::Picture| {
        !p.data.is_empty()
            && !p.mime_type.to_ascii_lowercase().contains("webp")
            && !WebpByteValidator::detect_cover_type(&p.data).is_webp()
    };

    let selected = pictures
        .iter()
        .find(|p| p.picture_type == PictureType::CoverFront && is_static(p))
        .or_else(|| {
            pictures.iter().find(|p| {
                p.picture_type == PictureType::Other
                    && p.description == syncify_flac_writer::SECONDARY_STATIC_COVER_DESCRIPTION
                    && is_static(p)
            })
        })
        .or_else(|| pictures.iter().find(|p| is_static(p)))
        .copied()?;

    let cover_type = WebpByteValidator::detect_cover_type(&selected.data);
    Some(FlacPictureInfo {
        mime_type: selected.mime_type.clone(),
        picture_type: selected.picture_type,
        data: selected.data.clone(),
        cover_type,
    })
}

/// Ensure a sidecar file exists with valid, non-zero content.
///
/// If the destination file already exists and has size > 0, it is left untouched and returns `Ok(false)`.
/// If the destination does not exist OR is truncated to 0 bytes, it writes `content` and returns `Ok(true)`.
pub fn ensure_valid_sidecar<P: AsRef<Path>>(dest_path: P, content: &[u8]) -> std::io::Result<bool> {
    let p = dest_path.as_ref();
    if is_valid_sidecar(p) {
        return Ok(false);
    }

    if let Some(parent) = p.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }

    crate::download::promotion::write_bytes_atomic_blocking(p, content)?;
    Ok(true)
}

/// Regenerate missing or 0-byte truncated sidecars in `target_dir` (and album root if multi-disc)
/// using the embedded `PICTURE` block of the specified FLAC file.
///
/// If the FLAC contains WebP cover art, ensures:
/// - `cover.webp`
/// - `folder.webp`
/// - `animated.webp`
///
/// If the FLAC contains JPEG cover art, ensures:
/// - `cover.jpg`
///
/// Returns the list of paths that were rewritten/regenerated.
pub fn ensure_flac_sidecars_intact<P: AsRef<Path>, Q: AsRef<Path>>(
    flac_path: P,
    target_dir: Q,
) -> Result<Vec<PathBuf>, String> {
    let flac_path = flac_path.as_ref();
    let target_dir = target_dir.as_ref();

    if !flac_path.exists() {
        return Err(format!("FLAC file not found: {:?}", flac_path));
    }

    let pic = match extract_cover_picture(flac_path) {
        Some(p) => p,
        None => return Ok(Vec::new()),
    };

    if pic.data.is_empty() {
        return Ok(Vec::new());
    }

    let is_webp = pic.cover_type.is_webp() || pic.mime_type.to_lowercase().contains("webp");
    let is_jpeg = pic.cover_type == CoverType::StaticJpeg
        || pic.mime_type.to_lowercase().contains("jpeg")
        || pic.mime_type.to_lowercase().contains("jpg");

    // #623: the FLAC CoverFront may now be an animated WebP. Its bytes must never
    // land in `cover.jpg` (a WebP payload behind a `.jpg` name), so the target
    // list is derived from the actual cover type, never the other way around.
    let mut required_sidecars: Vec<&str> = if is_webp {
        vec!["cover.webp", "folder.webp", "animated.webp"]
    } else if is_jpeg {
        vec!["cover.jpg"]
    } else {
        vec!["cover.png"]
    };

    // If cover.animated.webp exists with 0 bytes, also include it for repair
    if is_webp
        && target_dir.join("cover.animated.webp").exists()
        && !is_valid_sidecar(target_dir.join("cover.animated.webp"))
    {
        required_sidecars.push("cover.animated.webp");
    }

    let mut regenerated = Vec::new();

    // 1. Target directory
    for name in &required_sidecars {
        let dest = target_dir.join(name);
        if !is_valid_sidecar(&dest) {
            match ensure_valid_sidecar(&dest, &pic.data) {
                Ok(true) => {
                    debug!(path = %dest.display(), "[FlacPicture] Regenerated sidecar from FLAC PICTURE block");
                    regenerated.push(dest);
                }
                Ok(false) => {}
                Err(e) => {
                    warn!(error = %e, path = %dest.display(), "[FlacPicture] Failed to write sidecar")
                }
            }
        }
    }

    // 2. Multi-disc parent directory propagation (Disc 1, Disc 2, CD 1, etc.)
    if let Some(parent) = target_dir.parent() {
        let dir_name = target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if dir_name.starts_with("Disc") || dir_name.starts_with("CD") {
            for name in &required_sidecars {
                let dest = parent.join(name);
                if !is_valid_sidecar(&dest) {
                    match ensure_valid_sidecar(&dest, &pic.data) {
                        Ok(true) => {
                            debug!(path = %dest.display(), "[FlacPicture] Regenerated root sidecar for multi-disc album");
                            regenerated.push(dest);
                        }
                        Ok(false) => {}
                        Err(e) => {
                            warn!(error = %e, path = %dest.display(), "[FlacPicture] Failed to write root sidecar")
                        }
                    }
                }
            }
        }
    }

    // ADR-0032: in `both_embedded` mode, if CoverFront is animated WebP and a
    // secondary static picture is also embedded, regenerate missing/0-byte `cover.jpg` too.
    if is_webp {
        if let Some(static_pic) = extract_static_cover_picture(flac_path) {
            let static_name = if static_pic.cover_type == CoverType::StaticPng
                || static_pic.mime_type.to_ascii_lowercase().contains("png")
            {
                "cover.png"
            } else {
                "cover.jpg"
            };
            let dest = target_dir.join(static_name);
            if !is_valid_sidecar(&dest) {
                if let Ok(true) = ensure_valid_sidecar(&dest, &static_pic.data) {
                    regenerated.push(dest);
                }
            }
        }
    }

    Ok(regenerated)
}

/// Recursively scans an album directory for 0-byte truncated sidecars (`cover.webp`, `folder.webp`,
/// `animated.webp`, `cover.animated.webp`, `cover.jpg`) and repairs them using the embedded
/// `PICTURE` block from the first FLAC track found.
///
/// Returns the list of repaired sidecar paths.
#[cfg(any(test, feature = "test-helpers"))]
pub fn scan_and_repair_album_sidecars<P: AsRef<Path>>(
    album_dir: P,
) -> Result<Vec<PathBuf>, String> {
    let album_dir = album_dir.as_ref();
    if !album_dir.exists() || !album_dir.is_dir() {
        return Err(format!("Directory does not exist: {:?}", album_dir));
    }

    let mut zero_byte_targets: Vec<PathBuf> = Vec::new();
    let mut candidate_flac: Option<PathBuf> = None;

    let mut stack = vec![album_dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let file_ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();

                if file_ext == "flac" && candidate_flac.is_none() {
                    candidate_flac = Some(path.clone());
                }

                if matches!(
                    file_name,
                    "cover.webp"
                        | "folder.webp"
                        | "animated.webp"
                        | "cover.animated.webp"
                        | "cover.jpg"
                ) {
                    let is_zero = path.metadata().map(|m| m.len() == 0).unwrap_or(false);
                    if is_zero {
                        zero_byte_targets.push(path);
                    }
                }
            }
        }
    }

    if zero_byte_targets.is_empty() {
        return Ok(Vec::new());
    }

    let flac_path = match candidate_flac {
        Some(f) => f,
        None => {
            return Err(format!(
                "Found {} 0-byte sidecars in {:?}, but no FLAC files available for extraction",
                zero_byte_targets.len(),
                album_dir
            ))
        }
    };

    let pic = match extract_cover_picture(&flac_path) {
        Some(p) => p,
        None => return Err(format!("No PICTURE block found in {:?}", flac_path)),
    };
    let static_pic = extract_static_cover_picture(&flac_path);

    let mut repaired = Vec::new();
    // #623 / ADR-0032: never write WebP bytes into `cover.jpg` (or JPEG bytes into a `.webp`
    // sidecar); use the secondary static picture for `cover.jpg` when `CoverFront` is animated.
    let pic_is_webp = pic.cover_type.is_webp() || pic.mime_type.to_lowercase().contains("webp");
    for target in zero_byte_targets {
        let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let target_is_webp = name.ends_with(".webp");
        let target_is_jpg = name.ends_with(".jpg") || name.ends_with(".jpeg");
        let payload = if target_is_webp && pic_is_webp {
            Some(&pic.data)
        } else if target_is_jpg {
            static_pic.as_ref().map(|p| &p.data)
        } else {
            None
        };
        let Some(bytes) = payload else {
            continue;
        };
        // Rewrite truncated file atomically with extracted picture data
        if crate::download::promotion::write_bytes_atomic_blocking(&target, bytes).is_ok() {
            info!(path = %target.display(), "[FlacPicture] Repaired 0-byte sidecar from FLAC PICTURE block");
            repaired.push(target);
        }
    }

    Ok(repaired)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_flac_bytes() -> Vec<u8> {
        let mut flac = Vec::new();
        flac.extend_from_slice(b"fLaC");
        flac.push(0x80);
        flac.extend_from_slice(&[0x00, 0x00, 0x22]);
        let mut si = [0u8; 34];
        si[0] = 0x10;
        si[2] = 0x10;
        si[10] = 0x0A;
        si[11] = 0xC4;
        si[12] = 0x42;
        si[13] = 0xF0;
        si[18] = 0x55;
        flac.extend_from_slice(&si);
        flac
    }

    #[test]
    fn extract_static_cover_finds_secondary_picture_in_both_embedded_and_none_in_animated_only() {
        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("track.flac");
        std::fs::write(&flac_path, minimal_flac_bytes()).unwrap();

        let mut anim_webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\x0f\0\0\x0f\0\0".to_vec();
        anim_webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        anim_webp.extend_from_slice(b"ANMF\x18\0\0\0");
        anim_webp.extend_from_slice(&[0u8; 16]);
        anim_webp.extend_from_slice(b"VP8L\0\0\0\0");
        let riff = (anim_webp.len() as u32 - 8).to_le_bytes();
        anim_webp[4..8].copy_from_slice(&riff);

        // 1. animated_in_static_out: only animated WebP inside FLAC.
        let mut tag = Tag::read_from_path(&flac_path).unwrap();
        let front =
            syncify_flac_writer::prepare_flac_picture_with_options(&anim_webp, true).unwrap();
        tag.push_block(metaflac::Block::Picture(front));
        tag.save().unwrap();

        let primary = extract_cover_picture(&flac_path).unwrap();
        assert_eq!(primary.mime_type, "image/webp");
        assert!(extract_static_cover_picture(&flac_path).is_none());

        // 2. both_embedded: animated CoverFront + secondary static JPEG.
        let img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> =
            image::ImageBuffer::from_pixel(16, 16, image::Rgb([10, 20, 30]));
        let mut jpg = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut jpg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        let secondary = syncify_flac_writer::prepare_secondary_static_picture(&jpg).unwrap();
        let mut tag = Tag::read_from_path(&flac_path).unwrap();
        tag.push_block(metaflac::Block::Picture(secondary));
        tag.save().unwrap();

        let primary2 = extract_cover_picture(&flac_path).unwrap();
        assert_eq!(primary2.mime_type, "image/webp");
        let static_pic = extract_static_cover_picture(&flac_path)
            .expect("must recognize secondary static picture in both_embedded mode");
        assert_eq!(static_pic.picture_type, PictureType::Other);
        assert_eq!(static_pic.mime_type, "image/jpeg");
    }
}
