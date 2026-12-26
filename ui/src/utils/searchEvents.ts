/** D-27: abrir el buscador (que solo existe como modal) con una consulta ya escrita. */
export const OPEN_SEARCH_EVENT = 'syncify:open-search'

export interface OpenSearchRequest {
    query: string
    tab: 'library' | 'providers'
}

export function openSearch(request: OpenSearchRequest): void {
    window.dispatchEvent(new CustomEvent<OpenSearchRequest>(OPEN_SEARCH_EVENT, { detail: request }))
}
