import { queryLibraryAlbums, queryLibraryArtists } from '@/api/library'
import { getAccounts, getServices } from '@/api/accounts'
import type {
  Account,
  DuplicateCluster,
  LibraryAlbumQuery,
  LibraryAlbumsResult,
  LibraryArtistQuery,
  LibraryArtistsResult,
  MergeProposal,
  Service,
  TrackDuplicateDismissal,
  TrackMerge,
} from '@/api/types'
import { pageQueryKey, usePagedQueryCache } from '@/composables/usePagedQueryCache'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'

export const sharedAlbumPages = usePagedQueryCache<LibraryAlbumQuery, LibraryAlbumsResult>({
  keyOf: pageQueryKey,
  fetchPage: queryLibraryAlbums,
})

export const sharedArtistPages = usePagedQueryCache<LibraryArtistQuery, LibraryArtistsResult>({
  keyOf: pageQueryKey,
  fetchPage: queryLibraryArtists,
})

let cachedAccounts: Account[] | null = null
let inflightAccounts: Promise<Account[]> | null = null

let cachedServices: Service[] | null = null
let inflightServices: Promise<Service[]> | null = null

export interface DuplicatesSnapshot {
  loaded: boolean
  clusters: DuplicateCluster[]
  merges: TrackMerge[]
  proposals: MergeProposal[]
  dismissals: TrackDuplicateDismissal[]
}

export const duplicatesSnapshot: DuplicatesSnapshot = {
  loaded: false,
  clusters: [],
  merges: [],
  proposals: [],
  dismissals: [],
}

export async function getSharedAccounts(): Promise<Account[]> {
  if (cachedAccounts) return cachedAccounts
  if (!inflightAccounts) {
    inflightAccounts = getAccounts()
      .then((rows) => {
        cachedAccounts = rows
        return rows
      })
      .finally(() => {
        inflightAccounts = null
      })
  }
  return inflightAccounts
}

export async function getSharedServices(): Promise<Service[]> {
  if (cachedServices) return cachedServices
  if (!inflightServices) {
    inflightServices = getServices()
      .then((rows) => {
        cachedServices = rows
        return rows
      })
      .finally(() => {
        inflightServices = null
      })
  }
  return inflightServices
}

export function invalidateDuplicatesSnapshot(): void {
  duplicatesSnapshot.loaded = false
  duplicatesSnapshot.clusters = []
  duplicatesSnapshot.merges = []
  duplicatesSnapshot.proposals = []
  duplicatesSnapshot.dismissals = []
}

export function resetLibraryTabCachesForTests(): void {
  sharedAlbumPages.invalidate()
  sharedArtistPages.invalidate()
  cachedAccounts = null
  inflightAccounts = null
  cachedServices = null
  inflightServices = null
  invalidateDuplicatesSnapshot()
}

onLibraryPagesInvalidated(() => {
  sharedAlbumPages.invalidate()
  sharedArtistPages.invalidate()
  invalidateDuplicatesSnapshot()
})
