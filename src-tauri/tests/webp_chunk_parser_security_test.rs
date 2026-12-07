//! Security Test Suite for WebP Chunk Parser [TASK-98] / [SEC-014]
//!
//! Verifies safe integer arithmetic against integer overflow, wrap-around,
//! infinite loops, and out-of-bounds reads in RIFF WebP chunk parsing.
//! Preserves the Symfonium invariant: CoverFront (0x03) = image/webp animated.

use syncify_core_domain::byte_validators::{WebpByteValidator, WebpValidationError};
use syncify_core_domain::CoverType;

/// Helper to build a minimal valid synthetic animated WebP container
fn build_synthetic_animated_webp(width: u32, height: u32, frame_count: usize) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes()); // RIFF payload size placeholder
    data.extend_from_slice(b"WEBP");

    // VP8X chunk (size 10)
    data.extend_from_slice(b"VP8X");
    data.extend_from_slice(&10u32.to_le_bytes());
    data.push(0x02); // animation flag bit (bit 1)
    data.extend_from_slice(&[0u8; 3]); // reserved
    data.extend_from_slice(&(width - 1).to_le_bytes()[..3]); // 24-bit width (1-based)
    data.extend_from_slice(&(height - 1).to_le_bytes()[..3]); // 24-bit height (1-based)

    // ANIM chunk (size 6)
    data.extend_from_slice(b"ANIM");
    data.extend_from_slice(&6u32.to_le_bytes());
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // background color
    data.extend_from_slice(&[0x00, 0x00]); // loop count (0 = infinite)

    // ANMF chunks (size 16 each)
    for _ in 0..frame_count {
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 3]); // frame x
        data.extend_from_slice(&[0u8; 3]); // frame y
        data.extend_from_slice(&(width - 1).to_le_bytes()[..3]); // frame width
        data.extend_from_slice(&(height - 1).to_le_bytes()[..3]); // frame height
        data.extend_from_slice(&100u32.to_le_bytes()[..3]); // duration ms (100ms)
        data.push(0x00); // flags (reserved + disposal + blend)
    }

    data
}

#[test]
fn test_symfonium_invariant_valid_animated_webp() {
    // Invariant Symfonium: CoverFront (0x03) = image/webp animated must be correctly recognized
    let webp = build_synthetic_animated_webp(600, 600, 4);

    let info = WebpByteValidator::validate_animated_webp(&webp)
        .expect("Valid animated WebP must parse cleanly");
    assert!(info.is_animated);
    assert!(info.is_extended);
    assert_eq!(info.canvas_width, 600);
    assert_eq!(info.canvas_height, 600);
    assert_eq!(info.anmf_frame_count, 4);
    assert_eq!(info.file_size_bytes, webp.len());

    // Verify detection in WebpByteValidator::detect_cover_type
    let cover_type = WebpByteValidator::detect_cover_type(&webp);
    assert_eq!(cover_type, CoverType::AnimatedWebp);
}

#[test]
fn test_security_huge_chunk_size_overflow_u32_max_minus_2() {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(b"WEBP");

    // Valid VP8X chunk
    data.extend_from_slice(b"VP8X");
    data.extend_from_slice(&10u32.to_le_bytes());
    data.push(0x02);
    data.extend_from_slice(&[0u8; 3]);
    data.extend_from_slice(&(500u32 - 1).to_le_bytes()[..3]);
    data.extend_from_slice(&(500u32 - 1).to_le_bytes()[..3]);

    // Malicious ANMF chunk claiming u32::MAX - 2 payload bytes
    data.extend_from_slice(b"ANMF");
    let huge_size = u32::MAX - 2;
    data.extend_from_slice(&huge_size.to_le_bytes());
    data.extend_from_slice(&[0u8; 16]); // Only 16 bytes provided

    let res = WebpByteValidator::validate_animated_webp(&data);
    assert!(
        res.is_err(),
        "Huge chunk size must be rejected without panic"
    );

    match res.unwrap_err() {
        WebpValidationError::ChunkOutOfBounds {
            offset,
            chunk_size,
            buffer_len,
        } => {
            assert_eq!(offset, 30);
            assert_eq!(chunk_size, huge_size as usize);
            assert_eq!(buffer_len, data.len());
        }
        WebpValidationError::CorruptedChunkStructure(msg) => {
            assert!(msg.contains("overflow") || msg.contains("Offset"));
        }
        other => panic!("Unexpected error variant for huge chunk size: {:?}", other),
    }
}
