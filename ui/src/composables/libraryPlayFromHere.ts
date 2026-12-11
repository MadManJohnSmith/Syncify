/**
 * «Reproducir desde aquí» (#798): encola la biblioteca con el filtro y el
 * orden actuales a partir de una pista, sin cargarla entera. La primera
 * ventana sale de las filas que la vista ya tiene; el resto se pide página a
 * página a la misma consulta (`queryLibrary`) a medida que la cola se vacía.
 */
import type { PlayerTrack, QueueFeeder } from './usePlayer'

/** Pistas que se encolan de golpe al empezar (de las filas ya cargadas). */
export const PLAY_FROM_HERE_FIRST_WINDOW = 100
/** Tamaño de cada página que el alimentador pide después. */
export const PLAY_FROM_HERE_PAGE_SIZE = 100

export interface PlayFromHerePage<TItem> {
    tracks: TItem[];
    has_more: boolean;
}

export interface QueryFeederOptions<TItem> {
    /** Pide una página de la consulta congelada al pulsar «Reproducir desde aquí». */
    fetchPage: (offset: number, limit: number) => Promise<PlayFromHerePage<TItem>>;
    /** Posición (en la consulta) de la primera pista que aún no se encoló. */
    startOffset: number;
    toPlayerTrack: (item: TItem) => PlayerTrack;
    pageSize?: number;
}

/**
 * Alimentador de cola sobre una consulta paginada: cada llamada devuelve la
 * siguiente página; `[]` cuando la consulta se acabó (o dejó de responder).
 */
export function createQueryFeeder<TItem>(options: QueryFeederOptions<TItem>): QueueFeeder {
    const pageSize = options.pageSize ?? PLAY_FROM_HERE_PAGE_SIZE
    let offset = options.startOffset
    let done = false
    return async () => {
        if (done) return []
        const page = await options.fetchPage(offset, pageSize)
        offset += page.tracks.length
        if (!page.has_more || page.tracks.length === 0) done = true
        return page.tracks.map(options.toPlayerTrack)
    }
}
