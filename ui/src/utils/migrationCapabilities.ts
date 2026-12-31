import type { MigrationDestinationCapability } from '@/api/types'

export type MigrationContentId = 'favorites' | 'playlists' | 'albums' | 'artists'

export interface CapabilityCell {
  collection: string
  supported: boolean
}

/** Maps UI content identifiers to wire collection names (M00/M01). */
export const MIGRATION_COLLECTION_BY_CONTENT: Readonly<Record<string, string>> = {
  favorites: 'tracks',
  playlists: 'playlists',
  albums: 'albums',
  artists: 'artists',
}

/** Universe of collections tracked by the migration flow, in wire order. */
export const MIGRATION_ALL_COLLECTIONS: readonly string[] = ['tracks', 'albums', 'artists', 'playlists']

/**
 * Indexes destination capability declarations by lowercased service identifier.
 */
export function buildCapabilityByService(
  capabilities: readonly MigrationDestinationCapability[],
): Map<string, CapabilityCell[]> {
  const map = new Map<string, CapabilityCell[]>()
  for (const cap of capabilities) {
    map.set(
      cap.service.toLowerCase(),
      cap.collections.map(cell => ({ collection: cell.collection, supported: cell.supported })),
    )
  }
  return map
}

/**
 * Returns whether a destination service declares support for the given wire collection.
 * When the service is absent from the capability map, falls back to `'tracks'` only.
 */
export function destinationSupportsCollection(
  capabilityByService: ReadonlyMap<string, readonly CapabilityCell[]>,
  serviceId: string,
  collection: string,
): boolean {
  const key = serviceId.toLowerCase()
  if (!capabilityByService.has(key)) {
    return collection === 'tracks'
  }
  return capabilityByService
    .get(key)
    ?.some(cell => cell.collection === collection && cell.supported) ?? false
}

/**
 * Returns true when any destination in the capability map declares support for the collection.
 */
export function collectionDeclaredAnywhere(
  capabilityByService: ReadonlyMap<string, readonly CapabilityCell[]>,
  collection: string,
): boolean {
  for (const cells of capabilityByService.values()) {
    if (cells.some(cell => cell.collection === collection && cell.supported)) return true
  }
  return false
}

/**
 * Returns the set of wire collections supported by a given destination service.
 * Returns an empty set when no destination service is selected.
 */
export function supportedCollectionsForDestination(
  capabilities: readonly MigrationDestinationCapability[],
  serviceId: string | null | undefined,
): Set<string> {
  if (!serviceId) return new Set<string>()
  const capabilityByService = buildCapabilityByService(capabilities)
  const key = serviceId.toLowerCase()
  if (!capabilityByService.has(key)) {
    return new Set<string>(['tracks'])
  }
  return new Set(
    (capabilityByService.get(key) ?? [])
      .filter(cell => cell.supported)
      .map(cell => cell.collection),
  )
}
