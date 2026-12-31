/**
 * Indexed deduplication of track merge proposals against duplicate clusters.
 *
 * A merge proposal whose `keep` and `merge` track IDs are all already present
 * in the same duplicate cluster is a single decision, not two. Indexing cluster
 * indices by track ID in a `Map<number, number[]>` avoids an O(P * C) nested
 * scan and per-iteration array allocations.
 */

export interface IdentifiableTrack {
  id: number
}

export interface TrackClusterLike<TTrack extends IdentifiableTrack = IdentifiableTrack> {
  tracks: readonly TTrack[]
}

export interface MergeProposalLike<TTrack extends IdentifiableTrack = IdentifiableTrack> {
  keep: TTrack
  merge: readonly TTrack[]
}

export function filterUncoveredProposals<
  TTrack extends IdentifiableTrack,
  TCluster extends TrackClusterLike<TTrack>,
  TProposal extends MergeProposalLike<TTrack>,
>(proposals: readonly TProposal[], clusters: readonly TCluster[]): TProposal[] {
  if (proposals.length === 0 || clusters.length === 0) {
    return [...proposals]
  }

  const clustersByTrack = new Map<number, number[]>()
  const clusterTrackSets = new Array<Set<number>>(clusters.length)

  for (let i = 0; i < clusters.length; i++) {
    const trackSet = new Set<number>()
    for (const track of clusters[i].tracks) {
      if (trackSet.has(track.id)) continue
      trackSet.add(track.id)
      const indices = clustersByTrack.get(track.id)
      if (indices) {
        indices.push(i)
      } else {
        clustersByTrack.set(track.id, [i])
      }
    }
    clusterTrackSets[i] = trackSet
  }

  const uncovered: TProposal[] = []
  for (const proposal of proposals) {
    const candidateClusters = clustersByTrack.get(proposal.keep.id)
    let covered = false
    if (candidateClusters) {
      for (const clusterIndex of candidateClusters) {
        const trackSet = clusterTrackSets[clusterIndex]
        let allPresent = true
        for (const merged of proposal.merge) {
          if (!trackSet.has(merged.id)) {
            allPresent = false
            break
          }
        }
        if (allPresent) {
          covered = true
          break
        }
      }
    }
    if (!covered) {
      uncovered.push(proposal)
    }
  }

  return uncovered
}
