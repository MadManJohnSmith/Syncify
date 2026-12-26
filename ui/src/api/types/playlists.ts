// Barrel split from api/types.ts; tipos espejo de los comandos Rust.
export interface Playlist {
    id: number;
    name: string;
    description: string | null;
    track_count: number;
    owner_name?: string | null;
    image_url?: string | null;
    service_name?: string | null;
    source_service?: string | null;
    source_id?: string | null;
    account_id?: number | null;
    service_playlist_id?: string | null;
    is_public?: boolean;
    last_synced?: string | null;
    created_at?: string | null;
    updated_at?: string | null;
    tracks?: PlaylistTrack[];
    is_smart?: boolean;
    rules_json?: string | null;
    /** Pistas que declara el servicio, solo si la importación quedó incompleta (#888). */
    provider_track_total?: number | null;
    /** Primary playlist standing for this one after a near-duplicate merge. */
    merged_into?: number | null;
    /** P-04: duración total de sus pistas (ms). */
    total_duration_ms?: number;
    /** P-04: bytes de las pistas ya descargadas. */
    downloaded_size_bytes?: number;
    /** P-04: servicios enlazados, separados por comas. */
    linked_services?: string | null;
}

// ==============================================
// PLAYLIST TYPES
// ==============================================

export interface PlaylistTrack {
    id: number;
    track_id: number;
    position: number;
    title: string;
    artist_name: string;
    album_name: string | null;
}

/** Ocurrencia concreta que se quiere quitar de una playlist (#367). */
export interface PlaylistTrackOccurrence {
    trackId: number;
    position: number;
}

// ==============================================
// PLAYLIST CONFLICT MODES / REVIEWS (#410)
// ==============================================

/** Modo persistido por playlist (espejo de `PlaylistConflictMode` en Rust). */
export type PlaylistConflictMode = 'editable' | 'gana_proveedor' | 'gana_local';

/** Tipo de evidencia de una revisión de conflicto. */
export type PlaylistConflictKind = 'name' | 'membership';

/** Estados de la cola de revisión de conflictos. */
export type PlaylistConflictReviewStatus =
    | 'needs_review'
    | 'resolved_local'
    | 'resolved_provider'
    | 'dismissed';

/**
 * Una revisión de conflicto con la evidencia de ambos lados. Los valores
 * `*_track_ids` solo llegan en conflictos de pertenencia.
 */
export interface PlaylistConflictReview {
    id: number;
    playlist_id: number;
    playlist_name: string;
    service_name: string | null;
    conflict_kind: PlaylistConflictKind;
    local_value: string | null;
    provider_value: string | null;
    status: PlaylistConflictReviewStatus;
    created_at: string;
    updated_at: string;
    resolved_at: string | null;
    local_track_ids: number[] | null;
    provider_track_ids: number[] | null;
    /** P-16: lo que «Use provider» añadiría y quitaría. */
    provider_added?: PlaylistConflictTrack[];
    provider_removed?: PlaylistConflictTrack[];
}

/** `title` es `null` si la pista ya no está en la biblioteca. */
export interface PlaylistConflictTrack {
    track_id: number;
    title: string | null;
    artist_name: string | null;
}

/**
 * Ficha de conflicto de una playlist. `requires_mode_choice` es verdadero
 * mientras la playlist remota siga en el modo de fábrica «gana el proveedor»:
 * la primera edición local debe preguntar antes de arriesgar el cambio.
 */
export interface PlaylistConflictState {
    playlist_id: number;
    conflict_mode: PlaylistConflictMode;
    service_name: string | null;
    is_remote: boolean;
    requires_mode_choice: boolean;
    pending_reviews: PlaylistConflictReview[];
}

/** Acción explícita al resolver una revisión. Nunca se resuelve sola. */
export type PlaylistConflictResolution = 'local' | 'provider' | 'dismiss';

// ==============================================
// PLAYLIST CHANGES NOT SENT (#422, #888)
// ==============================================

/**
 * Si Syncify avisa cuando la copia de una cuenta se queda atrás. No escribe en
 * el servicio en ningún modo: eso solo lo hace un envío confirmado (#888).
 */
export type PlaylistPushMode = 'off' | 'push';

/** `pending`: hay cambios locales que esa cuenta todavía no tiene. */
export type PlaylistPushStatus = 'idle' | 'pending' | 'in_progress' | 'error' | 'synced';

/** Modo y estado de una cuenta que tiene copia de la playlist. */
export interface PlaylistPushSourceState {
    account_id: number;
    service_name: string;
    account_label: string;
    /** Falso en una copia enviada: el sync no la lee y no tiene interruptor propio. */
    linked: boolean;
    push_mode: PlaylistPushMode;
    status: PlaylistPushStatus;
    last_synced_at: string | null;
    last_error: string | null;
    /** El servicio ya no tiene la playlist; enviarla crea una nueva. */
    orphaned: boolean;
}

/**
 * Ficha de la playlist. En `gana_proveedor` `read_only` es verdadero: la UI no
 * ofrece el aviso y explica por qué.
 */
export interface PlaylistPushState {
    playlist_id: number;
    playlist_mode: PlaylistPushMode;
    conflict_mode: PlaylistConflictMode;
    is_remote: boolean;
    read_only: boolean;
    sources: PlaylistPushSourceState[];
}

// ==============================================
// SEND A PLAYLIST TO AN ACCOUNT (#888)
// ==============================================

/** Cuenta que puede recibir la playlist. */
export interface PlaylistSendAccount {
    account_id: number;
    service_name: string;
    account_label: string;
    /** Por qué no se puede enviar a esta cuenta; `null` si se puede. */
    blocked_reason: string | null;
    status: PlaylistPushStatus;
    last_sent_at: string | null;
    last_error: string | null;
}

/** Cómo se encontró la pista en el servicio; `metadata` es aproximado. */
export type PlaylistSendMatch = 'library' | 'isrc' | 'metadata';

export interface PlaylistSendTrack {
    track_id: number;
    title: string;
    artist: string;
    matched_by: PlaylistSendMatch | null;
    /** Solo si la búsqueda falló; `null` es «no está en el catálogo». */
    error: string | null;
}

/** Lo que se enseña antes de pedir la confirmación. Nada se ha escrito aún. */
export interface PlaylistSendPreview {
    preview_id: string;
    playlist_id: number;
    playlist_name: string;
    account_id: number;
    service_name: string;
    account_label: string;
    creates_playlist: boolean;
    replaces_missing: boolean;
    remote_name: string | null;
    renames_playlist: boolean;
    name_stays: boolean;
    same_name_exists: boolean;
    total_tracks: number;
    already_there: number;
    to_add_count: number;
    to_add: PlaylistSendTrack[];
    approximate_count: number;
    unmatched_count: number;
    unmatched: PlaylistSendTrack[];
    only_on_service: number;
    removed_on_service: number;
    has_changes: boolean;
}

export interface PlaylistSendResult {
    playlist_id: number;
    account_id: number;
    service_name: string;
    account_label: string;
    created: boolean;
    renamed: boolean;
    added: number;
    requested: number;
    not_found: number;
    /** Total que informa el servicio después de escribir, si se pudo leer. */
    remote_total: number | null;
    expected_total: number;
    /** Envío a medias: lo escrito hasta el fallo sigue en la cuenta. */
    error: string | null;
}

export interface PlaylistSendProgress {
    playlist_id: number;
    account_id: number;
    done: number;
    total: number;
}

// ==============================================
// PLAYLIST NEAR-DUPLICATES (#75)
// ==============================================

/** Estado de un par de casi duplicados. `dismissed` no llega a la ficha. */
export type PlaylistDuplicateStatus = 'possible_duplicate' | 'merged';

/** Decisión manual sobre un par. Nada se fusiona sin ella. */
export type PlaylistDuplicateDecision = 'merge' | 'dismiss';

/** Una pista que solo está en uno de los lados del par. */
export interface PlaylistDuplicateDiffTrack {
    track_id: number;
    title: string;
    artist_name: string | null;
}

/**
 * Un casi duplicado visto desde la ficha de `playlist_id`: mismo nombre
 * normalizado y >= 90 % de pistas en común (Jaccard), con el diff de pistas.
 */
export interface PlaylistDuplicateCandidate {
    review_id: number;
    playlist_id: number;
    other_playlist_id: number;
    other_playlist_name: string;
    other_service_name: string | null;
    other_account_name: string | null;
    status: PlaylistDuplicateStatus;
    shared_tracks: number;
    union_tracks: number;
    /** Jaccard en por mil (900 = 90,0 %). */
    similarity_permille: number;
    only_in_playlist: PlaylistDuplicateDiffTrack[];
    only_in_other: PlaylistDuplicateDiffTrack[];
    detected_at: string;
    decided_at: string | null;
}


// ==============================================
// SMART PLAYLISTS V2 (#430, builder UI)
// ==============================================

/** Modo de combinación de un grupo. v1 se lee siempre como `all`. */
export type SmartPlaylistMatch = 'all' | 'any';

/** Campos de regla aceptados por el backend v2 (lista blanca). */
export type SmartPlaylistField =
    | 'genre'
    | 'quality'
    | 'artist'
    | 'album'
    | 'year'
    | 'service'
    | 'hasLyrics'
    | 'addedDate'
    | 'title'
    | 'duration'
    | 'playCount'
    | 'lastPlayed'
    | 'favorite'
    | 'downloaded';

/** Operadores de regla aceptados por el backend v2. */
export type SmartPlaylistOperator =
    | 'contains'
    | 'is'
    | 'isNot'
    | 'greaterThan'
    | 'greaterThanOrEqual'
    | 'lessThan'
    | 'lessThanOrEqual';

/** Campos de orden aceptados por el backend v2. */
export type SmartPlaylistSortField =
    | 'title'
    | 'artist'
    | 'album'
    | 'genre'
    | 'year'
    | 'duration'
    | 'quality'
    | 'addedDate'
    | 'playCount'
    | 'lastPlayed'
    | 'favorite'
    | 'downloaded';

export type SmartPlaylistSortDirection = 'asc' | 'desc';

export interface SmartPlaylistRule {
    field: SmartPlaylistField;
    operator: SmartPlaylistOperator;
    value: string;
}

export interface SmartPlaylistRuleGroup {
    match: SmartPlaylistMatch;
    rules: SmartPlaylistRuleNode[];
}

export type SmartPlaylistRuleNode = SmartPlaylistRule | SmartPlaylistRuleGroup;

export interface SmartPlaylistSort {
    field: SmartPlaylistSortField;
    direction: SmartPlaylistSortDirection;
}

/**
 * Documento que la UI envía a `preview_smart_playlist` y guarda con
 * `create_smart_playlist` / `update_smart_playlist`. Siempre v2: una v1 se
 * abre como un AND plano y, al guardar, se reescribe versionada (sin migración
 * de esquema).
 */
export interface SmartPlaylistRulesDocument {
    version: 2;
    match: SmartPlaylistMatch;
    rules: SmartPlaylistRuleNode[];
    sort?: SmartPlaylistSort | null;
    limit?: number | null;
}

/** Pista del preview; el backend la serializa en camelCase. */
export interface SmartPlaylistPreviewTrack {
    id: number;
    title: string;
    artistName: string | null;
    albumName: string | null;
    durationMs: number | null;
    genre: string | null;
    releaseYear: number | null;
    playCount: number;
    lastPlayed: string | null;
    isFavorite: boolean;
    downloaded: boolean;
}

/** Recuento y primera página del resultado, sin persistir. */
export interface SmartPlaylistPreview {
    count: number;
    offset: number;
    limit: number;
    tracks: SmartPlaylistPreviewTrack[];
}
