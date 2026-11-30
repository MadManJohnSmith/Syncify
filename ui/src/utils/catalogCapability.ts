/**
 * Etiqueta humana de la capacidad real de un proveedor de catálogo (#146).
 *
 * El backend decide qué puede hacer cada servicio; la vista solo lo muestra.
 * Spotify, Deezer, SoundCloud y Apple Music, por ejemplo, son catálogo puro:
 * buscar y abrir fichas sí, reproducir y descargar no.
 */
import type { CatalogProviderSearch } from '@/api/types/catalogSearch'

export function catalogCapabilityLabel(
    provider: Pick<CatalogProviderSearch, 'supports_playback' | 'supports_download'>,
): string {
    if (provider.supports_playback) {
        return provider.supports_download ? 'stream + download' : 'stream only'
    }
    return provider.supports_download ? 'download only' : 'catalog only · no stream/download'
}

export function catalogDownloadTitle(provider: Pick<CatalogProviderSearch, 'provider' | 'supports_download'>): string {
    return provider.supports_download
        ? 'Download from catalog'
        : `${provider.provider} can't deliver downloads`
}
