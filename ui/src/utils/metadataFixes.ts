/**
 * Deterministic text transforms behind Metadata's «Fix Common Issues» (PL-15).
 * They are deliberately conservative: a stylised name is data, not a typo.
 */

/** Initials that stay upper case when a whole name is being re-cased. */
const KEPT_UPPERCASE = new Set(['DJ', 'MC', 'II', 'III', 'IV'])

/**
 * Re-cases an all-caps or all-lowercase artist name. Single words (MGMT, BJÖRK,
 * deadmau5) and words carrying digits or symbols (AC/DC, P!nk, R.E.M.) are
 * left as they are.
 */
export function capitalizeArtistName(name: string): string {
  const trimmed = name.trim()
  const words = trimmed.split(/\s+/)
  if (words.length < 2) return trimmed
  if (trimmed !== trimmed.toUpperCase() && trimmed !== trimmed.toLowerCase()) return trimmed
  return words
    .map(word => {
      if (!/^[\p{L}\p{M}'’]+$/u.test(word) || KEPT_UPPERCASE.has(word.toUpperCase())) return word
      const [first, ...rest] = [...word]
      return first.toUpperCase() + rest.join('').toLowerCase()
    })
    .join(' ')
}

/**
 * Only bracketed groups that are nothing but upload boilerplate: «(Official
 * Remix)», «(Video Edit)» or «(Audio Mix)» name a different recording.
 */
const JUNK_TITLE_RE =
  /\s*[([]\s*(?:official(?:\s+(?:music|lyrics?|hd|4k))?(?:\s+(?:video|audio|visuali[sz]er))?|lyrics?(?:\s+video)?|music\s+video|audio|video|hd|hq|4k|visuali[sz]er|explicit)(?:\s+(?:hd|hq|4k))?\s*[)\]]/giu

export function stripJunkFromTitle(title: string): string {
  return title.replace(JUNK_TITLE_RE, '').trim() || title
}

/**
 * «ft», «ft.», «feat» and «Feat.» followed by a name become «feat.», once.
 * «ft» after a number is feet («6 Ft Deep»).
 */
export function standardizeFeaturing(title: string): string {
  return title.replace(/(?<=^|[\s([])(?:feat|(?<!\d[\s,.-]*)ft)(?:\.|(?![\p{L}\p{N}.]))(?=\s*[\p{L}\p{N}])/giu, 'feat.')
}
