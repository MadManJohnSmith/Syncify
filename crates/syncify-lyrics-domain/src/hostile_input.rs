//! Deterministic hostile-string generator for the lyrics parser robustness tests.
//!
//! A fixed-seed xorshift over a pool of characters that stress the parsers
//! (timestamps, tags, CRLF, UTF-8 boundaries) keeps the run reproducible and
//! bounded without a fuzz dependency.

const CHARS: &[char] = &[
    '[', ']', ':', '.', '<', '>', '\n', '\r', '\t', ' ', '0', '1', '9', 'a', 'Z', '-', '#', '*',
    '&', ';', '{', '}', '"', '=', 'é', 'İ', '𝄞', '表', '🎵', '\u{0301}', '\u{200F}', '\u{FFFD}',
    '\0', '？',
];

fn next(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// `rounds` strings of at most `max_chars` characters, always the same sequence.
pub(crate) fn strings(rounds: usize, max_chars: usize) -> Vec<String> {
    let mut state = 0x5EED_0F_57_1217u64;
    (0..rounds)
        .map(|_| {
            let len = (next(&mut state) % (max_chars as u64 + 1)) as usize;
            (0..len)
                .map(|_| CHARS[(next(&mut state) % CHARS.len() as u64) as usize])
                .collect()
        })
        .collect()
}
