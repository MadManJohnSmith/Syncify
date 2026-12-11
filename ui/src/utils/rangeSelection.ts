/**
 * Ids between the last marked row and the clicked one, both included, in the
 * order the list shows them (#747). Without a visible anchor the range is just
 * the clicked row.
 */
export function rangeIds(orderedIds: readonly number[], anchorId: number | null, targetId: number): number[] {
  const to = orderedIds.indexOf(targetId)
  const from = anchorId === null ? -1 : orderedIds.indexOf(anchorId)
  if (to === -1 || from === -1) return [targetId]
  return orderedIds.slice(Math.min(from, to), Math.max(from, to) + 1)
}
