//! Track matching and deduplication utilities
//!
//! Provides shared logic for finding or creating tracks using ISRC as primary key.
//! These utilities are designed to be used by service importers for consistent track handling.

use sqlx::SqlitePool;
use syncify_core_domain::metadata::{is_placeholder_title, ProviderTrackIdentity};

use crate::services::track_identity::{self, normalize_isrc};

/// Result of a track lookup or creation
#[derive(Debug, Clone)]
// Construido por `find_or_create_track_with_identity`, que solo la exercise
// `tests/catalog_identity_and_import_prevention_test.rs`.
#[allow(dead_code)]
pub struct TrackMatch {
    pub track_id: i64,
    pub is_new: bool,
}

/// Check if an explicit requirement is compatible with an existing track's explicit flag.
/// Explicit is a hard discrimination criterion: an explicit track must not collapse onto a clean track,
/// and a clean track must not collapse onto an explicit track.
// Cubierta por `tests/duplicates_level2_3_merge_test.rs`.
#[allow(dead_code)]
pub fn is_explicit_compatible(req_explicit: Option<bool>, db_explicit: Option<i32>) -> bool {
    match (req_explicit, db_explicit) {
        (Some(true), Some(0)) => false,
        (Some(false), Some(exp)) if exp != 0 => false,
        _ => true,
    }
}

/// Check if two tracks match by normalized title (via clean_title) and duration tolerance ± 2000 ms.
// Cubierta por `tests/duplicates_level2_3_merge_test.rs`.
#[allow(dead_code)]
pub fn is_fuzzy_track_match(
    title_a: &str,
    dur_a: Option<i64>,
    title_b: &str,
    dur_b: Option<i64>,
) -> bool {
    let clean_a = syncify_core_domain::metadata::clean_title(title_a);
    let clean_b = syncify_core_domain::metadata::clean_title(title_b);
    if clean_a.is_empty() || clean_b.is_empty() || clean_a != clean_b {
        return false;
    }
    match (dur_a, dur_b) {
        (Some(da), Some(db)) => (da - db).abs() <= 2000,
        _ => true,
    }
}

/// Busca el Track canónico por ISRC en forma canónica.
///
/// Primero usa el índice (`isrc = ? COLLATE NOCASE`). Si no hay fila, compara
/// la forma canónica del valor guardado: un proveedor pudo persistirlo con
/// guiones o espacios después de la 0064.
async fn find_track_by_isrc(db: &SqlitePool, isrc: &str) -> Option<(i64, Option<i32>)> {
    let exact = sqlx::query_as::<_, (i64, Option<i32>)>(
        "SELECT id, explicit FROM tracks WHERE isrc = ? COLLATE NOCASE LIMIT 1",
    )
    .bind(isrc)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();
    if exact.is_some() {
        return exact;
    }
    sqlx::query_as::<_, (i64, Option<i32>)>(
        "SELECT id, explicit FROM tracks
         WHERE isrc IS NOT NULL
           AND UPPER(REPLACE(REPLACE(TRIM(isrc), '-', ''), ' ', '')) = ?
         LIMIT 1",
    )
    .bind(isrc)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}

/// Find an existing track by (service_id, service_track_id) first, then valid ISRC with explicit check,
/// then normalized fuzzy matching within album/artist, or create a new one.
// Cubierta por `tests/catalog_identity_and_import_prevention_test.rs`.
#[allow(dead_code)]
pub async fn find_or_create_track_with_identity(
    db: &SqlitePool,
    identity: &ProviderTrackIdentity,
    album_id: Option<i64>,
) -> Result<TrackMatch, String> {
    let requested_isrc = track_identity::normalize_valid_isrc(identity.isrc.as_deref(), true);

    // Step 1: Check existing source mapping by (service_id, service_track_id)
    if let Ok(Some((existing_id,))) = sqlx::query_as::<_, (i64,)>(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1",
    )
    .bind(identity.service_id)
    .bind(&identity.service_track_id)
    .fetch_optional(db)
    .await
    {
        if let Some(alb_id) = album_id {
            let _ = crate::db::write_or_log(
                "find_or_create_track_with_identity",
                sqlx::query("UPDATE tracks SET album_id = COALESCE(album_id, ?) WHERE id = ?")
                    .bind(alb_id)
                    .bind(existing_id)
                    .execute(db),
            )
            .await;
        }
        return Ok(TrackMatch {
            track_id: existing_id,
            is_new: false,
        });
    }

    // Step 2: Try to find by validated ISRC (never numeric IDs) with explicit compatibility check
    if let Some(valid_isrc) = requested_isrc.as_deref() {
        if let Some((existing_id, existing_explicit)) = find_track_by_isrc(db, valid_isrc).await {
            if is_explicit_compatible(identity.explicit, existing_explicit) {
                if let Some(alb_id) = album_id {
                    let _ = crate::db::write_or_log(
                        "find_or_create_track_with_identity",
                        sqlx::query(
                            "UPDATE tracks SET album_id = COALESCE(album_id, ?) WHERE id = ?",
                        )
                        .bind(alb_id)
                        .bind(existing_id)
                        .execute(db),
                    )
                    .await;
                }
                return Ok(TrackMatch {
                    track_id: existing_id,
                    is_new: false,
                });
            }
        }
    }

    // Step 2.5: Fuzzy search by normalized title (clean_title) and duration ± 2000 ms
    let safe_title = identity.title.as_deref().unwrap_or("Unknown Track");
    let is_placeholder = is_placeholder_title(safe_title);

    if !is_placeholder {
        // Step 2.5a: Search within album if album_id is present
        if let Some(alb_id) = album_id {
            if let Ok(candidates) =
                sqlx::query_as::<_, (i64, String, Option<i64>, Option<i32>, Option<String>)>(
                    "SELECT id, title, duration_ms, explicit, isrc FROM tracks WHERE album_id = ?",
                )
                .bind(alb_id)
                .fetch_all(db)
                .await
            {
                for (cand_id, cand_title, cand_dur, cand_exp, cand_isrc) in candidates {
                    if !is_explicit_compatible(identity.explicit, cand_exp) {
                        continue;
                    }
                    if let (Some(req_isrc), Some(db_isrc)) =
                        (requested_isrc.as_deref(), cand_isrc.as_deref())
                    {
                        let db_isrc = normalize_isrc(db_isrc);
                        if !db_isrc.is_empty() && db_isrc != req_isrc {
                            continue;
                        }
                    }
                    if is_fuzzy_track_match(safe_title, identity.duration_ms, &cand_title, cand_dur)
                    {
                        if let Some(valid_isrc) = requested_isrc.as_deref() {
                            let _ = crate::db::write_or_log(
                                "find_or_create_track_with_identity",
                                sqlx::query(
                                    "UPDATE tracks SET isrc = COALESCE(isrc, ?) WHERE id = ?",
                                )
                                .bind(valid_isrc)
                                .bind(cand_id)
                                .execute(db),
                            )
                            .await;
                        }
                        return Ok(TrackMatch {
                            track_id: cand_id,
                            is_new: false,
                        });
                    }
                }
            }
        } else if let Some(ref artist_name) = identity.artist {
            // Step 2.5b: Search by primary artist if album_id is None
            if !artist_name.trim().is_empty() {
                if let Ok(candidates) = sqlx::query_as::<
                    _,
                    (
                        i64,
                        String,
                        Option<i64>,
                        Option<i32>,
                        Option<String>,
                        Option<i64>,
                    ),
                >(
                    r#"
                    SELECT t.id, t.title, t.duration_ms, t.explicit, t.isrc, t.album_id
                    FROM tracks t
                    JOIN track_artists ta ON ta.track_id = t.id
                    JOIN artists a ON a.id = ta.artist_id
                    WHERE LOWER(TRIM(a.name)) = LOWER(TRIM(?))
                      AND ta.role = 'primary'
                    "#,
                )
                .bind(artist_name.trim())
                .fetch_all(db)
                .await
                {
                    for (cand_id, cand_title, cand_dur, cand_exp, cand_isrc, cand_alb) in candidates
                    {
                        if !is_explicit_compatible(identity.explicit, cand_exp) {
                            continue;
                        }
                        if let (Some(req_isrc), Some(db_isrc)) =
                            (requested_isrc.as_deref(), cand_isrc.as_deref())
                        {
                            let db_isrc = normalize_isrc(db_isrc);
                            if !db_isrc.is_empty() && db_isrc != req_isrc {
                                continue;
                            }
                        }
                        if identity.duration_ms.is_some()
                            && cand_dur.is_some()
                            && is_fuzzy_track_match(
                                safe_title,
                                identity.duration_ms,
                                &cand_title,
                                cand_dur,
                            )
                        {
                            if let Some(valid_isrc) = requested_isrc.as_deref() {
                                let _ = crate::db::write_or_log(
                                    "find_or_create_track_with_identity",
                                    sqlx::query(
                                        "UPDATE tracks SET isrc = COALESCE(isrc, ?) WHERE id = ?",
                                    )
                                    .bind(valid_isrc)
                                    .bind(cand_id)
                                    .execute(db),
                                )
                                .await;
                            }
                            if let Some(cand_alb_id) = cand_alb {
                                let _ = crate::db::write_or_log("find_or_create_track_with_identity", sqlx::query("UPDATE tracks SET album_id = COALESCE(album_id, ?) WHERE id = ?")
                                    .bind(cand_alb_id)
                                    .bind(cand_id)
                                    .execute(db)
                                    )
                                    .await;
                            }
                            return Ok(TrackMatch {
                                track_id: cand_id,
                                is_new: false,
                            });
                        }
                    }
                }
            }
        }
    }

    // Step 3: Create new canonical track
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc, explicit, track_number, disc_number) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(safe_title)
    .bind(album_id)
    .bind(identity.duration_ms)
    .bind(requested_isrc.as_deref())
    .bind(identity.explicit.unwrap_or(false))
    .bind(identity.track_number.unwrap_or(1))
    .bind(identity.disc_number.unwrap_or(1))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to insert canonical track: {}", e))?;

    if is_placeholder {
        tracing::warn!(
            "Created track {} with placeholder title '{}' - pending enrichment",
            track_id,
            safe_title
        );
    }

    Ok(TrackMatch {
        track_id,
        is_new: true,
    })
}

fn normalize_metadata_text(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect()
}

/// Select the first candidate matching target metadata (title and artist).
///
/// Normalizes text by lowercasing and keeping only alphanumeric and whitespace
/// characters without collapsing repeated spaces.
pub fn select_best_metadata_match<T, I, F>(
    results: I,
    title: &str,
    artist: &str,
    fields: F,
) -> Option<T>
where
    I: IntoIterator<Item = T>,
    F: Fn(&T) -> (&str, &str),
{
    let target_title = normalize_metadata_text(title);
    let target_artist = normalize_metadata_text(artist);

    results.into_iter().find(|r| {
        let (raw_title, raw_artist) = fields(r);
        let r_title = normalize_metadata_text(raw_title);
        let r_artist = normalize_metadata_text(raw_artist);
        r_title.contains(&target_title)
            || target_title.contains(&r_title)
            || (r_artist.contains(&target_artist) && !r_title.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::{normalize_metadata_text, select_best_metadata_match};

    fn pick(items: Vec<(u8, &str, &str)>, title: &str, artist: &str) -> Option<u8> {
        select_best_metadata_match(items, title, artist, |c| (c.1, c.2)).map(|c| c.0)
    }

    #[test]
    fn normalize_lowercases_filters_punctuation_and_preserves_spaces() {
        assert_eq!(normalize_metadata_text("Hello,  World!"), "hello  world");
        assert_eq!(normalize_metadata_text("A - B (Live)"), "a  b live");
        assert_eq!(normalize_metadata_text("Café 123"), "café 123");
    }

    #[test]
    fn matches_all_three_predicate_branches() {
        let b1 = vec![(1, "Bohemian Rhapsody (Live!)", "Other")];
        assert_eq!(pick(b1, "Bohemian Rhapsody", "Queen"), Some(1));

        let b2 = vec![(2, "Dreams", "Other")];
        assert_eq!(pick(b2, "Dreams (Remaster)", "Fleetwood Mac"), Some(2));

        let b3 = vec![(3, "Other Song", "Daft Punk feat. Pharrell")];
        assert_eq!(pick(b3, "Get Lucky", "Daft Punk"), Some(3));
    }

    #[test]
    fn preserves_whitespace_precedence_and_no_match() {
        assert_eq!(pick(vec![(1, "A  B", "Other")], "A B", "Queen"), None);

        let items = vec![
            (1, "No Match", "Nobody"),
            (2, "Hit (Live)", "Someone"),
            (3, "Hit", "Target"),
        ];
        assert_eq!(pick(items, "Hit", "Target"), Some(2));
        assert_eq!(pick(Vec::new(), "Any", "Any"), None);
    }
}
