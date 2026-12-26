/** X-55: one rule for client-side text filters: trimmed, no case, no diacritics. */
export function foldText(value: string | null | undefined): string {
  return (value ?? '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
}

/** True when the query is blank or any field contains it. */
export function matchesQuery(query: string, ...fields: Array<string | null | undefined>): boolean {
  const needle = foldText(query.trim())
  return !needle || fields.some(field => foldText(field).includes(needle))
}
