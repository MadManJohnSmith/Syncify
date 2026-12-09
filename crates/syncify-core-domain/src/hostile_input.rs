//! Deterministic hostile-input generators shared by the parser robustness tests.
//!
//! The workspace has no fuzz dependency, so coverage comes from a fixed-seed
//! xorshift over a corpus of valid seeds plus structural mutations (truncate,
//! flip, splice). Every caller caps length and rounds, so CI stays bounded and
//! the run is reproducible: the same seed always produces the same inputs.

/// xorshift64*: tiny deterministic PRNG, good enough to shuffle bytes.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub(crate) fn below(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0);
        (self.next_u64() % bound as u64) as usize
    }
}

/// Bytes that most often expose length/encoding bugs.
const INTERESTING_BYTES: [u8; 16] = [
    0x00, 0x01, 0x02, 0x7F, 0x80, 0xFE, 0xFF, b'R', b'I', b'F', b'f', b'L', b'a', b'C', b'<', b'[',
];

/// Every prefix of `seed`, empty included: the classic truncation bug.
pub(crate) fn truncations(seed: &[u8]) -> Vec<Vec<u8>> {
    (0..=seed.len()).map(|len| seed[..len].to_vec()).collect()
}

/// `rounds` deterministic mutations of `seeds`, never longer than `max_len`.
pub(crate) fn mutations(seeds: &[&[u8]], rounds: usize, max_len: usize) -> Vec<Vec<u8>> {
    assert!(!seeds.is_empty(), "mutations needs at least one seed");
    let mut rng = Rng::new(0x5EED_1234_5678_9ABC);
    let mut out = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let seed = seeds[rng.below(seeds.len())];
        let mut data = seed[..seed.len().min(max_len)].to_vec();
        for _ in 0..=rng.below(3) {
            match rng.below(6) {
                0 if !data.is_empty() => {
                    let at = rng.below(data.len());
                    data.truncate(at);
                }
                1 if !data.is_empty() => {
                    let at = rng.below(data.len());
                    data[at] ^= 1u8 << rng.below(8);
                }
                2 if !data.is_empty() => {
                    let at = rng.below(data.len());
                    data[at] = INTERESTING_BYTES[rng.below(INTERESTING_BYTES.len())];
                }
                3 if data.len() < max_len => {
                    let at = rng.below(data.len() + 1);
                    data.insert(at, INTERESTING_BYTES[rng.below(INTERESTING_BYTES.len())]);
                }
                4 if !data.is_empty() => {
                    let at = rng.below(data.len());
                    data.remove(at);
                }
                _ => {
                    let at = rng.below(data.len() + 1);
                    let tail = seeds[rng.below(seeds.len())];
                    data.truncate(at);
                    data.extend_from_slice(tail);
                }
            }
            data.truncate(max_len);
        }
        out.push(data);
    }
    out
}

/// Pseudo-random bytes: the parser's worst case without structure.
pub(crate) fn random_bytes(rounds: usize, max_len: usize) -> Vec<Vec<u8>> {
    let mut rng = Rng::new(0x0D15_EA5E_0BAD_F00D);
    (0..rounds)
        .map(|_| {
            let len = rng.below(max_len + 1);
            (0..len).map(|_| rng.next_u64() as u8).collect()
        })
        .collect()
}

/// Characters that stress UTF-8 boundaries, casing, combining marks and RTL.
pub(crate) const TRICKY_CHARS: &[char] = &[
    '\0',
    '\r',
    '\n',
    '\t',
    ' ',
    '-',
    ':',
    '.',
    ',',
    '[',
    ']',
    '<',
    '>',
    '&',
    ';',
    '#',
    '{',
    '}',
    '"',
    '/',
    '\\',
    'é',
    'Ã',
    'Â',
    'İ',
    'ı',
    'ñ',
    '\u{0301}',
    '\u{200B}',
    '\u{200F}',
    '\u{202E}',
    'क',
    '表',
    '𝄞',
    '🎵',
    '\u{FFFD}',
    '\u{10FFFF}',
    '0',
    '1',
    '9',
    'a',
    'Z',
    '*',
    '=',
    '？',
];

/// `rounds` deterministic strings over [`TRICKY_CHARS`], at most `max_chars` long.
pub(crate) fn strings(rounds: usize, max_chars: usize) -> Vec<String> {
    let mut rng = Rng::new(0x5EED_0F_57_1217);
    (0..rounds)
        .map(|_| {
            let len = rng.below(max_chars + 1);
            (0..len)
                .map(|_| TRICKY_CHARS[rng.below(TRICKY_CHARS.len())])
                .collect()
        })
        .collect()
}
