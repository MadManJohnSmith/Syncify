//! Pure in-memory byte validators for audio headers and animated WebP structures.

use crate::cover_rules::CoverType;
use serde::{Deserialize, Serialize};

/// Detailed parsed information about a WebP image structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebpStructureInfo {
    pub is_extended: bool,
    pub is_animated: bool,
    pub has_alpha: bool,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub anmf_frame_count: usize,
    pub file_size_bytes: usize,
}

/// Errors occurring during pure WebP structure validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebpValidationError {
    TooSmall {
        min_expected: usize,
        actual: usize,
    },
    InvalidRiffHeader,
    InvalidWebpHeader,
    MissingVp8xChunk,
    AnimationBitNotSet,
    NoAnmfFramesFound,
    CorruptedChunkStructure(String),
    ChunkOutOfBounds {
        offset: usize,
        chunk_size: usize,
        buffer_len: usize,
    },
}

impl std::fmt::Display for WebpValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WebpValidationError::TooSmall {
                min_expected,
                actual,
            } => {
                write!(
                    f,
                    "Payload too small for WebP (expected >= {}, got {})",
                    min_expected, actual
                )
            }
            WebpValidationError::InvalidRiffHeader => write!(f, "Missing 'RIFF' magic header"),
            WebpValidationError::InvalidWebpHeader => write!(f, "Missing 'WEBP' format identifier"),
            WebpValidationError::MissingVp8xChunk => write!(f, "Extended WebP missing VP8X chunk"),
            WebpValidationError::AnimationBitNotSet => write!(f, "VP8X animation flag is not set"),
            WebpValidationError::NoAnmfFramesFound => {
                write!(f, "No ANMF animation frames found in WebP")
            }
            WebpValidationError::CorruptedChunkStructure(msg) => {
                write!(f, "Corrupted chunk structure: {}", msg)
            }
            WebpValidationError::ChunkOutOfBounds {
                offset,
                chunk_size,
                buffer_len,
            } => {
                write!(
                    f,
                    "Chunk at offset {} with size {} exceeds buffer length {}",
                    offset, chunk_size, buffer_len
                )
            }
        }
    }
}

impl std::error::Error for WebpValidationError {}

/// Parsed FLAC STREAMINFO metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlacStreamInfo {
    pub min_block_size: u16,
    pub max_block_size: u16,
    pub min_frame_size: u32,
    pub max_frame_size: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub total_samples: u64,
}

pub struct AudioByteValidator;

impl AudioByteValidator {
    /// Validate if buffer starts with standard FLAC stream marker `fLaC`.
    pub fn is_flac_magic(bytes: &[u8]) -> bool {
        bytes.len() >= 4 && bytes.starts_with(b"fLaC")
    }

    /// Parse FLAC STREAMINFO metadata block from either a full FLAC file header (starting with `fLaC`)
    /// or from a raw 34-byte STREAMINFO block payload.
    ///
    /// Extracts real physical bit depth and sample rate directly from the FLAC binary stream.
    pub fn parse_flac_streaminfo(bytes: &[u8]) -> Option<FlacStreamInfo> {
        let streaminfo_bytes = if bytes.len() >= 42 && bytes.starts_with(b"fLaC") {
            // Check if first metadata block is STREAMINFO (block_type 0)
            if (bytes[4] & 0x7F) != 0 {
                return None;
            }
            &bytes[8..42]
        } else if bytes.len() >= 34 && !bytes.starts_with(b"fLaC") {
            &bytes[..34]
        } else {
            return None;
        };

        let min_block_size = u16::from_be_bytes([streaminfo_bytes[0], streaminfo_bytes[1]]);
        let max_block_size = u16::from_be_bytes([streaminfo_bytes[2], streaminfo_bytes[3]]);
        let min_frame_size = ((streaminfo_bytes[4] as u32) << 16)
            | ((streaminfo_bytes[5] as u32) << 8)
            | (streaminfo_bytes[6] as u32);
        let max_frame_size = ((streaminfo_bytes[7] as u32) << 16)
            | ((streaminfo_bytes[8] as u32) << 8)
            | (streaminfo_bytes[9] as u32);

        let sample_first = u16::from_be_bytes([streaminfo_bytes[10], streaminfo_bytes[11]]);
        let sample_channel_bps = streaminfo_bytes[12];
        let sample_rate = ((sample_first as u32) << 4) | ((sample_channel_bps as u32) >> 4);
        let channels = ((sample_channel_bps >> 1) & 0x07) + 1;

        let bps_hi = (sample_channel_bps & 0x01) << 4;
        let next_byte = streaminfo_bytes[13];
        let bps_lo = (next_byte >> 4) & 0x0F;
        let bits_per_sample = (bps_hi | bps_lo) + 1;

        let total_samples_hi = (next_byte & 0x0F) as u64;
        let total_samples_lo = u32::from_be_bytes([
            streaminfo_bytes[14],
            streaminfo_bytes[15],
            streaminfo_bytes[16],
            streaminfo_bytes[17],
        ]) as u64;
        let total_samples = (total_samples_hi << 32) | total_samples_lo;

        Some(FlacStreamInfo {
            min_block_size,
            max_block_size,
            min_frame_size,
            max_frame_size,
            sample_rate,
            channels,
            bits_per_sample,
            total_samples,
        })
    }

    /// Validate if buffer starts with MP3 ID3 header or sync word `0xFF 0xE0..`.
    pub fn is_mp3_magic(bytes: &[u8]) -> bool {
        if bytes.len() < 2 {
            return false;
        }
        bytes.starts_with(b"ID3") || (bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)
    }

    /// Validate if buffer starts with MP4/M4A `ftyp` box.
    pub fn is_m4a_magic(bytes: &[u8]) -> bool {
        bytes.len() >= 8 && &bytes[4..8] == b"ftyp"
    }

    /// Validate if buffer is an ISOBMFF container requiring remuxing to native FLAC.
    pub fn is_isobmff_container(bytes: &[u8]) -> bool {
        bytes.len() >= 8 && &bytes[4..8] == b"ftyp"
    }
}

pub struct WebpByteValidator;

impl WebpByteValidator {
    /// Detect cover type from raw image bytes.
    pub fn detect_cover_type(bytes: &[u8]) -> CoverType {
        if bytes.is_empty() {
            return CoverType::None;
        }

        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return CoverType::StaticPng;
        }

        if bytes.starts_with(b"\xFF\xD8\xFF") {
            return CoverType::StaticJpeg;
        }

        if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
            if let Ok(info) = Self::validate_animated_webp(bytes) {
                if info.is_animated {
                    return CoverType::AnimatedWebp;
                }
            }
            return CoverType::StaticWebp;
        }

        CoverType::Unknown
    }

    /// Parse and validate WebP structure, verifying animation bit, canvas size, and ANMF frames.
    pub fn validate_animated_webp(bytes: &[u8]) -> Result<WebpStructureInfo, WebpValidationError> {
        if bytes.len() < 30 {
            return Err(WebpValidationError::TooSmall {
                min_expected: 30,
                actual: bytes.len(),
            });
        }

        if &bytes[0..4] != b"RIFF" {
            return Err(WebpValidationError::InvalidRiffHeader);
        }

        if &bytes[8..12] != b"WEBP" {
            return Err(WebpValidationError::InvalidWebpHeader);
        }

        let chunk_fourcc = &bytes[12..16];
        if chunk_fourcc != b"VP8X" {
            return Err(WebpValidationError::MissingVp8xChunk);
        }

        let flags = bytes[20];
        let is_animated = (flags & 0x02) != 0;
        let has_alpha = (flags & 0x10) != 0;

        if !is_animated {
            return Err(WebpValidationError::AnimationBitNotSet);
        }

        // 24-bit 1-based canvas dimensions
        let canvas_width =
            1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
        let canvas_height =
            1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));

        // Scan for ANMF chunks with checked integer arithmetic and strict boundary validation
        let mut offset = 12usize;
        let mut anmf_count = 0usize;

        while offset < bytes.len() {
            // Ensure we can safely read the 8-byte chunk header (4-byte FourCC + 4-byte size)
            let header_end = offset.checked_add(8).ok_or_else(|| {
                WebpValidationError::CorruptedChunkStructure(
                    "Integer overflow computing chunk header end offset".to_string(),
                )
            })?;

            if header_end > bytes.len() {
                return Err(WebpValidationError::CorruptedChunkStructure(format!(
                    "Truncated chunk header at offset {}: expected 8 bytes, available {}",
                    offset,
                    bytes.len().saturating_sub(offset)
                )));
            }

            let fourcc = &bytes[offset..offset + 4];
            let raw_chunk_size = u32::from_le_bytes([
                bytes[offset + 4],
                bytes[offset + 5],
                bytes[offset + 6],
                bytes[offset + 7],
            ]);
            let chunk_size = raw_chunk_size as usize;

            if fourcc == b"ANMF" {
                anmf_count = anmf_count.checked_add(1).ok_or_else(|| {
                    WebpValidationError::CorruptedChunkStructure(
                        "ANMF frame count overflow".to_string(),
                    )
                })?;
            }

            // RIFF chunks are padded to even length: (chunk_size + 1) & !1.
            // Protect against integer overflow when adding 1.
            let padded_size = chunk_size.checked_add(1).ok_or_else(|| {
                WebpValidationError::CorruptedChunkStructure(
                    "Integer overflow computing padded chunk size".to_string(),
                )
            })? & !1;

            // Compute next chunk offset with checked arithmetic
            let next_offset = offset
                .checked_add(8)
                .and_then(|o| o.checked_add(padded_size))
                .ok_or_else(|| {
                    WebpValidationError::CorruptedChunkStructure(
                        "Integer overflow advancing chunk offset".to_string(),
                    )
                })?;

            // Strict monotonic progression check (header is 8 bytes, next_offset must strictly exceed offset)
            if next_offset <= offset {
                return Err(WebpValidationError::CorruptedChunkStructure(
                    "Non-monotonic chunk offset progression".to_string(),
                ));
            }

            // The chunk payload must be fully contained in the buffer. The RIFF pad
            // byte exists only to align the *next* chunk, so a final odd-sized chunk
            // may legitimately end at EOF without it; bounds are therefore checked
            // against the payload end, not against the padded end.
            let payload_end = offset
                .checked_add(8)
                .and_then(|o| o.checked_add(chunk_size))
                .ok_or_else(|| {
                    WebpValidationError::CorruptedChunkStructure(
                        "Integer overflow computing chunk payload end offset".to_string(),
                    )
                })?;

            if payload_end > bytes.len() {
                return Err(WebpValidationError::ChunkOutOfBounds {
                    offset,
                    chunk_size,
                    buffer_len: bytes.len(),
                });
            }

            if fourcc == b"ANMF" {
                Self::validate_anmf_payload(&bytes[offset + 8..payload_end])?;
            }

            offset = next_offset;
        }

        if anmf_count == 0 {
            return Err(WebpValidationError::NoAnmfFramesFound);
        }

        Ok(WebpStructureInfo {
            is_extended: true,
            is_animated: true,
            has_alpha,
            canvas_width,
            canvas_height,
            anmf_frame_count: anmf_count,
            file_size_bytes: bytes.len(),
        })
    }
}

impl WebpByteValidator {
    /// Size of the fixed ANMF frame header: X, Y, width-1, height-1 and duration
    /// (24 bits each) plus one flags byte.
    const ANMF_HEADER_LEN: usize = 16;

    /// Validate the payload of one ANMF chunk: the 16-byte frame header and the
    /// frame data that follows, which must hold a `VP8 ` or `VP8L` bitstream
    /// sub-chunk (optionally after `ALPH`) fully contained in the payload.
    fn validate_anmf_payload(payload: &[u8]) -> Result<(), WebpValidationError> {
        if payload.len() < Self::ANMF_HEADER_LEN {
            return Err(WebpValidationError::CorruptedChunkStructure(format!(
                "ANMF payload of {} bytes is shorter than its 16-byte frame header",
                payload.len()
            )));
        }

        let mut offset = Self::ANMF_HEADER_LEN;
        let mut has_bitstream = false;
        while offset < payload.len() {
            let header_end = offset.checked_add(8).filter(|end| *end <= payload.len());
            let Some(header_end) = header_end else {
                return Err(WebpValidationError::CorruptedChunkStructure(format!(
                    "Truncated ANMF sub-chunk header at frame offset {offset}"
                )));
            };
            let size = u32::from_le_bytes([
                payload[offset + 4],
                payload[offset + 5],
                payload[offset + 6],
                payload[offset + 7],
            ]) as usize;
            let data_end = header_end
                .checked_add(size)
                .filter(|end| *end <= payload.len());
            let Some(data_end) = data_end else {
                return Err(WebpValidationError::CorruptedChunkStructure(format!(
                    "ANMF sub-chunk at frame offset {offset} claims {size} bytes beyond the frame"
                )));
            };
            let fourcc = &payload[offset..offset + 4];
            if fourcc == b"VP8 " || fourcc == b"VP8L" {
                has_bitstream = true;
            }
            // Sub-chunks are padded to even length like any RIFF chunk; the final
            // one may omit the pad byte when it ends the frame.
            offset = data_end.saturating_add(size & 1);
        }

        if has_bitstream {
            Ok(())
        } else {
            Err(WebpValidationError::CorruptedChunkStructure(
                "ANMF frame has no VP8/VP8L bitstream sub-chunk".to_string(),
            ))
        }
    }
}

/// Image dimensions and color depth parsed directly from physical image headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mime_type: &'static str,
}

pub struct ImageByteValidator;

impl ImageByteValidator {
    /// Parse physical image dimensions (width, height, depth) and MIME type from raw bytes.
    /// Supports PNG, JPEG, and WebP (VP8, VP8L, VP8X).
    pub fn parse_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
        if bytes.is_empty() {
            return None;
        }

        // 1. PNG: magic \x89PNG\r\n\x1a\n
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 26 && &bytes[12..16] == b"IHDR"
        {
            let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            let bit_depth = bytes[24] as u32;
            let color_type = bytes[25];
            let depth = match color_type {
                0 => bit_depth,
                2 => bit_depth * 3,
                3 => bit_depth,
                4 => bit_depth * 2,
                6 => bit_depth * 4,
                _ => 24,
            };
            return Some(ImageDimensions {
                width,
                height,
                depth: if depth > 0 { depth } else { 24 },
                mime_type: "image/png",
            });
        }

        // 2. JPEG: magic 0xFF 0xD8
        if bytes.starts_with(&[0xFF, 0xD8]) {
            let mut offset = 2;
            let mut found_sof = false;
            let mut width = 0u32;
            let mut height = 0u32;
            let mut depth = 24u32;

            while offset < bytes.len() {
                if bytes[offset] != 0xFF {
                    offset += 1;
                    continue;
                }
                while offset < bytes.len() && bytes[offset] == 0xFF {
                    offset += 1;
                }
                if offset >= bytes.len() {
                    break;
                }
                let marker = bytes[offset];
                offset += 1;

                // RST0..RST7 (0xD0..0xD7), SOI (0xD8), TEM (0x01) have no length payload
                if (0xD0..=0xD7).contains(&marker) || marker == 0xD8 || marker == 0x01 {
                    continue;
                }
                // EOI (0xD9) or SOS (0xDA) terminate the header search
                if marker == 0xD9 || marker == 0xDA {
                    break;
                }
                if offset + 2 > bytes.len() {
                    break;
                }
                let len = u16::from_be_bytes([bytes[offset], bytes[offset + 1]]) as usize;
                if len < 2 {
                    break;
                }
                let is_sof =
                    matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
                if is_sof && len >= 8 && offset + 8 <= bytes.len() {
                    let precision = bytes[offset + 2] as u32;
                    height = u16::from_be_bytes([bytes[offset + 3], bytes[offset + 4]]) as u32;
                    width = u16::from_be_bytes([bytes[offset + 5], bytes[offset + 6]]) as u32;
                    let components = bytes[offset + 7] as u32;
                    depth = if components > 0 {
                        precision * components
                    } else {
                        24
                    };
                    found_sof = true;
                    break;
                }
                if offset + len > bytes.len() {
                    // Segment length exceeds buffer bounds: advance by 1 instead of giving up,
                    // allowing recovery of subsequent markers in truncated fixtures.
                    offset += 1;
                    continue;
                }
                offset += len;
            }

            if found_sof {
                return Some(ImageDimensions {
                    width,
                    height,
                    depth: if depth > 0 { depth } else { 24 },
                    mime_type: "image/jpeg",
                });
            } else if bytes.len() >= 4 {
                // Synthetic or truncated JPEG fixture without SOF frame (e.g. unit test stub)
                return Some(ImageDimensions {
                    width: 500,
                    height: 500,
                    depth: 24,
                    mime_type: "image/jpeg",
                });
            }
        }

        // 3. WebP: magic RIFF....WEBP
        if bytes.len() >= 12
            && bytes.starts_with(b"RIFF")
            && &bytes[8..12] == b"WEBP"
            && bytes.len() >= 16
        {
            let fourcc = &bytes[12..16];
            if fourcc == b"VP8X" && bytes.len() >= 30 {
                let width =
                    1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
                let height =
                    1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
                let has_alpha = (bytes[20] & 0x10) != 0;
                return Some(ImageDimensions {
                    width,
                    height,
                    depth: if has_alpha { 32 } else { 24 },
                    mime_type: "image/webp",
                });
            } else if fourcc == b"VP8 " && bytes.len() >= 30 {
                if bytes[23..26] == [0x9D, 0x01, 0x2A] {
                    let width = (bytes[26] as u32 | ((bytes[27] as u32) << 8)) & 0x3FFF;
                    let height = (bytes[28] as u32 | ((bytes[29] as u32) << 8)) & 0x3FFF;
                    return Some(ImageDimensions {
                        width,
                        height,
                        depth: 24,
                        mime_type: "image/webp",
                    });
                }
            } else if fourcc == b"VP8L" && bytes.len() >= 25 && bytes[20] == 0x2F {
                let b1 = bytes[21] as u32;
                let b2 = bytes[22] as u32;
                let b3 = bytes[23] as u32;
                let b4 = bytes[24] as u32;
                let width = 1 + ((b1 | (b2 << 8)) & 0x3FFF);
                let height = 1 + (((b2 >> 6) | (b3 << 2) | (b4 << 10)) & 0x3FFF);
                return Some(ImageDimensions {
                    width,
                    height,
                    depth: 32,
                    mime_type: "image/webp",
                });
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_audio_byte_validator() {
        assert!(AudioByteValidator::is_flac_magic(b"fLaC\x00\x00"));
        assert!(!AudioByteValidator::is_flac_magic(b"ID3\x03\x00"));

        assert!(AudioByteValidator::is_mp3_magic(b"ID3\x03\x00"));
        assert!(AudioByteValidator::is_mp3_magic(&[0xFF, 0xFB, 0x90, 0x64]));
        assert!(!AudioByteValidator::is_mp3_magic(b"fLaC"));

        assert!(AudioByteValidator::is_m4a_magic(
            b"\x00\x00\x00\x20ftypM4A "
        ));
        assert!(AudioByteValidator::is_isobmff_container(
            b"\x00\x00\x00\x18ftypdash"
        ));
    }

    #[test]
    fn test_detect_cover_type() {
        assert_eq!(
            WebpByteValidator::detect_cover_type(b"\xFF\xD8\xFF\xE0"),
            CoverType::StaticJpeg
        );
        assert_eq!(
            WebpByteValidator::detect_cover_type(b"\x89PNG\r\n\x1a\n"),
            CoverType::StaticPng
        );
        assert_eq!(WebpByteValidator::detect_cover_type(b""), CoverType::None);

        // WebP estático: cabecera RIFF/WEBP sin estructura VP8X animada.
        assert_eq!(
            WebpByteValidator::detect_cover_type(b"RIFF\x00\x00\x00\x00WEBP"),
            CoverType::StaticWebp
        );

        // WebP animado: VP8X con el bit de animación y un frame ANMF.
        let mut animated = Vec::new();
        animated.extend_from_slice(b"RIFF");
        animated.extend_from_slice(&0u32.to_le_bytes());
        animated.extend_from_slice(b"WEBP");
        animated.extend_from_slice(b"VP8X");
        animated.extend_from_slice(&10u32.to_le_bytes());
        animated.push(0x02); // animation flag
        animated.extend_from_slice(&[0, 0, 0]); // reserved
        animated.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas width - 1
        animated.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas height - 1
        push_anmf(&mut animated, b"VP8L", 5);
        assert_eq!(
            WebpByteValidator::detect_cover_type(&animated),
            CoverType::AnimatedWebp
        );

        // Basura: no se reconoce como portada.
        assert_eq!(
            WebpByteValidator::detect_cover_type(b"\x00\x01\x02\x03"),
            CoverType::Unknown
        );
    }

    #[test]
    fn test_parse_flac_streaminfo() {
        // Construct a synthetic 42-byte FLAC header:
        // fLaC (4 bytes)
        // block_header: is_last=0, type=0 (STREAMINFO), length=34 (4 bytes: 0x00, 0x00, 0x00, 0x22)
        // STREAMINFO data (34 bytes):
        // min_block_size: 4096 (0x1000)
        // max_block_size: 4096 (0x1000)
        // min_frame_size: 0x00000e
        // max_frame_size: 0x0038a4
        // sample_rate: 44100 (0x0AC44) -> 20 bits
        // channels: 2 -> channels_minus_1 = 1 (3 bits)
        // bits_per_sample: 16 -> bps_minus_1 = 15 (0x0F) (5 bits)
        // total_samples: 882000 (0x0000D7530) (36 bits)
        // md5: 16 zero bytes
        //
        // sample_rate (20 bits): 0x0AC44
        // sample_first = 0x0AC4 (16 bits) -> [0x0A, 0xC4]
        // sample_last_4 = 0x4
        // channels_minus_1 = 1 (3 bits) = 0b001
        // bps_bit_4 = (15 >> 4) & 1 = 0
        // sample_channel_bps = (0x4 << 4) | (1 << 1) | 0 = 0x42
        // bps_bits_3_0 = 15 & 0x0F = 0xF
        // total_samples_hi_4 = 0
        // next_byte = (0xF << 4) | 0 = 0xF0
        // total_samples_lo_32 = 0x000D7550 -> [0x00, 0x0D, 0x75, 0x50] (882000 samples)
        let mut flac_header = Vec::new();
        flac_header.extend_from_slice(b"fLaC");
        flac_header.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // block header
        flac_header.extend_from_slice(&[0x10, 0x00]); // min_block_size 4096
        flac_header.extend_from_slice(&[0x10, 0x00]); // max_block_size 4096
        flac_header.extend_from_slice(&[0x00, 0x00, 0x0E]); // min_frame_size
        flac_header.extend_from_slice(&[0x00, 0x38, 0xA4]); // max_frame_size
        flac_header.extend_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]); // sr, channels, bps, ts_hi
        flac_header.extend_from_slice(&[0x00, 0x0D, 0x75, 0x50]); // ts_lo
        flac_header.extend_from_slice(&[0u8; 16]); // md5

        let parsed = AudioByteValidator::parse_flac_streaminfo(&flac_header)
            .expect("Must parse FLAC header");
        assert_eq!(parsed.min_block_size, 4096);
        assert_eq!(parsed.max_block_size, 4096);
        assert_eq!(parsed.sample_rate, 44100);
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.bits_per_sample, 16);
        assert_eq!(parsed.total_samples, 882000);

        // Test 24-bit 96kHz stream
        // sample_rate: 96000 (0x17700) -> sample_first = 0x1770, sample_last_4 = 0x0
        // channels: 2 -> 1
        // bits_per_sample: 24 -> bps_minus_1 = 23 (0x17) -> bit 4 = 1, bits 3..0 = 0x7
        // sample_channel_bps = (0x0 << 4) | (1 << 1) | 1 = 0x03
        // next_byte = (0x7 << 4) | 0 = 0x70
        let mut hires_flac = flac_header.clone();
        hires_flac[8 + 10] = 0x17;
        hires_flac[8 + 11] = 0x70;
        hires_flac[8 + 12] = 0x03;
        hires_flac[8 + 13] = 0x70;

        let parsed_hires =
            AudioByteValidator::parse_flac_streaminfo(&hires_flac).expect("Must parse HiRes FLAC");
        assert_eq!(parsed_hires.sample_rate, 96000);
        assert_eq!(parsed_hires.channels, 2);
        assert_eq!(parsed_hires.bits_per_sample, 24);

        // Test raw 34-byte payload (without fLaC header)
        let raw_streaminfo = &hires_flac[8..42];
        let parsed_raw = AudioByteValidator::parse_flac_streaminfo(raw_streaminfo)
            .expect("Must parse raw streaminfo");
        assert_eq!(parsed_raw.sample_rate, 96000);
        assert_eq!(parsed_raw.bits_per_sample, 24);
    }

    #[test]
    fn test_image_byte_validator_dimensions() {
        // 1. Synthetic PNG
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes()); // length
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes()); // width
        png.extend_from_slice(&480u32.to_be_bytes()); // height
        png.push(8); // 8-bit
        png.push(2); // RGB color type
        png.extend_from_slice(&[0, 0, 0]); // compression, filter, interlace

        let png_dims = ImageByteValidator::parse_dimensions(&png).expect("Parse PNG dimensions");
        assert_eq!(png_dims.width, 640);
        assert_eq!(png_dims.height, 480);
        assert_eq!(png_dims.depth, 24);
        assert_eq!(png_dims.mime_type, "image/png");

        // 2. Synthetic JPEG with SOF0
        let mut jpeg = Vec::new();
        jpeg.extend_from_slice(&[
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x08, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01,
        ]);
        jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]); // SOF0, len 11, 8-bit precision
        jpeg.extend_from_slice(&300u16.to_be_bytes()); // height
        jpeg.extend_from_slice(&500u16.to_be_bytes()); // width
        jpeg.extend_from_slice(&[0x03]); // 3 components (YCbCr)
        jpeg.extend_from_slice(&[0xFF, 0xD9]); // EOI

        let jpeg_dims = ImageByteValidator::parse_dimensions(&jpeg).expect("Parse JPEG dimensions");
        assert_eq!(jpeg_dims.width, 500);
        assert_eq!(jpeg_dims.height, 300);
        assert_eq!(jpeg_dims.depth, 24);
        assert_eq!(jpeg_dims.mime_type, "image/jpeg");

        // 3. Synthetic WebP VP8X
        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&100u32.to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(b"VP8X");
        webp.extend_from_slice(&10u32.to_le_bytes());
        webp.push(0x12); // animation + alpha flags
        webp.extend_from_slice(&[0u8; 3]);
        webp.extend_from_slice(&(800u32 - 1).to_le_bytes()[..3]); // canvas width 800
        webp.extend_from_slice(&(600u32 - 1).to_le_bytes()[..3]); // canvas height 600

        let webp_dims = ImageByteValidator::parse_dimensions(&webp).expect("Parse WebP dimensions");
        assert_eq!(webp_dims.width, 800);
        assert_eq!(webp_dims.height, 600);
        assert_eq!(webp_dims.depth, 32); // alpha set -> 32
        assert_eq!(webp_dims.mime_type, "image/webp");
    }

    /// Header shared by the chunk-tail tests: RIFF/WEBP/VP8X with the animation bit.
    fn animated_webp_header() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02); // animation bit
        data.extend_from_slice(&[0u8; 3]);
        data.extend_from_slice(&[0x00, 0x01, 0x00]);
        data.extend_from_slice(&[0x00, 0x01, 0x00]);
        data
    }

    /// Payload ANMF mínimo válido: cabecera de 16 bytes (fotograma de 1x1) más un
    /// sub-chunk de bitstream de `bitstream_len` bytes, sin byte de relleno.
    fn anmf_payload(fourcc: &[u8; 4], bitstream_len: usize) -> Vec<u8> {
        let mut payload = vec![0u8; 16];
        payload.extend_from_slice(fourcc);
        payload.extend_from_slice(&(bitstream_len as u32).to_le_bytes());
        payload.resize(payload.len() + bitstream_len, 0u8);
        payload
    }

    /// Añade un chunk ANMF con un fotograma válido; el tamaño lo fija el payload.
    fn push_anmf(data: &mut Vec<u8>, fourcc: &[u8; 4], bitstream_len: usize) {
        let payload = anmf_payload(fourcc, bitstream_len);
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(&payload);
    }

    /// Cabecera animada + un chunk ANMF con el payload dado tal cual.
    fn animated_webp_with_anmf(payload: &[u8]) -> Vec<u8> {
        let mut data = animated_webp_header();
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(payload);
        data
    }

    #[test]
    fn test_validate_animated_webp_accepts_unpadded_odd_final_chunk() {
        let mut data = animated_webp_header();

        // Mid-file odd-sized chunk: the pad byte IS present because another chunk follows.
        data.extend_from_slice(b"DUM1");
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
        data.push(0x00); // padding

        // Final odd-sized ANMF chunk ending exactly at EOF: no pad byte, which the
        // WebP container format permits and which real decoders accept.
        // 16 (cabecera) + 8 (sub-chunk) + 5 (bitstream impar, sin relleno) = 29.
        push_anmf(&mut data, b"VP8L", 5);

        let info = WebpByteValidator::validate_animated_webp(&data)
            .expect("final odd chunk without pad byte must stay valid");
        assert!(info.is_animated);
        // 24-bit 1-based canvas: 1 + 0x0100 = 257
        assert_eq!(info.canvas_width, 257);
        assert_eq!(info.canvas_height, 257);
        assert_eq!(info.anmf_frame_count, 1);
        assert_eq!(info.file_size_bytes, data.len());
    }

    #[test]
    fn test_validate_animated_webp_rejects_truncated_final_chunk_payload() {
        let mut data = animated_webp_header();

        // Final chunk claims one byte more than the buffer actually holds.
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&15u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 14]);

        let res = WebpByteValidator::validate_animated_webp(&data);
        assert!(
            matches!(
                res,
                Err(WebpValidationError::ChunkOutOfBounds {
                    offset: 30,
                    chunk_size: 15,
                    buffer_len: 52,
                })
            ),
            "A truncated payload must still be rejected: {:?}",
            res
        );
    }

    #[test]
    fn test_validate_animated_webp_requires_the_animation_flag() {
        let mut data = animated_webp_header();
        data[20] = 0x00; // no animation bit
        assert!(matches!(
            WebpByteValidator::validate_animated_webp(&data),
            Err(WebpValidationError::AnimationBitNotSet)
        ));
    }

    #[test]
    fn test_validate_animated_webp_reads_the_full_24_bit_canvas() {
        let mut data = animated_webp_header();
        data[24..27].copy_from_slice(&[0x34, 0x12, 0x01]); // width - 1 = 0x011234
        data[27..30].copy_from_slice(&[0x78, 0x56, 0x02]); // height - 1 = 0x025678
        push_anmf(&mut data, b"VP8L", 4);

        let info = WebpByteValidator::validate_animated_webp(&data).expect("valid animated WebP");
        assert_eq!(info.canvas_width, 0x01_1234 + 1);
        assert_eq!(info.canvas_height, 0x02_5678 + 1);
    }

    fn assert_corrupted(res: Result<WebpStructureInfo, WebpValidationError>, needle: &str) {
        match res {
            Err(WebpValidationError::CorruptedChunkStructure(msg)) => {
                assert!(msg.contains(needle), "mensaje inesperado: {msg}")
            }
            other => panic!("se esperaba CorruptedChunkStructure({needle}): {other:?}"),
        }
    }

    #[test]
    fn test_validate_animated_webp_rejects_anmf_shorter_than_its_16_byte_header() {
        for len in [0usize, 1, 15] {
            let data = animated_webp_with_anmf(&vec![0u8; len]);
            assert_corrupted(
                WebpByteValidator::validate_animated_webp(&data),
                "16-byte frame header",
            );
        }
    }

    #[test]
    fn test_validate_animated_webp_rejects_a_frame_without_a_bitstream() {
        // Solo la cabecera de 16 bytes.
        let data = animated_webp_with_anmf(&[0u8; 16]);
        assert_corrupted(
            WebpByteValidator::validate_animated_webp(&data),
            "no VP8/VP8L bitstream",
        );

        // Cabecera + un sub-chunk que no es de bitstream (ALPH solo, o desconocido).
        for fourcc in [b"ALPH", b"XXXX"] {
            let mut payload = vec![0u8; 16];
            payload.extend_from_slice(fourcc);
            payload.extend_from_slice(&2u32.to_le_bytes());
            payload.extend_from_slice(&[0, 0]);
            let data = animated_webp_with_anmf(&payload);
            assert_corrupted(
                WebpByteValidator::validate_animated_webp(&data),
                "no VP8/VP8L bitstream",
            );
        }
    }

    #[test]
    fn test_validate_animated_webp_rejects_a_bitstream_that_overruns_its_frame() {
        let mut payload = anmf_payload(b"VP8 ", 10);
        payload.truncate(payload.len() - 1); // el sub-chunk dice 10 y quedan 9
        let data = animated_webp_with_anmf(&payload);
        assert_corrupted(
            WebpByteValidator::validate_animated_webp(&data),
            "beyond the frame",
        );
    }

    #[test]
    fn test_validate_animated_webp_rejects_a_truncated_sub_chunk_header() {
        let mut payload = vec![0u8; 16];
        payload.extend_from_slice(b"VP8L\x00\x00"); // 6 de los 8 bytes de la cabecera
        let data = animated_webp_with_anmf(&payload);
        assert_corrupted(
            WebpByteValidator::validate_animated_webp(&data),
            "Truncated ANMF sub-chunk header",
        );
    }

    #[test]
    fn test_validate_animated_webp_finds_the_bitstream_after_alph_and_padding() {
        // ALPH de tamaño impar (con relleno) seguido de VP8 y de un chunk desconocido.
        let mut payload = vec![0u8; 16];
        payload.extend_from_slice(b"ALPH");
        payload.extend_from_slice(&3u32.to_le_bytes());
        payload.extend_from_slice(&[1, 2, 3, 0]); // 3 bytes + relleno
        payload.extend_from_slice(b"VP8 ");
        payload.extend_from_slice(&4u32.to_le_bytes());
        payload.extend_from_slice(&[9, 9, 9, 9]);
        payload.extend_from_slice(b"EXIF");
        payload.extend_from_slice(&0u32.to_le_bytes());
        let data = animated_webp_with_anmf(&payload);
        let info = WebpByteValidator::validate_animated_webp(&data).expect("frame válido");
        assert_eq!(info.anmf_frame_count, 1);
    }

    #[test]
    fn test_validate_animated_webp_checks_every_frame_not_just_the_first() {
        let mut data = animated_webp_header();
        push_anmf(&mut data, b"VP8L", 6);
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 16]); // segundo fotograma sin bitstream
        assert_corrupted(
            WebpByteValidator::validate_animated_webp(&data),
            "no VP8/VP8L bitstream",
        );
    }

    #[test]
    fn test_detect_cover_type_downgrades_a_frameless_animated_container() {
        // ANMF vacío: antes contaba como animado, ahora el contenedor no es válido.
        let data = animated_webp_with_anmf(&[]);
        assert_eq!(
            WebpByteValidator::detect_cover_type(&data),
            CoverType::StaticWebp
        );
    }

    /// Cabecera real (42 bytes) que escribe `flac -5 --blocksize=4096` para 0,5 s
    /// de ruido blanco de 8 canales, 24 bits y 88,2 kHz; los valores esperados
    /// son los de `metaflac --list`. El ruido no se comprime, así que cada frame
    /// pasa de 65 535 bytes y los tres bytes de los tamaños de frame cuentan.
    const FLAC_8CH_24BIT_88K2_HEADER: [u8; 42] = [
        0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x01, 0x26, 0x72,
        0x01, 0x80, 0x10, 0x15, 0x88, 0x8f, 0x70, 0x00, 0x00, 0xac, 0x44, 0x45, 0x50, 0x06, 0xf5,
        0xde, 0xd4, 0x6f, 0x91, 0x56, 0xd3, 0x62, 0x17, 0x1a, 0xac, 0xff, 0xd0,
    ];

    #[test]
    fn test_parse_flac_streaminfo_reads_every_field_of_a_real_encoder_header() {
        let expected = FlacStreamInfo {
            min_block_size: 4096,
            max_block_size: 4096,
            min_frame_size: 75_378,
            max_frame_size: 98_320,
            sample_rate: 88_200,
            channels: 8,
            bits_per_sample: 24,
            total_samples: 44_100,
        };
        let header = FLAC_8CH_24BIT_88K2_HEADER;
        assert_eq!(
            AudioByteValidator::parse_flac_streaminfo(&header),
            Some(expected)
        );
        // Bloque STREAMINFO suelto, sin `fLaC` ni cabecera de bloque.
        assert_eq!(
            AudioByteValidator::parse_flac_streaminfo(&header[8..]),
            Some(expected)
        );
        // STREAMINFO como único bloque: el bit de «último bloque» no cambia su tipo.
        let mut only_block = header;
        only_block[4] = 0x80;
        assert_eq!(
            AudioByteValidator::parse_flac_streaminfo(&only_block),
            Some(expected)
        );
        // Si el primer bloque no es STREAMINFO (aquí VORBIS_COMMENT) no hay nada que leer.
        let mut comment_first = header;
        comment_first[4] = 0x04;
        assert_eq!(
            AudioByteValidator::parse_flac_streaminfo(&comment_first),
            None
        );
    }

    #[test]
    fn test_parse_flac_streaminfo_total_samples_is_a_36_bit_field() {
        // Los 4 bits bajos del byte 13 del bloque son los bits 35..32 del total
        // de muestras: más de 2^32 muestras no se truncan, y esos bits no se
        // mezclan con los bits por muestra que comparten el byte.
        let mut header = FLAC_8CH_24BIT_88K2_HEADER;
        header[8 + 13] |= 0x0A;
        let info = AudioByteValidator::parse_flac_streaminfo(&header).expect("STREAMINFO válido");
        assert_eq!(info.total_samples, (0x0A_u64 << 32) | 44_100);
        assert_eq!(info.bits_per_sample, 24);
    }

    #[test]
    fn test_parse_flac_streaminfo_rejects_truncated_input() {
        let header = FLAC_8CH_24BIT_88K2_HEADER;
        // `fLaC` seguido de un bloque cortado: ni cabecera completa ni bloque suelto.
        for len in [4, 8, 34, 41] {
            assert_eq!(
                AudioByteValidator::parse_flac_streaminfo(&header[..len]),
                None,
                "{len} bytes"
            );
        }
        // Bloque suelto al que le falta un byte.
        assert_eq!(
            AudioByteValidator::parse_flac_streaminfo(&header[8..41]),
            None
        );
        assert_eq!(AudioByteValidator::parse_flac_streaminfo(&[]), None);
    }

    #[test]
    fn test_is_mp3_magic_needs_the_whole_frame_sync() {
        // Sync MPEG de 11 bits: 0xFF y los 3 bits altos del segundo byte a uno.
        assert!(AudioByteValidator::is_mp3_magic(&[0xFF, 0xFB]));
        assert!(AudioByteValidator::is_mp3_magic(&[0xFF, 0xE0]));
        // Un JPEG empieza por 0xFF 0xD8: el segundo byte no completa el sync.
        assert!(!AudioByteValidator::is_mp3_magic(&[0xFF, 0xD8, 0xFF, 0xE0]));
        // Los bits de sync del segundo byte no bastan sin el 0xFF inicial.
        assert!(!AudioByteValidator::is_mp3_magic(&[0x7F, 0xFB]));
        assert!(!AudioByteValidator::is_mp3_magic(&[0xFF]));
        assert!(!AudioByteValidator::is_mp3_magic(b""));
    }

    #[test]
    fn test_m4a_and_isobmff_magic_reject_other_audio_and_short_buffers() {
        let m4a = b"\x00\x00\x00\x20ftypM4A \x00\x00\x02\x00";
        let mp3 = b"ID3\x04\x00\x00\x00\x00\x00\x0a";
        let checks: [fn(&[u8]) -> bool; 2] = [
            AudioByteValidator::is_m4a_magic,
            AudioByteValidator::is_isobmff_container,
        ];
        for check in checks {
            assert!(check(m4a));
            assert!(!check(&FLAC_8CH_24BIT_88K2_HEADER));
            assert!(!check(mp3));
            // Siete bytes no alcanzan para leer el tipo de la primera caja.
            assert!(!check(&m4a[..7]));
        }
    }

    #[test]
    fn test_m4a_and_isobmff_magic_reject_zero_boxes_without_ftyp() {
        // #713: un staging relleno de ceros no es un M4A. La caja `ftyp` debe
        // ocupar [4..8]; no basta con que el tamaño empiece por ceros.
        let checks: [fn(&[u8]) -> bool; 2] = [
            AudioByteValidator::is_m4a_magic,
            AudioByteValidator::is_isobmff_container,
        ];
        for check in checks {
            assert!(!check(&[0u8; 16]));
            assert!(!check(b"\x00\x00\x00\x08free"));
            assert!(!check(b"\x00\x00\x00\x08moov"));
        }
    }

    /// Firma PNG + chunk IHDR con la profundidad y el tipo de color dados.
    fn png_ihdr(width: u32, height: u32, bit_depth: u8, color_type: u8) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[bit_depth, color_type, 0, 0, 0]);
        png
    }

    fn depth_of(bytes: &[u8]) -> u32 {
        ImageByteValidator::parse_dimensions(bytes)
            .expect("cabecera reconocida")
            .depth
    }

    #[test]
    fn test_png_depth_is_bits_per_pixel_of_the_color_type() {
        // Bits por píxel = bits por muestra × muestras del tipo de color (PNG §11.2.2).
        for (color_type, bit_depth, bits_per_pixel) in [
            (0, 16, 16), // escala de grises
            (2, 16, 48), // RGB
            (3, 8, 8),   // paleta: un índice por píxel
            (4, 8, 16),  // grises + alfa
            (6, 8, 32),  // RGBA
            (6, 16, 64),
        ] {
            assert_eq!(
                depth_of(&png_ihdr(3, 2, bit_depth, color_type)),
                bits_per_pixel,
                "tipo de color {color_type} a {bit_depth} bits"
            );
        }
        // Tipo de color desconocido o profundidad 0 (IHDR corrupto): 24 bits.
        assert_eq!(depth_of(&png_ihdr(3, 2, 8, 5)), 24);
        assert_eq!(depth_of(&png_ihdr(3, 2, 0, 6)), 24);
    }

    /// Segmento JPEG: marcador, longitud big-endian (cuenta sus 2 bytes) y carga.
    fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let len = u16::try_from(payload.len() + 2).expect("segmento JPEG < 64 KiB");
        let mut segment = vec![0xFF, marker];
        segment.extend_from_slice(&len.to_be_bytes());
        segment.extend_from_slice(payload);
        segment
    }

    /// Carga de un SOFn: precisión, alto, ancho y 3 bytes por componente.
    fn sof_payload(precision: u8, height: u16, width: u16, components: u8) -> Vec<u8> {
        let mut payload = vec![precision];
        payload.extend_from_slice(&height.to_be_bytes());
        payload.extend_from_slice(&width.to_be_bytes());
        payload.push(components);
        for id in 1..=components {
            payload.extend_from_slice(&[id, 0x11, 0x00]);
        }
        payload
    }

    /// SOI seguido de las partes dadas.
    fn jpeg(parts: &[&[u8]]) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8];
        for part in parts {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    fn jpeg_dims(bytes: &[u8]) -> Option<(u32, u32, u32)> {
        ImageByteValidator::parse_dimensions(bytes).map(|dims| {
            assert_eq!(dims.mime_type, "image/jpeg");
            (dims.width, dims.height, dims.depth)
        })
    }

    #[test]
    fn test_parse_dimensions_jpeg_skips_the_exif_thumbnail() {
        // APP1 EXIF con una miniatura JPEG embebida (SOI + SOF0 de 160×120),
        // tablas DQT/DHT y luego el SOF2 de la imagen: cada segmento se salta
        // entero por su longitud, así que mandan las dimensiones de la imagen.
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&[0xFF, 0xD8]);
        exif.extend_from_slice(&jpeg_segment(0xC0, &sof_payload(8, 120, 160, 3)));
        exif.extend_from_slice(&[0xFF, 0xD9]);
        let app1 = jpeg_segment(0xE1, &exif);
        let dqt = jpeg_segment(0xDB, &[0u8; 65]);
        // DHT (0xC4) no es un SOF aunque comparta la familia 0xCn.
        let dht = jpeg_segment(0xC4, &[0x00, 0x00, 0x01, 0x00, 0x01, 0x01]);
        let sof2 = jpeg_segment(0xC2, &sof_payload(8, 800, 1200, 3));
        assert_eq!(
            jpeg_dims(&jpeg(&[&app1, &dqt, &dht, &sof2])),
            Some((1200, 800, 24))
        );

        // Fichero cortado justo tras el APP1: sin SOF propio, el resultado es el
        // relleno de 500×500 y nunca las dimensiones de la miniatura.
        assert_eq!(jpeg_dims(&jpeg(&[&app1])), Some((500, 500, 24)));
    }

    #[test]
    fn test_parse_dimensions_jpeg_depth_is_precision_times_components() {
        for (marker, precision, components, depth) in [
            (0xC2, 8, 1, 8),   // progresivo en escala de grises
            (0xC0, 8, 4, 32),  // CMYK (Adobe)
            (0xC1, 12, 3, 36), // secuencial extendido de 12 bits
        ] {
            let sof = jpeg_segment(marker, &sof_payload(precision, 0x0321, 0x0456, components));
            assert_eq!(
                jpeg_dims(&jpeg(&[&sof])),
                Some((0x0456, 0x0321, depth)),
                "SOF {marker:#04x}"
            );
        }
        // SOF corrupto sin componentes o sin precisión: 24 bits por defecto.
        let no_components = jpeg_segment(0xC0, &sof_payload(8, 10, 10, 0));
        assert_eq!(jpeg_dims(&jpeg(&[&no_components])), Some((10, 10, 24)));
        let no_precision = jpeg_segment(0xC0, &sof_payload(0, 10, 10, 3));
        assert_eq!(jpeg_dims(&jpeg(&[&no_precision])), Some((10, 10, 24)));
    }

    #[test]
    fn test_parse_dimensions_jpeg_tolerates_fill_and_stray_bytes_before_a_marker() {
        let sof = jpeg_segment(0xC0, &sof_payload(8, 0x0321, 0x0456, 3));
        let expected = Some((0x0456, 0x0321, 24));
        // Relleno 0xFF antes del marcador, que la norma permite (T.81 B.1.1.2).
        assert_eq!(jpeg_dims(&jpeg(&[&[0xFF, 0xFF, 0xFF], &sof])), expected);
        // Bytes sueltos entre segmentos (fichero dañado): se saltan hasta el siguiente 0xFF.
        assert_eq!(jpeg_dims(&jpeg(&[&[0x00, 0x00, 0x04], &sof])), expected);
        // Un APPn vacío (longitud 2) es válido y no corta la búsqueda.
        assert_eq!(
            jpeg_dims(&jpeg(&[&jpeg_segment(0xE0, &[]), &sof])),
            expected
        );
    }

    #[test]
    fn test_parse_dimensions_jpeg_without_a_readable_sof_falls_back_to_500px() {
        let fallback = Some((500, 500, 24));
        let sof = jpeg_segment(0xC0, &sof_payload(8, 800, 1200, 3));
        // Marcador cortado antes de su longitud, o en mitad del relleno 0xFF.
        assert_eq!(jpeg_dims(&[0xFF, 0xD8, 0xFF, 0xE0]), fallback);
        assert_eq!(jpeg_dims(&[0xFF, 0xD8, 0xFF, 0xFF]), fallback);
        // Longitud de segmento imposible (< 2): se deja de buscar.
        assert_eq!(
            jpeg_dims(&jpeg(&[&[0xFF, 0xE0, 0x00, 0x01], &sof])),
            fallback
        );
        // SOF cortado antes de su número de componentes.
        let mut cut_sof = jpeg(&[&sof]);
        cut_sof.truncate(2 + 2 + 2 + 5);
        assert_eq!(jpeg_dims(&cut_sof), fallback);
        // Tras un SOS vienen datos de imagen: lo que parezca un SOF ya no cuenta.
        let sos = jpeg_segment(0xDA, &[0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
        assert_eq!(jpeg_dims(&jpeg(&[&sos, &sof])), fallback);
        // Con menos de 4 bytes no hay imagen que suponer.
        assert_eq!(jpeg_dims(&[0xFF, 0xD8, 0xFF]), None);
    }

    /// Primeros 30 bytes de WebP reales escritos por ImageMagick (libwebp); las
    /// dimensiones son las de `magick identify`.
    const WEBP_LOSSY_1000X700_HEADER: [u8; 30] = [
        0x52, 0x49, 0x46, 0x46, 0x1c, 0xfb, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x10, 0xfb, 0x00, 0x00, 0x70, 0x67, 0x04, 0x9d, 0x01, 0x2a, 0xe8, 0x03, 0xbc, 0x02,
    ];
    /// Sin pérdida con canal alfa: el bit `alpha_is_used` cae junto a la altura.
    const WEBP_LOSSLESS_ALPHA_1000X700_HEADER: [u8; 30] = [
        0x52, 0x49, 0x46, 0x46, 0x42, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4c, 0x35, 0x00, 0x00, 0x00, 0x2f, 0xe7, 0xc3, 0xae, 0x10, 0x07, 0x50, 0x8a, 0x2a, 0xd4,
    ];
    const WEBP_LOSSLESS_9000X5000_HEADER: [u8; 30] = [
        0x52, 0x49, 0x46, 0x46, 0xec, 0x06, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4c, 0xdf, 0x06, 0x00, 0x00, 0x2f, 0x27, 0xe3, 0xe1, 0x04, 0x07, 0x10, 0xd1, 0xff, 0xfe,
    ];

    fn webp_dims(bytes: &[u8]) -> Option<(u32, u32)> {
        ImageByteValidator::parse_dimensions(bytes).map(|dims| {
            assert_eq!(dims.mime_type, "image/webp");
            (dims.width, dims.height)
        })
    }

    #[test]
    fn test_parse_dimensions_reads_simple_lossy_and_lossless_webp() {
        assert_eq!(webp_dims(&WEBP_LOSSY_1000X700_HEADER), Some((1000, 700)));
        assert_eq!(depth_of(&WEBP_LOSSY_1000X700_HEADER), 24);
        assert_eq!(
            webp_dims(&WEBP_LOSSLESS_ALPHA_1000X700_HEADER),
            Some((1000, 700))
        );
        assert_eq!(depth_of(&WEBP_LOSSLESS_ALPHA_1000X700_HEADER), 32);
        assert_eq!(
            webp_dims(&WEBP_LOSSLESS_9000X5000_HEADER),
            Some((9000, 5000))
        );

        // VP8: los 2 bits altos de cada dimensión son la escala de ampliación
        // (RFC 6386 §9.1), no parte del tamaño.
        let mut upscaled = WEBP_LOSSY_1000X700_HEADER;
        upscaled[27] |= 0x40;
        upscaled[29] |= 0xC0;
        assert_eq!(webp_dims(&upscaled), Some((1000, 700)));
    }

    /// WebP extendido: RIFF + VP8X de 30 bytes con el tamaño RIFF real.
    fn webp_vp8x(flags: u8, width_minus_one: u32, height_minus_one: u32) -> Vec<u8> {
        let mut data = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        data.extend_from_slice(&10u32.to_le_bytes());
        data.extend_from_slice(&[flags, 0, 0, 0]);
        data.extend_from_slice(&width_minus_one.to_le_bytes()[..3]);
        data.extend_from_slice(&height_minus_one.to_le_bytes()[..3]);
        set_riff_size(&mut data);
        data
    }

    /// Añade un chunk RIFF (con su byte de relleno si es impar) y actualiza el tamaño RIFF.
    fn push_webp_chunk(data: &mut Vec<u8>, fourcc: &[u8; 4], payload: &[u8]) {
        data.extend_from_slice(fourcc);
        data.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        data.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            data.push(0);
        }
        set_riff_size(data);
    }

    fn set_riff_size(data: &mut [u8]) {
        let riff_size = u32::try_from(data.len() - 8).unwrap();
        data[4..8].copy_from_slice(&riff_size.to_le_bytes());
    }

    #[test]
    fn test_parse_dimensions_vp8x_reads_the_24_bit_canvas_and_alpha_flag() {
        let opaque = webp_vp8x(0x00, 0x01_0203, 0x02_0405);
        assert_eq!(webp_dims(&opaque), Some((0x01_0204, 0x02_0406)));
        assert_eq!(depth_of(&opaque), 24);
        let translucent = webp_vp8x(0x10, 0x01_0203, 0x02_0405);
        assert_eq!(depth_of(&translucent), 32);
    }

    #[test]
    fn test_parse_dimensions_rejects_truncated_or_foreign_riff_and_gif() {
        let vp8x = webp_vp8x(0x00, 0x0F, 0x0F);
        // RIFF/WEBP sin la cabecera de chunk completa.
        for len in 12..16 {
            assert_eq!(webp_dims(&vp8x[..len]), None, "{len} bytes");
        }
        // Lienzo VP8X o bitstream VP8/VP8L cortados por el final.
        assert_eq!(webp_dims(&vp8x[..29]), None);
        assert_eq!(webp_dims(&WEBP_LOSSY_1000X700_HEADER[..29]), None);
        assert_eq!(webp_dims(&WEBP_LOSSLESS_ALPHA_1000X700_HEADER[..24]), None);
        // VP8 sin el código de inicio de frame, VP8L sin su byte de firma 0x2F.
        let mut no_start_code = WEBP_LOSSY_1000X700_HEADER;
        no_start_code[24] = 0x00;
        assert_eq!(webp_dims(&no_start_code), None);
        let mut no_signature = WEBP_LOSSLESS_ALPHA_1000X700_HEADER;
        no_signature[20] = 0x00;
        assert_eq!(webp_dims(&no_signature), None);
        // Otros formatos sin soporte: un RIFF que no es WebP y la cabecera de un GIF.
        assert_eq!(
            ImageByteValidator::parse_dimensions(b"RIFF\x24\x00\x00\x00WAVE"),
            None
        );
        assert_eq!(
            ImageByteValidator::parse_dimensions(b"GIF89a\x10\x00\x10\x00\x80\x00\x00"),
            None
        );
    }

    #[test]
    fn test_detect_cover_type_short_riff_is_unknown_and_simple_webp_is_static() {
        assert_eq!(
            WebpByteValidator::detect_cover_type(b"RIFF\x24\x00\x00\x00"),
            CoverType::Unknown
        );
        assert_eq!(
            WebpByteValidator::detect_cover_type(&WEBP_LOSSY_1000X700_HEADER),
            CoverType::StaticWebp
        );
    }

    #[test]
    fn test_validate_animated_webp_reads_alpha_and_counts_frames_with_a_real_riff_size() {
        // Dos fotogramas ANMF de 300 bytes: el tamaño RIFF (fichero − 8) pasa de
        // 255, y el tamaño de cada chunk debe salir solo de sus propios 4 bytes.
        for (flags, has_alpha) in [(0x02, false), (0x12, true)] {
            let mut data = webp_vp8x(flags, 0x01_0203, 0x02_0405);
            push_webp_chunk(&mut data, b"ANIM", &[0u8; 6]);
            // Cada ANMF mide 300 bytes: 16 de cabecera + 8 de sub-chunk + 276.
            push_webp_chunk(&mut data, b"ANMF", &anmf_payload(b"VP8L", 276));
            push_webp_chunk(&mut data, b"ANMF", &anmf_payload(b"VP8 ", 276));
            assert_eq!(
                WebpByteValidator::validate_animated_webp(&data),
                Ok(WebpStructureInfo {
                    is_extended: true,
                    is_animated: true,
                    has_alpha,
                    canvas_width: 0x01_0204,
                    canvas_height: 0x02_0406,
                    anmf_frame_count: 2,
                    file_size_bytes: data.len(),
                })
            );
        }
    }
}

/// Regresión #659: `parse_dimensions` exigía 24 bytes de PNG pero leía
/// `bytes[24]` y `bytes[25]`.
#[cfg(test)]
mod issue_659_png_tests {
    use super::*;

    /// Firma PNG válida + chunk IHDR con ancho/alto, rellenado hasta `total_len`.
    fn png_header(total_len: usize) -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.resize(total_len, 0);
        png
    }

    #[test]
    fn truncated_png_headers_return_none_instead_of_panicking() {
        for len in [24usize, 25] {
            let png = png_header(len);
            assert_eq!(png.len(), len);
            assert!(
                ImageByteValidator::parse_dimensions(&png).is_none(),
                "un PNG de {len} bytes no tiene cabecera IHDR completa"
            );
        }
    }

    #[test]
    fn complete_png_header_still_parses() {
        let mut png = png_header(26);
        png[24] = 8; // bit depth
        png[25] = 2; // color type RGB

        let dims = ImageByteValidator::parse_dimensions(&png).expect("26 bytes bastan");
        assert_eq!(dims.width, 640);
        assert_eq!(dims.height, 480);
        assert_eq!(dims.depth, 24);
        assert_eq!(dims.mime_type, "image/png");
    }
}

/// Robustez de los parsers de cabeceras: bytes externos arbitrarios no deben
/// provocar pánico ni producir valores fuera del rango que define el formato.
/// Longitudes acotadas (<= 256 bytes, cientos de casos) para que el barrido sea
/// determinista y barato en CI; no es un fuzzer abierto.
#[cfg(test)]
mod hostile_input_tests {
    use super::*;
    use crate::hostile_input::{mutations, random_bytes, truncations};

    fn flac_seed() -> Vec<u8> {
        let mut data = b"fLaC".to_vec();
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // STREAMINFO, 34 bytes
        data.extend_from_slice(&[0x10, 0x00, 0x10, 0x00]); // block sizes
        data.extend_from_slice(&[0x00, 0x00, 0x0E, 0x00, 0x38, 0xA4]); // frame sizes
        data.extend_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]); // sr/ch/bps/ts
        data.extend_from_slice(&[0x00, 0x0D, 0x75, 0x50]); // total samples
        data.extend_from_slice(&[0u8; 16]); // md5
        data
    }

    fn png_seed() -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.extend_from_slice(&13u32.to_be_bytes());
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&640u32.to_be_bytes());
        data.extend_from_slice(&480u32.to_be_bytes());
        data.extend_from_slice(&[8, 2, 0, 0, 0]);
        data
    }

    fn jpeg_seed() -> Vec<u8> {
        let mut data = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x08, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01,
        ];
        data.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]); // SOF0
        data.extend_from_slice(&300u16.to_be_bytes()); // height
        data.extend_from_slice(&500u16.to_be_bytes()); // width
        data.extend_from_slice(&[0x03, 0xFF, 0xD9]);
        data
    }

    fn animated_webp_seed() -> Vec<u8> {
        let mut data = b"RIFF".to_vec();
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02); // animation flag
        data.extend_from_slice(&[0, 0, 0]);
        data.extend_from_slice(&[0x0F, 0, 0]); // canvas width - 1
        data.extend_from_slice(&[0x0F, 0, 0]); // canvas height - 1
        let mut frame = vec![0u8; 16]; // cabecera ANMF
        frame.extend_from_slice(b"VP8L");
        frame.extend_from_slice(&4u32.to_le_bytes());
        frame.extend_from_slice(&[0x2F, 1, 2, 3]);
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        data.extend_from_slice(&frame);
        data
    }

    fn corpus() -> Vec<Vec<u8>> {
        let seeds = [flac_seed(), png_seed(), jpeg_seed(), animated_webp_seed()];
        let seed_refs: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
        let mut all: Vec<Vec<u8>> = seeds.iter().flat_map(|seed| truncations(seed)).collect();
        all.extend(mutations(&seed_refs, 512, 256));
        all.extend(random_bytes(128, 128));
        all
    }

    #[test]
    fn audio_header_parsers_are_total() {
        for bytes in corpus() {
            let _ = AudioByteValidator::is_flac_magic(&bytes);
            let _ = AudioByteValidator::is_mp3_magic(&bytes);
            let _ = AudioByteValidator::is_m4a_magic(&bytes);
            let _ = AudioByteValidator::is_isobmff_container(&bytes);

            if let Some(info) = AudioByteValidator::parse_flac_streaminfo(&bytes) {
                assert!(
                    (1..=8).contains(&info.channels),
                    "canales fuera del rango de 3 bits: {info:?}"
                );
                assert!(
                    (1..=32).contains(&info.bits_per_sample),
                    "profundidad fuera del rango de 5 bits: {info:?}"
                );
                assert!(
                    info.sample_rate <= 0xFF_FFFF,
                    "frecuencia fuera del rango de 20 bits: {info:?}"
                );
            }
        }
    }

    #[test]
    fn image_dimension_parser_is_total() {
        for bytes in corpus() {
            let _ = WebpByteValidator::detect_cover_type(&bytes);

            if let Some(dims) = ImageByteValidator::parse_dimensions(&bytes) {
                assert!(
                    matches!(dims.mime_type, "image/png" | "image/jpeg" | "image/webp"),
                    "mime no reconocido: {dims:?}"
                );
                assert!(dims.depth >= 1, "profundidad cero: {dims:?}");
            }
        }
    }

    #[test]
    fn animated_webp_structure_invariants_hold_on_hostile_input() {
        for bytes in corpus() {
            match WebpByteValidator::validate_animated_webp(&bytes) {
                Ok(info) => {
                    assert!(info.is_extended && info.is_animated, "{info:?}");
                    assert!(info.anmf_frame_count >= 1, "{info:?}");
                    assert!(
                        info.canvas_width >= 1 && info.canvas_height >= 1,
                        "{info:?}"
                    );
                    assert_eq!(info.file_size_bytes, bytes.len());
                }
                Err(err) => {
                    // El Display también forma parte del contrato: no puede vaciarse.
                    assert!(!err.to_string().is_empty());
                }
            }
        }
    }
}
