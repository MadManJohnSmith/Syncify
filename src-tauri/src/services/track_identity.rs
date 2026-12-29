//! Identidad de pista del sync (issue #73, ADR-0006 decisión 16).
//!
//! Una sola función decide a qué Track canónico pertenece un ítem del
//! proveedor antes de tocarlo:
//!
//!   * **ISRC primero.** Un ISRC idéntico enlaza automáticamente: el mismo
//!     código de grabación exportado por otro servicio es la misma grabación.
//!   * **Huella después.** Sin ISRC local, la evidencia es artista + título +
//!     duración dentro de [`DURATION_TOLERANCE_MS`]. Los tres tienen que
//!     coincidir: **el título por sí solo nunca enlaza**, y una duración que
//!     falta no es evidencia de que la grabación sea la misma. El crédito de
//!     invitados (`(feat. …)`, `feat. …`) se separa en título y artista: es un
//!     crédito, no otra edición, y es la forma en que el motor guarda el Track.
//!   * **Lo ambiguo no se fusiona.** Si la huella encuentra más de un Track, se
//!     devuelve [`IdentityOutcome::Ambiguous`] con la evidencia de ambos lados
//!     para que el llamador la registre en `track_identity_reviews` (0115) y
//!     decida una persona. El sync importa el ítem como Track propio: no
//!     fusiona ni lo pierde.
//!
//! El ISRC del ítem manda sobre la huella: dos ISRC distintos son dos
//! grabaciones distintas y no se fusionan aunque el resto coincida. Si el
//! candidato local no tiene ISRC, la huella sí puede enlazarlo (el proveedor
//! omitió el código, no lo contradijo).
//!
//! El módulo no escribe fuera de la cola de revisión: la persistencia del Track
//! sigue siendo de `EnrichmentEngine::enrich_and_persist_sync_track`.

use std::collections::BTreeMap;

use sqlx::SqliteConnection;
use syncify_core_domain::metadata::{
    clean_mojibake, decode_html_entities, is_placeholder_artist, is_placeholder_title,
    strip_artist_role_annotations,
};

use crate::services::track_duplicates::not_merged_sql;
use crate::services::track_matcher::is_explicit_compatible;

/// Tolerancia de duración de la huella, en milisegundos. Misma que el matcher
/// de descargas (`services::track_matcher`): dos proveedores redondean distinto
/// el mismo máster, pero dos ediciones distintas se separan mucho más.
pub const DURATION_TOLERANCE_MS: i64 = 2_000;

/// Motivo del único caso que hoy llega a la cola de revisión: la huella
/// encontró más de un Track local. Es vocabulario del núcleo, no del
/// proveedor; la cola (0115) no tiene CHECK para que un motivo nuevo sea un
/// cambio de código y no otra migración.
pub const REASON_FINGERPRINT_MULTIPLE_CANDIDATES: &str = "fingerprint_multiple_candidates";

/// Dos copias de ediciones distintas del mismo álbum que ni el ISRC ni la huella
/// acústica confirman (0167). La vista de Reviews muestra el motivo tal cual,
/// por eso es una frase.
pub const REASON_CROSS_EDITION_UNCONFIRMED: &str =
    "Possibly the same song on another edition, not confirmed by ISRC or audio fingerprint";

/// El lado del proveedor que llega al sync.
pub struct IdentityRequest<'a> {
    pub service_id: i64,
    pub service_track_id: &'a str,
    pub account_id: Option<i64>,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: Option<&'a str>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<&'a str>,
    pub explicit: Option<bool>,
}

/// Qué prueba sostiene el enlace. Se registra para diagnóstico: un enlace por
/// huella no es el mismo hecho que uno por ISRC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityBasis {
    Isrc,
    Fingerprint,
}

/// Un Track local que compite por el ítem, con la evidencia congelada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityCandidate {
    pub track_id: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub isrc: Option<String>,
    pub duration_delta_ms: Option<i64>,
}

/// Decisión de identidad. `Ambiguous` nunca enlaza: el llamador importa el ítem
/// como Track propio y deja la revisión abierta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityOutcome {
    Linked { track_id: i64, basis: IdentityBasis },
    New,
    Ambiguous { candidates: Vec<IdentityCandidate> },
}

/// Texto comparable de identidad: entidades HTML, mojibake, mayúsculas y
/// espacios colapsados. No usa `clean_title`: quitar «(Live)» o «(Remaster)»
/// convertiría dos ediciones distintas en la misma grabación.
fn normalize_identity_text(raw: &str) -> String {
    let decoded = decode_html_entities(raw);
    clean_mojibake(&decoded)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Crédito sin la parte de invitados. «Song (feat. Guest)» y «Song» son la
/// misma grabación: el invitado es un crédito, no otra edición. Es la misma
/// separación que `EnrichmentEngine::enrich_and_persist_sync_track` aplica
/// antes de guardar el Track (`clean_title_and_extract_featured`), así que la
/// huella compara la forma que la base realmente conserva. Las marcas de
/// edición («(Live)», «(Remaster)») siguen siendo evidencia y no se tocan.
fn without_featured_credit(raw: &str) -> String {
    let (base, _) = syncify_core_domain::metadata::clean_title_and_extract_featured(raw);
    base
}

fn normalize_artist(raw: &str) -> String {
    normalize_identity_text(&without_featured_credit(&strip_artist_role_annotations(
        raw,
    )))
}

fn normalize_title(raw: &str) -> String {
    normalize_identity_text(&without_featured_credit(raw))
}

/// Forma canónica de un ISRC: sin guiones ni espacios y en mayúsculas.
///
/// Es la misma identidad que la 0064 aplica a `tracks.isrc`
/// (`UPPER(REPLACE(TRIM(isrc), '-', ''))`), ampliada con los espacios
/// internos que algunos proveedores intercalan. No valida la forma: eso lo
/// decide `is_valid_isrc`. La comparte el matcher de descargas para que no
/// existan dos definiciones de «mismo ISRC».
pub fn normalize_isrc(raw: &str) -> String {
    raw.chars()
        .filter(|character| *character != '-' && !character.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Normaliza y valida un ISRC contra `syncify_core_domain::metadata::is_valid_isrc`.
///
/// Con `strip_separators = true` elimina guiones y espacios antes de validar
/// (vía [`normalize_isrc`]); con `false` solo recorta extremos y pasa a
/// mayúsculas para conservar la validación estricta sin separadores internos.
pub fn normalize_valid_isrc(raw: Option<&str>, strip_separators: bool) -> Option<String> {
    let raw = raw?;
    let normalized = if strip_separators {
        normalize_isrc(raw)
    } else {
        raw.trim().to_uppercase()
    };
    syncify_core_domain::metadata::is_valid_isrc(&normalized).then_some(normalized)
}

fn isrc_evidence(item_isrc: Option<&str>) -> Option<String> {
    item_isrc
        .map(normalize_isrc)
        .filter(|value| !value.is_empty())
}

/// Consulta de respaldo por ISRC normalizado.
///
/// La expresión y el filtro `WHERE isrc IS NOT NULL` deben coincidir carácter a
/// carácter con el índice parcial `idx_tracks_isrc_normalized` (migración 0180)
/// para que SQLite use una búsqueda cubierta `O(log N)` en vez de `SCAN tracks`.
const ISRC_NORMALIZED_FALLBACK_SQL: &str = "SELECT id FROM tracks
     WHERE isrc IS NOT NULL
       AND UPPER(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', '')) = ?
     ORDER BY id";

/// Resuelve la identidad del ítem contra los Tracks canónicos.
///
/// No escribe: la revisión la registra [`record_review`] con lo que devuelve
/// esta función.
pub async fn resolve_identity(
    conn: &mut SqliteConnection,
    request: &IdentityRequest<'_>,
) -> Result<IdentityOutcome, String> {
    if let Some(isrc) = isrc_evidence(request.isrc) {
        // Mismo NOCASE que el índice único de 0064:186; comparar en BINARY
        // trataba `USCGH…` y `uscgh…` como grabaciones distintas.
        let mut matches: Vec<(i64,)> =
            sqlx::query_as("SELECT id FROM tracks WHERE isrc = ? COLLATE NOCASE ORDER BY id")
                .bind(&isrc)
                .fetch_all(&mut *conn)
                .await
                .map_err(|e| format!("identity ISRC lookup failed: {e}"))?;
        if matches.is_empty() {
            // La 0064 compactó lo que existía al aplicarse, pero varias rutas
            // de proveedor siguen insertando el ISRC tal cual (con guiones o
            // espacios) durante la sesión. Sin este fallback el ítem compacto
            // no enlazaría con esa fila.
            matches = sqlx::query_as(ISRC_NORMALIZED_FALLBACK_SQL)
                .bind(&isrc)
                .fetch_all(&mut *conn)
                .await
                .map_err(|e| format!("identity ISRC fallback lookup failed: {e}"))?;
        }
        // Una fila plegada que conserva su ISRC (fusión «misma canción», #814)
        // sigue ocupando el código: el ítem enlaza con la fila que quedó, no
        // con la plegada, o el siguiente sync resucitaría el duplicado.
        let mut live: Vec<(i64,)> = Vec::new();
        for (id,) in matches {
            let id = follow_applied_merge(conn, id).await?;
            if !live.iter().any(|(seen,)| *seen == id) {
                live.push((id,));
            }
        }
        match live.as_slice() {
            [] => {}
            [(track_id,)] => {
                return Ok(IdentityOutcome::Linked {
                    track_id: *track_id,
                    basis: IdentityBasis::Isrc,
                })
            }
            // El índice único NOCASE debería impedirlo; si una BD migrada
            // arrastra dos filas, no se elige una al azar.
            _ => return Err("needs_review: ISRC maps to multiple canonical tracks".to_string()),
        }
    }

    let candidates = fingerprint_candidates(conn, request).await?;
    Ok(match candidates.len() {
        0 => IdentityOutcome::New,
        1 => IdentityOutcome::Linked {
            track_id: candidates[0].track_id,
            basis: IdentityBasis::Fingerprint,
        },
        _ => IdentityOutcome::Ambiguous { candidates },
    })
}

/// La fila que quedó tras las fusiones vigentes de `track_id`: él mismo si no
/// está plegado. Las fusiones se encadenan; el tope corta un ciclo imposible.
async fn follow_applied_merge(conn: &mut SqliteConnection, track_id: i64) -> Result<i64, String> {
    let mut current = track_id;
    for _ in 0..16 {
        let target: Option<i64> = sqlx::query_scalar(
            "SELECT target_track_id FROM track_merges \
             WHERE source_track_id = ? AND status = 'applied'",
        )
        .bind(current)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| format!("identity merge lookup failed: {e}"))?;
        match target {
            Some(next) => current = next,
            None => break,
        }
    }
    Ok(current)
}

/// Candidatos locales para la huella del ítem, ordenados por `track_id`.
async fn fingerprint_candidates(
    conn: &mut SqliteConnection,
    request: &IdentityRequest<'_>,
) -> Result<Vec<IdentityCandidate>, String> {
    // Una duración ausente, 0 o negativa no es evidencia: el repo ya trata
    // `> 0` como conocido (favorites, download/identity) y hay rutas que
    // pasan `Some(0)` sin filtrar.
    let Some(duration_ms) = request.duration_ms.filter(|duration| *duration > 0) else {
        return Ok(Vec::new());
    };
    // Sin artista y título utilizables no hay huella: el título solo no enlaza.
    if is_placeholder_artist(request.artist) || is_placeholder_title(request.title) {
        return Ok(Vec::new());
    }

    let rows: Vec<(
        i64,
        String,
        i64,
        Option<String>,
        Option<i32>,
        Option<String>,
        String,
    )> = sqlx::query_as(&format!(
        r#"
            SELECT t.id, t.title, t.duration_ms, t.isrc, t.explicit, al.title, a.name
            FROM tracks t
            LEFT JOIN albums al ON al.id = t.album_id
            JOIN track_artists ta ON ta.track_id = t.id
                AND (ta.role IN ('primary', 'main') OR ta.role IS NULL)
            JOIN artists a ON a.id = ta.artist_id
            WHERE t.duration_ms BETWEEN ? AND ? AND t.duration_ms > 0
              AND {live}
            ORDER BY t.id, a.id
            "#,
        // Una fila plegada no es candidata: enlazar a ella la resucitaría
        // como duplicado (#779).
        live = not_merged_sql("t"),
    ))
    .bind(duration_ms - DURATION_TOLERANCE_MS)
    .bind(duration_ms + DURATION_TOLERANCE_MS)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("identity fingerprint lookup failed: {e}"))?;

    // Una fila por (Track, artista primario): varias colaboraciones del mismo
    // Track no son varios candidatos.
    let mut by_track: BTreeMap<
        i64,
        (
            String,
            i64,
            Option<String>,
            Option<i32>,
            Option<String>,
            Vec<String>,
        ),
    > = BTreeMap::new();
    for (track_id, title, track_duration, isrc, explicit, album, artist) in rows {
        by_track
            .entry(track_id)
            .or_insert((title, track_duration, isrc, explicit, album, Vec::new()))
            .5
            .push(artist);
    }

    let artist = normalize_artist(request.artist);
    let title = normalize_title(request.title);
    let item_isrc = isrc_evidence(request.isrc);
    let mut candidates = Vec::new();
    for (track_id, (cand_title, cand_duration, cand_isrc, cand_explicit, album, artists)) in
        by_track
    {
        if !artists.iter().any(|name| normalize_artist(name) == artist) {
            continue;
        }
        if normalize_title(&cand_title) != title {
            continue;
        }
        if !is_explicit_compatible(request.explicit, cand_explicit) {
            continue;
        }
        // Dos ISRC distintos son dos grabaciones: la huella no puede pisarlos.
        // Se comparan en forma canónica para que los guiones o las mayúsculas
        // del proveedor no conviertan el mismo código en una contradicción.
        if let (Some(item_isrc), Some(cand_isrc)) = (item_isrc.as_deref(), cand_isrc.as_deref()) {
            let cand_isrc = normalize_isrc(cand_isrc);
            if !cand_isrc.is_empty() && cand_isrc != item_isrc {
                continue;
            }
        }
        candidates.push(IdentityCandidate {
            track_id,
            title: Some(cand_title),
            artist: artists.first().cloned(),
            album,
            duration_ms: Some(cand_duration),
            isrc: cand_isrc,
            duration_delta_ms: Some((cand_duration - duration_ms).abs()),
        });
    }
    Ok(candidates)
}

/// Registra (o refresca) la revisión `pending` del ítem y congela la evidencia
/// de los candidatos. Idempotente: reintentar el mismo ítem actualiza la fila
/// abierta en vez de acumular duplicados.
pub async fn record_review(
    conn: &mut SqliteConnection,
    request: &IdentityRequest<'_>,
    candidates: &[IdentityCandidate],
) -> Result<i64, String> {
    record_review_for(
        conn,
        request,
        candidates,
        REASON_FINGERPRINT_MULTIPLE_CANDIDATES,
    )
    .await
}

/// [`record_review`] con el motivo que lo trajo a la cola.
pub async fn record_review_for(
    conn: &mut SqliteConnection,
    request: &IdentityRequest<'_>,
    candidates: &[IdentityCandidate],
    reason: &str,
) -> Result<i64, String> {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM track_identity_reviews
         WHERE service_id = ? AND service_track_id = ? AND reason = ? AND status = 'pending'",
    )
    .bind(request.service_id)
    .bind(request.service_track_id)
    .bind(reason)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("identity review lookup failed: {e}"))?;

    let review_id = match existing {
        Some(review_id) => {
            sqlx::query(
                "UPDATE track_identity_reviews SET
                    account_id = ?,
                    incoming_title = ?,
                    incoming_artist = ?,
                    incoming_album = ?,
                    incoming_duration_ms = ?,
                    incoming_isrc = ?,
                    updated_at = CURRENT_TIMESTAMP
                 WHERE id = ?",
            )
            .bind(request.account_id)
            .bind(request.title)
            .bind(request.artist)
            .bind(request.album)
            .bind(request.duration_ms)
            .bind(request.isrc)
            .bind(review_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| format!("identity review refresh failed: {e}"))?;
            review_id
        }
        None => sqlx::query_scalar(
            "INSERT INTO track_identity_reviews (
                service_id, service_track_id, account_id, reason,
                incoming_title, incoming_artist, incoming_album,
                incoming_duration_ms, incoming_isrc
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             RETURNING id",
        )
        .bind(request.service_id)
        .bind(request.service_track_id)
        .bind(request.account_id)
        .bind(reason)
        .bind(request.title)
        .bind(request.artist)
        .bind(request.album)
        .bind(request.duration_ms)
        .bind(request.isrc)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| format!("identity review insert failed: {e}"))?,
    };

    sqlx::query("DELETE FROM track_identity_review_candidates WHERE review_id = ?")
        .bind(review_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("identity review evidence reset failed: {e}"))?;
    for candidate in candidates {
        sqlx::query(
            "INSERT INTO track_identity_review_candidates (
                review_id, track_id, title, artist, album, duration_ms, isrc, duration_delta_ms
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(review_id)
        .bind(candidate.track_id)
        .bind(&candidate.title)
        .bind(&candidate.artist)
        .bind(&candidate.album)
        .bind(candidate.duration_ms)
        .bind(&candidate.isrc)
        .bind(candidate.duration_delta_ms)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("identity review evidence failed: {e}"))?;
    }
    Ok(review_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    async fn pool() -> SqlitePool {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    /// Siembra un Track con su artista primario y devuelve su id.
    async fn track(
        conn: &mut SqliteConnection,
        artist: &str,
        title: &str,
        duration_ms: i64,
        isrc: Option<&str>,
    ) -> i64 {
        let artist_id: i64 = sqlx::query_scalar(
            "INSERT INTO artists (name) VALUES (?) ON CONFLICT(name COLLATE NOCASE) DO UPDATE SET id = id RETURNING id",
        )
        .bind(artist)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms, isrc) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(title)
        .bind(duration_ms)
        .bind(isrc)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(&mut *conn)
        .await
        .unwrap();
        track_id
    }

    fn request<'a>(
        artist: &'a str,
        title: &'a str,
        duration_ms: Option<i64>,
    ) -> IdentityRequest<'a> {
        IdentityRequest {
            service_id: 1,
            service_track_id: "item-1",
            account_id: None,
            title,
            artist,
            album: Some("Album"),
            duration_ms,
            isrc: None,
            explicit: None,
        }
    }

    #[test]
    fn la_normalizacion_conserva_la_edicion_y_pliega_la_forma() {
        assert_eq!(
            normalize_title("Song  (Remastered 2011)"),
            normalize_title("Song (Remastered 2011)")
        );
        assert_eq!(
            normalize_title("Rock &amp; Roll"),
            normalize_title("rock & roll")
        );
        assert_ne!(
            normalize_title("Song"),
            normalize_title("Song (Live)"),
            "el sufijo de edición es evidencia, no ruido"
        );
        assert_eq!(
            normalize_artist("Nena (CV: Akari)"),
            normalize_artist("nena")
        );
    }

    #[tokio::test]
    async fn la_duracion_decide_la_huella_solo_dentro_de_tolerancia() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let _fingerprint = track(
            &mut conn,
            "Fingerprint Artist",
            "Fingerprint Song",
            240_000,
            None,
        )
        .await;
        let daft_punk = track(&mut conn, "Daft Punk", "Aerodynamic", 212_000, None).await;

        // (artista, título, duración, id esperado si enlaza)
        let cases = [
            // Dentro de la tolerancia enlaza por huella.
            (
                "Daft Punk feat. Guest",
                "Aerodynamic (feat. Guest)",
                Some(211_700),
                Some(daft_punk),
            ),
            // Fuera de la tolerancia no enlaza.
            (
                "Fingerprint Artist",
                "Fingerprint Song",
                Some(242_001),
                None,
            ),
            // Sin duración no hay huella: el título solo no enlaza.
            ("Fingerprint Artist", "Fingerprint Song", None, None),
            // La marca de edición sigue separando: «Live» no es un invitado.
            ("Daft Punk", "Aerodynamic (Live)", Some(211_000), None),
        ];

        for (artist, title, duration_ms, expected) in cases {
            let outcome = resolve_identity(&mut conn, &request(artist, title, duration_ms))
                .await
                .unwrap();
            match expected {
                Some(track_id) => assert_eq!(
                    outcome,
                    IdentityOutcome::Linked {
                        track_id,
                        basis: IdentityBasis::Fingerprint
                    },
                    "{artist} / {title}"
                ),
                None => assert_eq!(outcome, IdentityOutcome::New, "{artist} / {title}"),
            }
        }
    }

    #[tokio::test]
    async fn el_artista_forma_parte_de_la_huella() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        track(&mut conn, "Artist One", "Shared Title", 180_000, None).await;

        let otro = resolve_identity(
            &mut conn,
            &request("Artist Two", "Shared Title", Some(180_000)),
        )
        .await
        .unwrap();
        assert_eq!(otro, IdentityOutcome::New);
    }

    #[tokio::test]
    async fn dos_candidatos_son_ambiguos_y_la_revision_guarda_ambos_lados() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let a = track(
            &mut conn,
            "Twice",
            "Same Song",
            200_000,
            Some("ED73DUPL0001"),
        )
        .await;
        let b = track(
            &mut conn,
            "Twice",
            "Same Song",
            200_900,
            Some("ED73DUPL0002"),
        )
        .await;

        let decision = resolve_identity(&mut conn, &request("Twice", "Same Song", Some(200_400)))
            .await
            .unwrap();
        let IdentityOutcome::Ambiguous { candidates } = decision else {
            panic!("dos candidatos tienen que ser ambiguos, no un enlace");
        };
        assert_eq!(
            candidates.iter().map(|c| c.track_id).collect::<Vec<_>>(),
            vec![a, b]
        );

        let review_id = record_review(
            &mut conn,
            &request("Twice", "Same Song", Some(200_400)),
            &candidates,
        )
        .await
        .unwrap();
        let evidence: Vec<(i64, Option<i64>)> = sqlx::query_as(
            "SELECT track_id, duration_delta_ms FROM track_identity_review_candidates
             WHERE review_id = ? ORDER BY track_id",
        )
        .bind(review_id)
        .fetch_all(&mut *conn)
        .await
        .unwrap();
        assert_eq!(evidence, vec![(a, Some(400)), (b, Some(500))]);
        let incoming: (String, String, Option<i64>) = sqlx::query_as(
            "SELECT incoming_artist, incoming_title, incoming_duration_ms
             FROM track_identity_reviews WHERE id = ?",
        )
        .bind(review_id)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        assert_eq!(
            incoming,
            ("Twice".to_string(), "Same Song".to_string(), Some(200_400))
        );
    }

    #[tokio::test]
    async fn registrar_la_misma_revision_dos_veces_no_duplica_la_cola() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let a = track(&mut conn, "Twice", "Same Song", 200_000, None).await;
        let b = track(&mut conn, "Twice", "Same Song", 200_900, None).await;
        let request = request("Twice", "Same Song", Some(200_400));
        let IdentityOutcome::Ambiguous { candidates } =
            resolve_identity(&mut conn, &request).await.unwrap()
        else {
            panic!("dos candidatos tienen que ser ambiguos");
        };

        let first = record_review(&mut conn, &request, &candidates)
            .await
            .unwrap();
        let second = record_review(&mut conn, &request, &candidates)
            .await
            .unwrap();

        assert_eq!(first, second, "la revisión abierta se refresca");
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM track_identity_reviews WHERE status = 'pending'",
        )
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        assert_eq!(open, 1);
        let evidence: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM track_identity_review_candidates WHERE review_id = ?",
        )
        .bind(first)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        assert_eq!(evidence, 2, "la evidencia no se acumula al reintentar");
        assert_eq!(
            resolve_identity(&mut conn, &request).await.unwrap(),
            IdentityOutcome::Ambiguous {
                candidates: vec![
                    IdentityCandidate {
                        track_id: a,
                        title: Some("Same Song".into()),
                        artist: Some("Twice".into()),
                        album: None,
                        duration_ms: Some(200_000),
                        isrc: None,
                        duration_delta_ms: Some(400),
                    },
                    IdentityCandidate {
                        track_id: b,
                        title: Some("Same Song".into()),
                        artist: Some("Twice".into()),
                        album: None,
                        duration_ms: Some(200_900),
                        isrc: None,
                        duration_delta_ms: Some(500),
                    },
                ]
            }
        );
    }

    #[tokio::test]
    async fn el_isrc_decide_antes_que_la_huella() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();

        // (nombre, siembra (artista, título, duración, isrc),
        //  petición (artista, título, duración, isrc), enlaza por ISRC)
        let cases = [
            (
                "dos ISRC distintos son dos grabaciones",
                ("Artist", "Song", 200_000, Some("ED73OTHER001")),
                ("Artist", "Song", Some(200_000), "ED73MINE0001"),
                false,
            ),
            (
                "el ISRC idéntico enlaza aunque la huella no coincida",
                ("Same Artist", "Same Song", 200_000, Some("ED73SAME0001")),
                ("Same Artist", "Otro título", None, "ed73same0001"),
                true,
            ),
        ];

        for (
            label,
            (artist, title, duration_ms, isrc),
            (req_artist, req_title, req_duration, req_isrc),
            links,
        ) in cases
        {
            let existing = track(&mut conn, artist, title, duration_ms, isrc).await;
            let mut req = request(req_artist, req_title, req_duration);
            req.isrc = Some(req_isrc);
            let outcome = resolve_identity(&mut conn, &req).await.unwrap();
            if links {
                assert_eq!(
                    outcome,
                    IdentityOutcome::Linked {
                        track_id: existing,
                        basis: IdentityBasis::Isrc
                    },
                    "{label}"
                );
            } else {
                assert_eq!(outcome, IdentityOutcome::New, "{label}");
            }
        }
    }

    #[tokio::test]
    async fn un_artista_o_titulo_placeholder_no_usan_huella() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        track(&mut conn, "Real Artist", "Unknown Track", 200_000, None).await;
        track(&mut conn, "Real Artist", "Shared Title", 200_000, None).await;

        let titulo_placeholder = resolve_identity(
            &mut conn,
            &request("Real Artist", "Unknown Track", Some(200_000)),
        )
        .await
        .unwrap();
        assert_eq!(titulo_placeholder, IdentityOutcome::New);

        // El trigger de 0079 ni siquiera deja guardar «Unknown Artist» como
        // artista; el ítem con ese crédito tampoco puede usar la huella.
        let artista_placeholder = resolve_identity(
            &mut conn,
            &request("Unknown Artist", "Shared Title", Some(200_000)),
        )
        .await
        .unwrap();
        assert_eq!(artista_placeholder, IdentityOutcome::New);
    }

    #[tokio::test]
    async fn el_explicito_incompatible_no_es_candidato() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let existing = track(&mut conn, "Artist", "Song", 200_000, None).await;
        sqlx::query("UPDATE tracks SET explicit = 1 WHERE id = ?")
            .bind(existing)
            .execute(&mut *conn)
            .await
            .unwrap();

        let mut req = request("Artist", "Song", Some(200_000));
        req.explicit = Some(false);
        assert_eq!(
            resolve_identity(&mut conn, &req).await.unwrap(),
            IdentityOutcome::New,
            "una versión explícita y una limpia no son la misma pista"
        );
    }

    #[test]
    fn normalize_valid_isrc_respects_strip_separators() {
        // Lenient separator stripping (strip_separators = true)
        assert_eq!(
            normalize_valid_isrc(Some("  us-um7 16-07007\t"), true).as_deref(),
            Some("USUM71607007")
        );
        assert_eq!(
            normalize_valid_isrc(Some("usum71607007"), true).as_deref(),
            Some("USUM71607007")
        );
        assert_eq!(normalize_valid_isrc(Some("123456789012"), true), None);
        assert_eq!(normalize_valid_isrc(Some("USUM7160700"), true), None);
        assert_eq!(normalize_valid_isrc(Some(" - "), true), None);
        assert_eq!(normalize_valid_isrc(None, true), None);

        // Strict validation without separator stripping (strip_separators = false)
        assert_eq!(
            normalize_valid_isrc(Some("  usum71607007 "), false).as_deref(),
            Some("USUM71607007")
        );
        assert_eq!(normalize_valid_isrc(Some("US-UM7-16-07007"), false), None);
        assert_eq!(normalize_valid_isrc(Some("US UM7 16 07007"), false), None);
        assert_eq!(normalize_valid_isrc(Some("USUM7160700"), false), None);
        assert_eq!(normalize_valid_isrc(Some(""), false), None);
        assert_eq!(normalize_valid_isrc(None, false), None);
    }

    async fn fallback_query_plan(conn: &mut SqliteConnection, isrc: &str) -> Vec<String> {
        let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!(
            "EXPLAIN QUERY PLAN {ISRC_NORMALIZED_FALLBACK_SQL}"
        ))
        .persistent(false)
        .bind(isrc)
        .fetch_all(&mut *conn)
        .await
        .expect("EXPLAIN QUERY PLAN for ISRC fallback");
        rows.into_iter().map(|(_, _, _, detail)| detail).collect()
    }

    fn uses_normalized_isrc_index(plan: &[String]) -> bool {
        plan.iter().any(|d| {
            d.contains("SEARCH tracks USING ") && d.contains("INDEX idx_tracks_isrc_normalized")
        })
    }

    #[tokio::test]
    async fn isrc_fallback_uses_index_and_links_formatted_isrcs() {
        let pool = pool().await;
        let mut conn = pool.acquire().await.unwrap();

        let idx_name: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_tracks_isrc_normalized'",
        )
        .fetch_optional(&mut *conn)
        .await
        .unwrap();
        assert_eq!(
            idx_name.as_deref(),
            Some("idx_tracks_isrc_normalized"),
            "migration 0180 must create idx_tracks_isrc_normalized"
        );

        let hyphenated = track(
            &mut conn,
            "Artist A",
            "Hyphenated Track",
            200_000,
            Some("US-CGH-12-34567"),
        )
        .await;
        let spaced_lower = track(
            &mut conn,
            "Artist B",
            "Spaced Lower Track",
            210_000,
            Some("gb ayc 99 00001"),
        )
        .await;
        let padded_mixed = track(
            &mut conn,
            "Artist C",
            "Padded Mixed Track",
            220_000,
            Some("  fr-z01 23-45678 "),
        )
        .await;
        let merge_target = track(&mut conn, "Artist A", "Canonical Target", 200_000, None).await;

        let plan = fallback_query_plan(&mut conn, "USCGH1234567").await;
        assert!(
            uses_normalized_isrc_index(&plan),
            "expected fallback query to use idx_tracks_isrc_normalized, got: {plan:?}"
        );
        assert!(
            !plan.iter().any(|d| d.contains("SCAN tracks")),
            "fallback query must not fall back to SCAN tracks: {plan:?}"
        );

        for (incoming_isrc, expected_id) in [
            ("USCGH1234567", hyphenated),
            ("us-cgh-12-34567", hyphenated),
            ("GBAYC9900001", spaced_lower),
            ("gb-ayc-99-00001", spaced_lower),
            ("FRZ012345678", padded_mixed),
        ] {
            let mut req = request("Other Artist", "Other Title", None);
            req.isrc = Some(incoming_isrc);
            assert_eq!(
                resolve_identity(&mut conn, &req).await.unwrap(),
                IdentityOutcome::Linked {
                    track_id: expected_id,
                    basis: IdentityBasis::Isrc,
                },
                "expected formatted ISRC {incoming_isrc} to link to track {expected_id}"
            );
        }

        // Verify follow_applied_merge still resolves through applied track_merges.
        sqlx::query(
            "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json, status)
             VALUES (?, ?, 'isrc', '{}', 'applied')",
        )
        .bind(hyphenated)
        .bind(merge_target)
        .execute(&mut *conn)
        .await
        .unwrap();

        let mut merged_req = request("Other Artist", "Other Title", None);
        merged_req.isrc = Some("USCGH1234567");
        assert_eq!(
            resolve_identity(&mut conn, &merged_req).await.unwrap(),
            IdentityOutcome::Linked {
                track_id: merge_target,
                basis: IdentityBasis::Isrc,
            },
            "fallback ISRC lookup must follow applied track_merges"
        );

        // Dropping the index must cause the query plan to degrade to SCAN tracks,
        // proving the assertion above fails if idx_tracks_isrc_normalized is absent.
        sqlx::query("DROP INDEX idx_tracks_isrc_normalized")
            .execute(&mut *conn)
            .await
            .unwrap();
        let degraded_plan = fallback_query_plan(&mut conn, "USCGH1234567").await;
        assert!(
            !uses_normalized_isrc_index(&degraded_plan),
            "expected idx_tracks_isrc_normalized not to be used after DROP INDEX, got: {degraded_plan:?}"
        );
        assert!(
            degraded_plan.iter().any(|d| d.contains("SCAN tracks")),
            "expected SCAN tracks when idx_tracks_isrc_normalized is dropped, got: {degraded_plan:?}"
        );
    }

    #[tokio::test]
    async fn migration_0180_upgrades_with_duplicate_normalized_isrcs_and_preserves_needs_review() {
        let pool = crate::db::test_memory_pool_through(Some(173), true).await;
        {
            let mut conn = pool.acquire().await.unwrap();
            track(
                &mut conn,
                "Artist Dup",
                "Duplicate Variant 1",
                200_000,
                Some("US-DUP-12-34567"),
            )
            .await;
            track(
                &mut conn,
                "Artist Dup",
                "Duplicate Variant 2",
                200_000,
                Some("US DUP 12 34567"),
            )
            .await;
        }

        // Apply migration 0180 on top of a database that already has two rows
        // normalizing to the same ISRC.
        crate::db::run_test_migrations_through(&pool, None).await;

        let mut conn = pool.acquire().await.unwrap();
        let plan = fallback_query_plan(&mut conn, "USDUP1234567").await;
        assert!(
            uses_normalized_isrc_index(&plan),
            "expected idx_tracks_isrc_normalized after 0173 -> 0180 upgrade, got: {plan:?}"
        );
        assert!(
            !plan.iter().any(|d| d.contains("SCAN tracks")),
            "fallback query must not scan tracks after 0173 -> 0180 upgrade: {plan:?}"
        );

        // Stored raw ISRCs must remain untouched (migration 0151 contract).
        let stored_isrcs: Vec<String> =
            sqlx::query_scalar("SELECT isrc FROM tracks WHERE isrc IS NOT NULL ORDER BY id")
                .fetch_all(&mut *conn)
                .await
                .unwrap();
        assert_eq!(
            stored_isrcs,
            vec!["US-DUP-12-34567".to_string(), "US DUP 12 34567".to_string()]
        );

        let mut req = request("Other Artist", "Other Title", None);
        req.isrc = Some("USDUP1234567");
        let err = resolve_identity(&mut conn, &req).await.unwrap_err();
        assert_eq!(err, "needs_review: ISRC maps to multiple canonical tracks");
    }
}
