//! Repair Integrity Guardrail Service (S159)
//!
//! Provides baseline snapshotting, pre-flight revalidation, audio content hash extraction,
//! and complete audit reporting for repair operations.

use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::Path;
use syncify_core_domain::repair::{RepairFileBaseline, RepairValidationStatus};

const HASH_READ_BUFFER_BYTES: usize = 64 * 1024;

struct StreamedFileHashes {
    file_sha256: String,
    audio_content_hash: Result<String, String>,
}

fn read_up_to<R: BufRead>(reader: &mut R, dst: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < dst.len() {
        let chunk = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            break;
        }
        let take = chunk.len().min(dst.len() - filled);
        dst[filled..filled + take].copy_from_slice(&chunk[..take]);
        reader.consume(take);
        filled += take;
    }
    Ok(filled)
}

fn stream_n<R: BufRead>(
    reader: &mut R,
    mut remaining: u64,
    full_hasher: &mut Sha256,
    mut payload_hasher: Option<&mut Sha256>,
) -> std::io::Result<u64> {
    let mut total = 0u64;
    while remaining > 0 {
        let chunk = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            break;
        }
        let take = (chunk.len() as u64).min(remaining) as usize;
        let slice = &chunk[..take];
        full_hasher.update(slice);
        if let Some(ref mut ph) = payload_hasher {
            ph.update(slice);
        }
        reader.consume(take);
        remaining -= take as u64;
        total += take as u64;
    }
    Ok(total)
}

fn stream_all<R: BufRead>(
    reader: &mut R,
    full_hasher: &mut Sha256,
    mut payload_hasher: Option<&mut Sha256>,
) -> std::io::Result<()> {
    loop {
        let chunk = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            break;
        }
        let n = chunk.len();
        full_hasher.update(chunk);
        if let Some(ref mut ph) = payload_hasher {
            ph.update(chunk);
        }
        reader.consume(n);
    }
    Ok(())
}

fn compute_file_sha256_blocking(path: &Path) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut reader = BufReader::with_capacity(HASH_READ_BUFFER_BYTES, file);
    let mut hasher = Sha256::new();
    stream_all(&mut reader, &mut hasher, None)?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn hash_file_single_pass_blocking(path: &Path) -> std::io::Result<StreamedFileHashes> {
    let file = std::fs::File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut reader = BufReader::with_capacity(HASH_READ_BUFFER_BYTES, file);
    let mut full_hasher = Sha256::new();

    let mut magic = [0u8; 4];
    let magic_len = read_up_to(&mut reader, &mut magic)?;
    full_hasher.update(&magic[..magic_len]);

    if magic_len < 4 {
        return Ok(StreamedFileHashes {
            file_sha256: format!("{:x}", full_hasher.finalize()),
            audio_content_hash: Err("File too short for audio payload extraction".to_string()),
        });
    }

    // 1. FLAC Container
    if &magic == b"fLaC" {
        let mut offset = 4u64;
        let mut stream_md5: Option<[u8; 16]> = None;
        let mut frames_hasher = Sha256::new();

        loop {
            let mut hdr = [0u8; 4];
            let hdr_read = read_up_to(&mut reader, &mut hdr)?;
            full_hasher.update(&hdr[..hdr_read]);

            if hdr_read < 4 {
                frames_hasher.update(&hdr[..hdr_read]);
                break;
            }

            let byte0 = hdr[0];
            let is_last = (byte0 & 0x80) != 0;
            let block_type = byte0 & 0x7F;
            let length = ((hdr[1] as u64) << 16) | ((hdr[2] as u64) << 8) | (hdr[3] as u64);

            let data_start = offset + 4;
            let data_end = data_start.saturating_add(length);

            if data_end > file_len {
                // Malformed block boundary fallback: treat header and remaining bytes as frames.
                frames_hasher.update(&hdr);
                stream_all(&mut reader, &mut full_hasher, Some(&mut frames_hasher))?;
                break;
            }

            // STREAMINFO block
            if block_type == 0 && length >= 34 {
                let mut streaminfo = [0u8; 34];
                let si_read = read_up_to(&mut reader, &mut streaminfo)?;
                full_hasher.update(&streaminfo[..si_read]);
                if si_read < 34 {
                    return Err(std::io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "FLAC STREAMINFO truncated during streaming read",
                    ));
                }
                let mut md5_bytes = [0u8; 16];
                md5_bytes.copy_from_slice(&streaminfo[18..34]);
                stream_md5 = Some(md5_bytes);

                if length > 34 {
                    let rem = length - 34;
                    let skipped = stream_n(&mut reader, rem, &mut full_hasher, None)?;
                    if skipped < rem {
                        return Err(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "FLAC STREAMINFO block truncated during streaming read",
                        ));
                    }
                }
            } else {
                let skipped = stream_n(&mut reader, length, &mut full_hasher, None)?;
                if skipped < length {
                    return Err(std::io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "FLAC metadata block truncated during streaming read",
                    ));
                }
            }

            offset = data_end;
            if is_last {
                stream_all(&mut reader, &mut full_hasher, Some(&mut frames_hasher))?;
                break;
            }
        }

        let file_sha256 = format!("{:x}", full_hasher.finalize());
        let frames_hash = format!("{:x}", frames_hasher.finalize());
        let audio_content_hash = if let Some(md5) = stream_md5 {
            if !md5.iter().all(|&b| b == 0) {
                let md5_hex = md5.iter().map(|b| format!("{:02x}", b)).collect::<String>();
                Ok(format!("flac_md5:{}_frames:{}", md5_hex, frames_hash))
            } else {
                Ok(format!("flac_frames:{}", frames_hash))
            }
        } else {
            Ok(format!("flac_frames:{}", frames_hash))
        };

        return Ok(StreamedFileHashes {
            file_sha256,
            audio_content_hash,
        });
    }

    // 2. MP4 / M4A Container (search for 'mdat' box)
    let mut magic2 = [0u8; 4];
    let magic2_len = read_up_to(&mut reader, &mut magic2)?;
    full_hasher.update(&magic2[..magic2_len]);

    if magic2_len == 4 && (&magic2 == b"ftyp" || &magic == b"ftyp") {
        let mut offset = 0u64;
        let mut first_box = Some((magic, magic2));
        let mut mdat_hash: Option<String> = None;

        loop {
            let (len_bytes, fourcc) = if let Some(first) = first_box.take() {
                first
            } else {
                let mut box_hdr = [0u8; 8];
                let hdr_read = read_up_to(&mut reader, &mut box_hdr)?;
                full_hasher.update(&box_hdr[..hdr_read]);
                if hdr_read < 8 {
                    break;
                }
                (
                    [box_hdr[0], box_hdr[1], box_hdr[2], box_hdr[3]],
                    [box_hdr[4], box_hdr[5], box_hdr[6], box_hdr[7]],
                )
            };

            let box_len = u32::from_be_bytes(len_bytes) as u64;

            if box_len == 0 {
                if &fourcc == b"mdat" {
                    let mut mdat_hasher = Sha256::new();
                    stream_all(&mut reader, &mut full_hasher, Some(&mut mdat_hasher))?;
                    mdat_hash = Some(format!("mp4_mdat:{:x}", mdat_hasher.finalize()));
                }
                break;
            } else if box_len == 1 && offset.saturating_add(16) <= file_len {
                let mut ext = [0u8; 8];
                let ext_read = read_up_to(&mut reader, &mut ext)?;
                full_hasher.update(&ext[..ext_read]);
                if ext_read < 8 {
                    break;
                }
                let len64 = u64::from_be_bytes(ext);
                let end = offset.saturating_add(len64).min(file_len);

                if &fourcc == b"mdat" {
                    let mut mdat_hasher = Sha256::new();
                    let payload_after_8 = end.saturating_sub(offset + 8);
                    let ext_in_mdat = payload_after_8.min(8) as usize;
                    mdat_hasher.update(&ext[..ext_in_mdat]);
                    if end > offset + 16 {
                        stream_n(
                            &mut reader,
                            end - (offset + 16),
                            &mut full_hasher,
                            Some(&mut mdat_hasher),
                        )?;
                    }
                    mdat_hash = Some(format!("mp4_mdat:{:x}", mdat_hasher.finalize()));
                    break;
                }

                if end < offset + 16 {
                    break;
                }
                if end > offset + 16 {
                    stream_n(&mut reader, end - (offset + 16), &mut full_hasher, None)?;
                }
                offset = end;
            } else {
                let end = offset.saturating_add(box_len).min(file_len);
                if end < offset + 8 {
                    break;
                }
                let body_len = end - (offset + 8);

                if &fourcc == b"mdat" {
                    let mut mdat_hasher = Sha256::new();
                    stream_n(
                        &mut reader,
                        body_len,
                        &mut full_hasher,
                        Some(&mut mdat_hasher),
                    )?;
                    mdat_hash = Some(format!("mp4_mdat:{:x}", mdat_hasher.finalize()));
                    break;
                }

                if end <= offset {
                    break;
                }
                stream_n(&mut reader, body_len, &mut full_hasher, None)?;
                offset = end;
            }
        }

        stream_all(&mut reader, &mut full_hasher, None)?;
        let file_sha256 = format!("{:x}", full_hasher.finalize());
        let audio_content_hash =
            Ok(mdat_hash.unwrap_or_else(|| format!("generic_payload:{}", file_sha256)));
        return Ok(StreamedFileHashes {
            file_sha256,
            audio_content_hash,
        });
    }

    // 3. Fallback generic audio payload hash
    stream_all(&mut reader, &mut full_hasher, None)?;
    let file_sha256 = format!("{:x}", full_hasher.finalize());
    let audio_content_hash = Ok(format!("generic_payload:{}", file_sha256));
    Ok(StreamedFileHashes {
        file_sha256,
        audio_content_hash,
    })
}

/// Compute SHA-256 hash of a file on disk asynchronously using streaming I/O on a blocking thread.
pub async fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        compute_file_sha256_blocking(&path)
            .map_err(|e| format!("Failed to read file for hashing {:?}: {}", path, e))
    })
    .await
    .map_err(|e| format!("File SHA-256 hash task failed: {}", e))?
}

/// Compute both the full-file SHA-256 and optional container-aware audio content hash
/// in a single streaming pass on a blocking thread.
pub(crate) async fn compute_file_hashes(path: &Path) -> Result<(String, Option<String>), String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let hashes = hash_file_single_pass_blocking(&path)
            .map_err(|e| format!("Failed to read file for hashing {:?}: {}", path, e))?;
        Ok((hashes.file_sha256, hashes.audio_content_hash.ok()))
    })
    .await
    .map_err(|e| format!("Single-pass file hash task failed: {}", e))?
}

/// Compute SHA-256 hash of an in-memory byte slice.
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Extract and hash only the raw audio payload/frames of an audio file,
/// allowing invariant verification before and after metadata VorbisComment / Picture tagging.
pub fn extract_audio_content_hash_from_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 4 {
        return Err("File too short for audio payload extraction".to_string());
    }

    // 1. FLAC Container
    if bytes.starts_with(b"fLaC") {
        let mut offset = 4usize;
        let mut stream_md5: Option<[u8; 16]> = None;

        while offset + 4 <= bytes.len() {
            let byte0 = bytes[offset];
            let is_last = (byte0 & 0x80) != 0;
            let block_type = byte0 & 0x7F;
            let length = ((bytes[offset + 1] as usize) << 16)
                | ((bytes[offset + 2] as usize) << 8)
                | (bytes[offset + 3] as usize);

            let data_start = offset + 4;
            let data_end = data_start + length;

            if data_end > bytes.len() {
                // Malformed block boundary fallback
                break;
            }

            // STREAMINFO block
            if block_type == 0 && length >= 34 {
                let mut md5_bytes = [0u8; 16];
                md5_bytes.copy_from_slice(&bytes[data_start + 18..data_start + 34]);
                stream_md5 = Some(md5_bytes);
            }

            offset = data_end;
            if is_last {
                break;
            }
        }

        let audio_frames = if offset <= bytes.len() {
            &bytes[offset..]
        } else {
            &bytes[4..]
        };

        let frames_hash = compute_bytes_sha256(audio_frames);

        if let Some(md5) = stream_md5 {
            if !md5.iter().all(|&b| b == 0) {
                let md5_hex = md5.iter().map(|b| format!("{:02x}", b)).collect::<String>();
                return Ok(format!("flac_md5:{}_frames:{}", md5_hex, frames_hash));
            }
        }

        return Ok(format!("flac_frames:{}", frames_hash));
    }

    // 2. MP4 / M4A Container (search for 'mdat' box)
    if bytes.len() >= 8 && (&bytes[4..8] == b"ftyp" || &bytes[0..4] == b"ftyp") {
        let mut offset = 0usize;
        while offset + 8 <= bytes.len() {
            let box_len = ((bytes[offset] as usize) << 24)
                | ((bytes[offset + 1] as usize) << 16)
                | ((bytes[offset + 2] as usize) << 8)
                | (bytes[offset + 3] as usize);

            let fourcc = &bytes[offset + 4..offset + 8];

            let end = if box_len == 0 {
                bytes.len()
            } else if box_len == 1 && offset + 16 <= bytes.len() {
                // 64-bit extended length box
                let mut len64 = 0usize;
                for i in 8..16 {
                    len64 = (len64 << 8) | (bytes[offset + i] as usize);
                }
                (offset + len64).min(bytes.len())
            } else {
                (offset + box_len).min(bytes.len())
            };

            if fourcc == b"mdat" {
                let mdat_data = &bytes[offset + 8..end];
                return Ok(format!("mp4_mdat:{}", compute_bytes_sha256(mdat_data)));
            }

            if box_len == 0 || end <= offset {
                break;
            }
            offset = end;
        }
    }

    // 3. Fallback generic audio payload hash
    Ok(format!("generic_payload:{}", compute_bytes_sha256(bytes)))
}

/// Compute the audio payload content hash of a file on disk synchronously using streaming I/O.
pub(crate) fn compute_file_audio_content_hash_blocking(path: &Path) -> Result<String, String> {
    let hashes = hash_file_single_pass_blocking(path)
        .map_err(|e| format!("Failed to read audio file {:?}: {}", path, e))?;
    hashes.audio_content_hash
}

/// Compute the audio payload content hash of a file on disk.
pub async fn compute_file_audio_content_hash(path: &Path) -> Result<String, String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || compute_file_audio_content_hash_blocking(&path))
        .await
        .map_err(|e| format!("Audio content hash task failed: {}", e))?
}

fn compute_repair_baseline_blocking(
    audio_path: &Path,
    lrc_path: Option<&Path>,
) -> Result<RepairFileBaseline, String> {
    if !audio_path.exists() {
        return Err(format!("Audio file not found: {:?}", audio_path));
    }

    let meta = std::fs::metadata(audio_path)
        .map_err(|e| format!("Failed to read metadata for {:?}: {}", audio_path, e))?;

    let streamed = hash_file_single_pass_blocking(audio_path)
        .map_err(|e| format!("Failed to read audio bytes for {:?}: {}", audio_path, e))?;

    let input_sha256 = streamed.file_sha256;
    let input_size = meta.len();
    let input_modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let audio_content_hash = streamed.audio_content_hash.ok();

    // Check LRC sidecar if provided or if existing alongside audio
    let effective_lrc = lrc_path.map(|p| p.to_path_buf()).or_else(|| {
        let candidate = audio_path.with_extension("lrc");
        if candidate.exists() {
            Some(candidate)
        } else {
            None
        }
    });

    let (lrc_path_str, lrc_sha256, lrc_size, lrc_modified_at) = match effective_lrc {
        Some(ref lp) if lp.exists() => {
            let lrc_meta = std::fs::metadata(lp).ok();
            let l_sha = compute_file_sha256_blocking(lp).ok();
            let l_size = lrc_meta.as_ref().map(|m| m.len());
            let l_mod = lrc_meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            (Some(lp.to_string_lossy().to_string()), l_sha, l_size, l_mod)
        }
        _ => (None, None, None, None),
    };

    Ok(RepairFileBaseline {
        file_path: audio_path.to_string_lossy().to_string(),
        input_sha256,
        input_size,
        input_modified_at,
        audio_content_hash,
        lrc_path: lrc_path_str,
        lrc_sha256,
        lrc_size,
        lrc_modified_at,
    })
}

/// Snapshot baseline calculation for an audio file and optional sidecar LRC during dry-run.
pub async fn compute_repair_baseline(
    audio_path: &Path,
    lrc_path: Option<&Path>,
) -> Result<RepairFileBaseline, String> {
    let audio_path = audio_path.to_path_buf();
    let lrc_path = lrc_path.map(|p| p.to_path_buf());
    tokio::task::spawn_blocking(move || {
        compute_repair_baseline_blocking(&audio_path, lrc_path.as_deref())
    })
    .await
    .map_err(|e| format!("Baseline calculation task failed: {}", e))?
}

fn validate_repair_baseline_blocking(
    baseline: &RepairFileBaseline,
    current_audio_path: &Path,
    current_lrc_path: Option<&Path>,
) -> RepairValidationStatus {
    if !current_audio_path.exists() {
        return RepairValidationStatus::FileNotFound {
            path: current_audio_path.to_string_lossy().to_string(),
        };
    }

    let meta = match std::fs::metadata(current_audio_path) {
        Ok(m) => m,
        Err(e) => {
            return RepairValidationStatus::RepairInputChanged {
                reason: format!("Could not read audio file metadata: {}", e),
            };
        }
    };

    // Check size
    if meta.len() != baseline.input_size {
        return RepairValidationStatus::RepairInputChanged {
            reason: format!(
                "File size changed: baseline {} bytes vs current {} bytes",
                baseline.input_size,
                meta.len()
            ),
        };
    }

    // Check full file SHA-256 and audio content hash in a single streaming pass
    let streamed = match hash_file_single_pass_blocking(current_audio_path) {
        Ok(h) => h,
        Err(e) => {
            return RepairValidationStatus::RepairInputChanged {
                reason: format!("Could not read audio file bytes: {}", e),
            };
        }
    };

    let current_sha256 = streamed.file_sha256;
    if current_sha256 != baseline.input_sha256 {
        return RepairValidationStatus::RepairInputChanged {
            reason: format!(
                "File SHA-256 mismatch: baseline {} vs current {}",
                baseline.input_sha256, current_sha256
            ),
        };
    }

    // Check audio content hash if present in baseline
    if let Some(ref base_audio_hash) = baseline.audio_content_hash {
        let current_audio_hash = streamed.audio_content_hash.unwrap_or_default();
        if &current_audio_hash != base_audio_hash {
            return RepairValidationStatus::RepairInputChanged {
                reason: format!(
                    "Audio content payload changed: baseline {} vs current {}",
                    base_audio_hash, current_audio_hash
                ),
            };
        }
    }

    // Check sidecar LRC if baseline recorded one
    if let Some(ref base_lrc_sha) = baseline.lrc_sha256 {
        let effective_lrc = current_lrc_path
            .map(|p| p.to_path_buf())
            .or_else(|| baseline.lrc_path.as_ref().map(std::path::PathBuf::from))
            .or_else(|| {
                let cand = current_audio_path.with_extension("lrc");
                if cand.exists() {
                    Some(cand)
                } else {
                    None
                }
            });

        let lrc_file = match effective_lrc {
            Some(lp) => lp,
            None => {
                return RepairValidationStatus::RepairInputChanged {
                    reason: "Sidecar LRC was recorded in baseline but is now missing".to_string(),
                };
            }
        };

        if !lrc_file.exists() {
            return RepairValidationStatus::RepairInputChanged {
                reason: format!("Sidecar LRC file was removed: {:?}", lrc_file),
            };
        }

        let current_lrc_sha = match compute_file_sha256_blocking(&lrc_file) {
            Ok(h) => h,
            Err(e) => {
                return RepairValidationStatus::RepairInputChanged {
                    reason: format!("Could not read sidecar LRC {:?}: {}", lrc_file, e),
                };
            }
        };

        if &current_lrc_sha != base_lrc_sha {
            return RepairValidationStatus::RepairInputChanged {
                reason: format!(
                    "Sidecar LRC SHA-256 changed: baseline {} vs current {}",
                    base_lrc_sha, current_lrc_sha
                ),
            };
        }
    }

    RepairValidationStatus::Valid
}

/// Pre-flight revalidation of the current file state against the baseline.
/// Returns `RepairValidationStatus::Valid` if bit-for-bit unchanged,
/// or `RepairValidationStatus::RepairInputChanged` / `FileNotFound` if altered.
pub async fn validate_repair_baseline(
    baseline: &RepairFileBaseline,
    current_audio_path: &Path,
    current_lrc_path: Option<&Path>,
) -> RepairValidationStatus {
    let baseline = baseline.clone();
    let current_audio_path = current_audio_path.to_path_buf();
    let current_lrc_path = current_lrc_path.map(|p| p.to_path_buf());
    match tokio::task::spawn_blocking(move || {
        validate_repair_baseline_blocking(
            &baseline,
            &current_audio_path,
            current_lrc_path.as_deref(),
        )
    })
    .await
    {
        Ok(status) => status,
        Err(e) => RepairValidationStatus::RepairInputChanged {
            reason: format!("Baseline validation task failed: {}", e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tempfile::TempDir;

    fn assert_streaming_parity(bytes: &[u8], name: &str) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();

        let expected_sha = compute_bytes_sha256(bytes);
        let expected_audio = extract_audio_content_hash_from_bytes(bytes);

        let streamed = hash_file_single_pass_blocking(&path).expect("streaming hash failed");
        assert_eq!(
            streamed.file_sha256, expected_sha,
            "full-file SHA-256 mismatch for {name}"
        );
        assert_eq!(
            streamed.audio_content_hash, expected_audio,
            "audio content hash mismatch for {name}"
        );

        let sha_only = compute_file_sha256_blocking(&path).expect("sha-only streaming failed");
        assert_eq!(sha_only, expected_sha, "sha-only mismatch for {name}");

        let audio_only = compute_file_audio_content_hash_blocking(&path);
        assert_eq!(
            audio_only, expected_audio,
            "compute_file_audio_content_hash_blocking mismatch for {name}"
        );
    }

    fn build_flac(md5: [u8; 16], extra_padding: usize, frames: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"fLaC");
        let streaminfo_hdr = if extra_padding > 0 { 0x00 } else { 0x80 };
        out.extend_from_slice(&[streaminfo_hdr, 0x00, 0x00, 0x22]);
        let mut si = [0u8; 34];
        si[0..2].copy_from_slice(&4608u16.to_be_bytes());
        si[2..4].copy_from_slice(&4608u16.to_be_bytes());
        si[18..34].copy_from_slice(&md5);
        out.extend_from_slice(&si);

        if extra_padding > 0 {
            let len = extra_padding as u32;
            out.push(0x81); // last block, PADDING (type 1)
            out.push(((len >> 16) & 0xFF) as u8);
            out.push(((len >> 8) & 0xFF) as u8);
            out.push((len & 0xFF) as u8);
            out.resize(out.len() + extra_padding, 0xAA);
        }

        out.extend_from_slice(frames);
        out
    }

    #[test]
    fn streaming_parity_valid_flac_with_and_without_md5() {
        let frames = vec![0x5Au8; 150 * 1024]; // spans multiple 64 KiB buffer chunks
        let non_zero_md5 = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x10, 0x32, 0x54, 0x76, 0x98, 0xBA,
            0xDC, 0xFE,
        ];
        // Include a metadata block larger than 64 KiB to test multi-chunk skipping.
        let flac_md5 = build_flac(non_zero_md5, 80 * 1024, &frames);
        assert_streaming_parity(&flac_md5, "valid_md5.flac");
        let parsed = extract_audio_content_hash_from_bytes(&flac_md5).unwrap();
        assert!(parsed.starts_with("flac_md5:0123456789abcdef1032547698badcfe_frames:"));

        let flac_zero_md5 = build_flac([0u8; 16], 0, &frames);
        assert_streaming_parity(&flac_zero_md5, "valid_zero_md5.flac");
        let parsed_zero = extract_audio_content_hash_from_bytes(&flac_zero_md5).unwrap();
        assert!(parsed_zero.starts_with("flac_frames:"));
    }

    #[test]
    fn streaming_parity_malformed_flac_blocks() {
        // First metadata block declares length exceeding EOF.
        let mut malformed_first = Vec::new();
        malformed_first.extend_from_slice(b"fLaC");
        malformed_first.extend_from_slice(&[0x00, 0x01, 0x00, 0x00]); // length 65536
        malformed_first.extend_from_slice(b"short_truncated_payload");
        assert_streaming_parity(&malformed_first, "malformed_first.flac");

        // Valid STREAMINFO with MD5 followed by a malformed block exceeding EOF.
        let mut malformed_second = build_flac([7u8; 16], 0, &[]);
        malformed_second[4] = 0x00; // clear is_last on STREAMINFO
        malformed_second.extend_from_slice(&[0x84, 0x05, 0x00, 0x00]); // huge length
        malformed_second.extend_from_slice(b"trailing_bytes_after_bad_hdr");
        assert_streaming_parity(&malformed_second, "malformed_second.flac");

        // Valid STREAMINFO (not last) followed by fewer than 4 trailing bytes.
        let mut short_tail = build_flac([9u8; 16], 0, &[]);
        short_tail[4] = 0x00;
        short_tail.extend_from_slice(&[0xDE, 0xAD]);
        assert_streaming_parity(&short_tail, "short_tail.flac");

        // Header-only FLAC
        assert_streaming_parity(b"fLaC", "header_only.flac");
    }

    #[test]
    fn streaming_parity_mp4_32bit_64bit_and_fallback() {
        // 32-bit ftyp + 32-bit mdat (> 64 KiB) + trailing moov box
        let mut mp4_32 = Vec::new();
        mp4_32.extend_from_slice(&16u32.to_be_bytes());
        mp4_32.extend_from_slice(b"ftyp");
        mp4_32.extend_from_slice(b"M4A \0\0\0\0");

        let mdat_payload = vec![0x3Cu8; 140 * 1024];
        let mdat_size = (8 + mdat_payload.len()) as u32;
        mp4_32.extend_from_slice(&mdat_size.to_be_bytes());
        mp4_32.extend_from_slice(b"mdat");
        mp4_32.extend_from_slice(&mdat_payload);

        mp4_32.extend_from_slice(&16u32.to_be_bytes());
        mp4_32.extend_from_slice(b"moov");
        mp4_32.extend_from_slice(b"12345678");
        assert_streaming_parity(&mp4_32, "mp4_32bit.m4a");
        assert!(extract_audio_content_hash_from_bytes(&mp4_32)
            .unwrap()
            .starts_with("mp4_mdat:"));

        // 64-bit extended mdat box (box_len == 1) + trailing free box
        let mut mp4_64 = Vec::new();
        mp4_64.extend_from_slice(&16u32.to_be_bytes());
        mp4_64.extend_from_slice(b"ftyp");
        mp4_64.extend_from_slice(b"isom\0\0\0\0");

        let mdat64_payload = vec![0x7Eu8; 130 * 1024];
        let mdat64_total_len = (16 + mdat64_payload.len()) as u64;
        mp4_64.extend_from_slice(&1u32.to_be_bytes());
        mp4_64.extend_from_slice(b"mdat");
        mp4_64.extend_from_slice(&mdat64_total_len.to_be_bytes());
        mp4_64.extend_from_slice(&mdat64_payload);

        mp4_64.extend_from_slice(&12u32.to_be_bytes());
        mp4_64.extend_from_slice(b"free");
        mp4_64.extend_from_slice(b"ABCD");
        assert_streaming_parity(&mp4_64, "mp4_64bit.m4a");
        assert!(extract_audio_content_hash_from_bytes(&mp4_64)
            .unwrap()
            .starts_with("mp4_mdat:"));

        // MP4 with box_len == 0 mdat (extends to EOF)
        let mut mp4_eof = Vec::new();
        mp4_eof.extend_from_slice(&16u32.to_be_bytes());
        mp4_eof.extend_from_slice(b"ftyp");
        mp4_eof.extend_from_slice(b"M4A \0\0\0\0");
        mp4_eof.extend_from_slice(&0u32.to_be_bytes());
        mp4_eof.extend_from_slice(b"mdat");
        mp4_eof.extend_from_slice(&vec![0x11u8; 70 * 1024]);
        assert_streaming_parity(&mp4_eof, "mp4_eof_mdat.m4a");

        // MP4 without any mdat box -> falls back to generic_payload
        let mut mp4_no_mdat = Vec::new();
        mp4_no_mdat.extend_from_slice(&16u32.to_be_bytes());
        mp4_no_mdat.extend_from_slice(b"ftyp");
        mp4_no_mdat.extend_from_slice(b"M4A \0\0\0\0");
        mp4_no_mdat.extend_from_slice(&16u32.to_be_bytes());
        mp4_no_mdat.extend_from_slice(b"moov");
        mp4_no_mdat.extend_from_slice(b"metadata");
        assert_streaming_parity(&mp4_no_mdat, "mp4_no_mdat.m4a");
        assert!(extract_audio_content_hash_from_bytes(&mp4_no_mdat)
            .unwrap()
            .starts_with("generic_payload:"));
    }

    #[test]
    fn streaming_parity_generic_and_short_files() {
        let generic_bytes: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        assert_streaming_parity(&generic_bytes, "generic.bin");
        assert!(extract_audio_content_hash_from_bytes(&generic_bytes)
            .unwrap()
            .starts_with("generic_payload:"));

        assert_streaming_parity(&[], "empty.bin");
        assert_streaming_parity(&[0x42], "one_byte.bin");
        assert_streaming_parity(b"fLa", "three_bytes.bin");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tokio_current_thread_stays_responsive_during_baseline_and_validation() {
        let dir = TempDir::new().unwrap();
        let flac_path = dir.path().join("large_fixture.flac");
        let frames = vec![0xA5u8; 24 * 1024 * 1024];
        let flac_bytes = build_flac([0x33u8; 16], 0, &frames);
        std::fs::write(&flac_path, &flac_bytes).unwrap();

        let done = Arc::new(AtomicBool::new(false));
        let done_clone = Arc::clone(&done);
        let ticks = Arc::new(AtomicU64::new(0));
        let ticks_clone = Arc::clone(&ticks);
        let max_gap_us = Arc::new(AtomicU64::new(0));
        let max_gap_clone = Arc::clone(&max_gap_us);

        let ticker = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            let mut last = Instant::now();
            while !done_clone.load(Ordering::Relaxed) {
                interval.tick().await;
                let now = Instant::now();
                let gap = now.duration_since(last).as_micros() as u64;
                max_gap_clone.fetch_max(gap, Ordering::Relaxed);
                ticks_clone.fetch_add(1, Ordering::Relaxed);
                last = now;
            }
        });

        tokio::task::yield_now().await;

        let baseline = compute_repair_baseline(&flac_path, None)
            .await
            .expect("compute_repair_baseline failed");
        let status = validate_repair_baseline(&baseline, &flac_path, None).await;
        assert!(status.is_valid(), "expected valid baseline");

        done.store(true, Ordering::Relaxed);
        ticker.await.expect("ticker task panicked");

        let tick_count = ticks.load(Ordering::Relaxed);
        let max_gap_ms = max_gap_us.load(Ordering::Relaxed) as f64 / 1000.0;
        assert!(
            tick_count >= 5,
            "Expected concurrent 5 ms ticker to advance during hashing, got only {tick_count} ticks (max gap: {max_gap_ms:.2} ms)"
        );
        assert!(
            max_gap_ms < 100.0,
            "Tokio current_thread stalled during guardrail hashing: max tick gap was {max_gap_ms:.2} ms"
        );
    }
}
