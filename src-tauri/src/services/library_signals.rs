//! Señales de calidad de biblioteca (#527 letras basura, #529 etiquetas, #532
//! explícito sin marca) y familias de género (#528). Reglas locales
//! (`syncify_core_domain::library_signals`): listar no escribe nada en el
//! catálogo y solo una persona acepta o descarta.

use std::collections::{HashMap, HashSet};

use crate::services::decision_log::{self, DecisionModel, RejectionCounts};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use syncify_core_domain::library_signals::{
    analyze_lyrics, tag_issues, title_declares_explicit, RULES_VERSION,
};
use syncify_metadata_domain::genre::{genre_family, GENRE_TAXONOMY_VERSION};

/// Cuántas señales viajan a la interfaz; el total se cuenta entero.
const LIST_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibrarySignal {
    pub track_id: i64,
    pub code: String,
    /// Lo que se vio; vuelve en la decisión y detecta si cambió.
    pub evidence: String,
    pub title: String,
    pub artist: String,
    /// Título propuesto, cuando aceptar no pierde nada.
    pub proposed_title: Option<String>,
    pub can_accept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibrarySignals {
    pub total: usize,
    pub signals: Vec<LibrarySignal>,
}

fn fingerprint(content: &str) -> String {
    Sha256::digest(content.as_bytes())
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn db(e: sqlx::Error) -> String {
    format!("Database error: {e}")
}

/// Recalcula la familia solo donde falta, cambió el género o la taxonomía.
/// Nunca toca `genre`.
pub async fn refresh_genre_families(pool: &SqlitePool) -> Result<u64, String> {
    let rows: Vec<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT DISTINCT genre, genre_family, genre_taxonomy_version FROM tracks
         WHERE genre IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(db)?;
    let mut stale: HashMap<String, Option<&'static str>> = HashMap::new();
    for (genre, family, version) in rows {
        let wanted = genre_family(&genre);
        if family.as_deref() != wanted || version != Some(GENRE_TAXONOMY_VERSION) {
            stale.insert(genre, wanted);
        }
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
    let mut changed = 0;
    for (genre, family) in stale {
        changed += sqlx::query(
            "UPDATE tracks SET genre_family = ?1, genre_taxonomy_version = ?2 WHERE genre = ?3",
        )
        .bind(family)
        .bind(GENRE_TAXONOMY_VERSION)
        .bind(genre)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    }
    tx.commit().await.map_err(db)?;
    Ok(changed)
}

/// Señales sin decidir, de toda la biblioteca o solo de `only`.
async fn scan(pool: &SqlitePool, only: Option<i64>) -> Result<Vec<LibrarySignal>, String> {
    let (decided_rows, credits, tracks, lyrics): (
        Vec<(i64, String, String)>,
        Vec<(i64, String)>,
        Vec<(i64, String, i64)>,
        Vec<(i64, String)>,
    ) = if let Some(track_id) = only {
        let decided_rows = sqlx::query_as(
            "SELECT track_id, code, evidence FROM library_signal_decisions WHERE track_id = ?1",
        )
        .bind(track_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;

        let credits = sqlx::query_as(
            "SELECT ta.track_id, a.name FROM track_artists ta
             JOIN artists a ON a.id = ta.artist_id
             WHERE ta.track_id = ?1
             ORDER BY ta.track_id, ta.role = 'primary' DESC, ta.rowid",
        )
        .bind(track_id)
        .fetch_all(pool)
        .await
        .map_err(db)?;

        let tracks =
            sqlx::query_as("SELECT id, title, COALESCE(explicit, 0) FROM tracks WHERE id = ?1")
                .bind(track_id)
                .fetch_all(pool)
                .await
                .map_err(db)?;

        let lyrics = sqlx::query_as("SELECT track_id, content FROM lyrics WHERE track_id = ?1")
            .bind(track_id)
            .fetch_all(pool)
            .await
            .map_err(db)?;

        (decided_rows, credits, tracks, lyrics)
    } else {
        let decided_rows =
            sqlx::query_as("SELECT track_id, code, evidence FROM library_signal_decisions")
                .fetch_all(pool)
                .await
                .map_err(db)?;

        let credits = sqlx::query_as(
            "SELECT ta.track_id, a.name FROM track_artists ta
             JOIN artists a ON a.id = ta.artist_id
             ORDER BY ta.track_id, ta.role = 'primary' DESC, ta.rowid",
        )
        .fetch_all(pool)
        .await
        .map_err(db)?;

        let tracks =
            sqlx::query_as("SELECT id, title, COALESCE(explicit, 0) FROM tracks ORDER BY id")
                .fetch_all(pool)
                .await
                .map_err(db)?;

        let lyrics =
            sqlx::query_as("SELECT track_id, content FROM lyrics WHERE track_id IS NOT NULL")
                .fetch_all(pool)
                .await
                .map_err(db)?;

        (decided_rows, credits, tracks, lyrics)
    };

    tokio::task::spawn_blocking(move || {
        let decided: HashSet<(i64, String, String)> = decided_rows.into_iter().collect();

        // Un artista por fila: un nombre puede llevar comas.
        let mut artists: HashMap<i64, Vec<String>> = HashMap::new();
        for (track_id, name) in credits {
            artists.entry(track_id).or_default().push(name);
        }

        let mut lyrics_by_track: HashMap<i64, Vec<String>> = HashMap::new();
        for (track_id, content) in lyrics {
            lyrics_by_track.entry(track_id).or_default().push(content);
        }

        let mut signals = Vec::new();
        for (track_id, title, explicit) in tracks {
            let credited: Vec<&str> = artists
                .get(&track_id)
                .map(|a| a.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let mut seen = HashSet::new();
            let mut push = |code: &str, evidence: String, proposed: Option<String>, can_accept| {
                if !seen.insert(code.to_string())
                    || decided.contains(&(track_id, code.to_string(), evidence.clone()))
                {
                    return;
                }
                signals.push(LibrarySignal {
                    track_id,
                    code: code.to_string(),
                    evidence,
                    title: title.clone(),
                    artist: credited.join(", "),
                    proposed_title: proposed,
                    can_accept,
                });
            };
            for issue in tag_issues(&title, &credited) {
                let can_accept = issue.proposed_title.is_some();
                push(issue.code, title.clone(), issue.proposed_title, can_accept);
            }
            for content in lyrics_by_track.get(&track_id).into_iter().flatten() {
                let analysis = analyze_lyrics(content, &title, explicit == 0);
                if analysis.issues.is_empty() && !analysis.has_explicit_word {
                    continue;
                }
                let evidence = fingerprint(content);
                for code in analysis.issues {
                    push(code, evidence.clone(), None, false);
                }
                if analysis.has_explicit_word {
                    push("explicit_unflagged", evidence, None, true);
                }
            }
        }
        signals
    })
    .await
    .map_err(|e| format!("Signal scan task failed: {e}"))
}

pub async fn list_signals(
    pool: &SqlitePool,
    track_id: Option<i64>,
) -> Result<LibrarySignals, String> {
    let mut signals = scan(pool, track_id).await?;
    let total = signals.len();
    if track_id.is_none() {
        sample_unflagged(pool, &signals).await.map_err(db)?;
    }
    let model = RejectionCounts::learn(pool).await.map_err(db)?;
    order(&mut signals, &model);
    if track_id.is_none() {
        signals.truncate(LIST_LIMIT);
    }
    Ok(LibrarySignals { total, signals })
}

/// Lo que casi siempre se descarta va al final; nada se oculta.
fn order(signals: &mut [LibrarySignal], model: &dyn DecisionModel) {
    signals.sort_by_key(|s| model.usually_rejected(&s.code));
}

/// Cuántas pistas sin señal se guardan como muestra: sin ellas no se puede
/// saber lo que a las reglas se les escapa.
const UNFLAGGED_SAMPLE: i64 = 200;

async fn sample_unflagged(pool: &SqlitePool, flagged: &[LibrarySignal]) -> Result<(), sqlx::Error> {
    let have: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM decision_log WHERE family = 'unflagged'")
            .fetch_one(pool)
            .await?;
    if have >= UNFLAGGED_SAMPLE {
        return Ok(());
    }
    let flagged: HashSet<i64> = flagged.iter().map(|s| s.track_id).collect();
    // Orden pseudoaleatorio y repetible: repartido por toda la biblioteca.
    let tracks: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, title FROM tracks
         WHERE id NOT IN (SELECT subject_id FROM decision_log
                          WHERE family = 'unflagged' AND subject_id IS NOT NULL)
         ORDER BY (id * 2654435761) % 4294967296 LIMIT ?",
    )
    .bind(UNFLAGGED_SAMPLE * 2)
    .fetch_all(pool)
    .await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut left = UNFLAGGED_SAMPLE - have;
    for (track_id, title) in tracks {
        if left == 0 {
            break;
        }
        if flagged.contains(&track_id) {
            continue;
        }
        sqlx::query(
            "INSERT INTO decision_log (family, subject_id, shown, rules_version)
             VALUES ('unflagged', ?, json_object('title', ?), ?)",
        )
        .bind(track_id)
        .bind(title)
        .bind(RULES_VERSION)
        .execute(&mut *tx)
        .await?;
        left -= 1;
    }
    tx.commit().await
}

/// Aplica la decisión de una persona. Aceptar cambia solo lo que la señal
/// propone, y solo si la pista sigue como estaba al mostrarla.
pub async fn resolve_signal(
    pool: &SqlitePool,
    track_id: i64,
    code: &str,
    evidence: &str,
    accept: bool,
) -> Result<(), String> {
    let signal = scan(pool, Some(track_id))
        .await?
        .into_iter()
        .find(|s| s.track_id == track_id && s.code == code && s.evidence == evidence)
        .ok_or_else(|| "This signal no longer applies. Refresh the list.".to_string())?;
    if accept && !signal.can_accept {
        return Err("This signal has nothing to apply; it can only be dismissed.".to_string());
    }

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
    if accept {
        if let Some(proposed) = &signal.proposed_title {
            let changed = sqlx::query(
                "UPDATE tracks SET title = ?1,
                    display_title = CASE WHEN display_title = ?3 THEN NULL ELSE display_title END
                 WHERE id = ?2 AND title = ?3",
            )
            .bind(proposed)
            .bind(track_id)
            .bind(&signal.title)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if changed != 1 {
                return Err("The track changed. Refresh the list.".to_string());
            }
            // El dato no se pierde al quitar «(Explicit)» del título.
            if signal.code == "qualifier_in_title" && title_declares_explicit(&signal.title) {
                sqlx::query("UPDATE tracks SET explicit = 1 WHERE id = ?")
                    .bind(track_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
            }
        } else {
            sqlx::query("UPDATE tracks SET explicit = 1 WHERE id = ?")
                .bind(track_id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
    }
    sqlx::query(
        "INSERT OR REPLACE INTO library_signal_decisions (track_id, code, evidence, decision)
         VALUES (?, ?, ?, ?)",
    )
    .bind(track_id)
    .bind(code)
    .bind(evidence)
    .bind(if accept { "accepted" } else { "dismissed" })
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    decision_log::record(
        &mut tx,
        &format!("signal:{code}"),
        track_id,
        if accept { "accepted" } else { "dismissed" },
        &serde_json::json!({
            "title": signal.title,
            "artist": signal.artist,
            "proposed_title": signal.proposed_title,
            "evidence": signal.evidence,
        }),
        Some(RULES_VERSION),
    )
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");
        pool
    }

    async fn track(pool: &SqlitePool, title: &str, genre: Option<&str>) -> i64 {
        let id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, genre) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(genre)
                .fetch_one(pool)
                .await
                .expect("track");
        let artist: i64 = sqlx::query_scalar(
            "INSERT INTO artists (name) VALUES ('Queen')
             ON CONFLICT(name) DO UPDATE SET name = name RETURNING id",
        )
        .fetch_one(pool)
        .await
        .expect("artist");
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(id)
        .bind(artist)
        .execute(pool)
        .await
        .expect("credit");
        id
    }

    async fn title_of(pool: &SqlitePool, id: i64) -> String {
        sqlx::query_scalar("SELECT title FROM tracks WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("title")
    }

    #[tokio::test]
    async fn listing_writes_nothing_and_accepting_applies_one_proposal() {
        let pool = pool().await;
        let id = track(&pool, "Bohemian Rhapsody - 2011 Remaster", None).await;
        let listed = list_signals(&pool, None).await.expect("list");
        assert_eq!(listed.total, 1);
        assert_eq!(
            title_of(&pool, id).await,
            "Bohemian Rhapsody - 2011 Remaster"
        );

        let s = &listed.signals[0];
        resolve_signal(&pool, id, &s.code, &s.evidence, true)
            .await
            .expect("accept");
        assert_eq!(title_of(&pool, id).await, "Bohemian Rhapsody");
        assert_eq!(list_signals(&pool, None).await.expect("list").total, 0);
    }

    #[tokio::test]
    async fn a_dismissed_signal_stays_dismissed_until_the_evidence_changes() {
        let pool = pool().await;
        let id = track(&pool, "DON'T STOP ME", None).await;
        let s = list_signals(&pool, None).await.expect("list").signals[0].clone();
        resolve_signal(&pool, id, &s.code, &s.evidence, false)
            .await
            .expect("dismiss");
        assert_eq!(list_signals(&pool, None).await.expect("list").total, 0);
        assert_eq!(title_of(&pool, id).await, "DON'T STOP ME");

        sqlx::query("UPDATE tracks SET title = 'KEEP ME ALIVE' WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .expect("rename");
        assert_eq!(list_signals(&pool, None).await.expect("list").total, 1);
    }

    #[tokio::test]
    async fn accepting_an_explicit_qualifier_keeps_the_flag() {
        let pool = pool().await;
        let id = track(&pool, "Song (Explicit)", None).await;
        let s = list_signals(&pool, None).await.expect("list").signals[0].clone();
        resolve_signal(&pool, id, &s.code, &s.evidence, true)
            .await
            .expect("accept");
        let row: (String, i64) = sqlx::query_as("SELECT title, explicit FROM tracks WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("row");
        assert_eq!(row, ("Song".to_string(), 1));
    }

    #[tokio::test]
    async fn explicit_lyrics_are_proposed_and_junk_lyrics_can_only_be_dismissed() {
        let pool = pool().await;
        let id = track(&pool, "Song", None).await;
        sqlx::query("INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', ?)")
            .bind(id)
            .bind("What the fuck\nVisit www.example.com")
            .execute(&pool)
            .await
            .expect("lyrics");
        let signals = list_signals(&pool, None).await.expect("list").signals;
        let filler = signals
            .iter()
            .find(|s| s.code == "lyrics_filler")
            .expect("filler");
        assert!(
            resolve_signal(&pool, id, &filler.code, &filler.evidence, true)
                .await
                .is_err()
        );
        let explicit = signals
            .iter()
            .find(|s| s.code == "explicit_unflagged")
            .expect("explicit");
        resolve_signal(&pool, id, &explicit.code, &explicit.evidence, true)
            .await
            .expect("accept");
        let flag: i64 = sqlx::query_scalar("SELECT explicit FROM tracks WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("flag");
        assert_eq!(flag, 1);
    }

    #[tokio::test]
    async fn the_genre_family_is_stored_next_to_the_provider_genre() {
        let pool = pool().await;
        let id = track(&pool, "Song", Some("Indie Rock")).await;
        refresh_genre_families(&pool).await.expect("refresh");
        let row: (String, Option<String>) =
            sqlx::query_as("SELECT genre, genre_family FROM tracks WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .expect("row");
        assert_eq!(row, ("Indie Rock".to_string(), Some("Rock".to_string())));
        assert_eq!(refresh_genre_families(&pool).await.expect("again"), 0);
    }

    #[tokio::test]
    async fn a_decision_is_logged_with_what_was_shown_and_can_be_cleared() {
        let pool = pool().await;
        let id = track(&pool, "DON'T STOP ME", None).await;
        track(&pool, "Plain Song", None).await;
        let s = list_signals(&pool, None).await.expect("list").signals[0].clone();
        resolve_signal(&pool, id, &s.code, &s.evidence, false)
            .await
            .expect("dismiss");
        let row: (String, String, i64) = sqlx::query_as(
            "SELECT decision, json_extract(shown, '$.title'), rules_version
             FROM decision_log WHERE family = 'signal:all_caps_title'",
        )
        .fetch_one(&pool)
        .await
        .expect("logged");
        assert_eq!(
            row,
            ("dismissed".into(), "DON'T STOP ME".into(), RULES_VERSION)
        );
        let samples: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_log WHERE family = 'unflagged'")
                .fetch_one(&pool)
                .await
                .expect("samples");
        assert_eq!(samples, 1, "only the track without signals");

        decision_log::clear(&pool).await.expect("clear");
        assert_eq!(
            list_signals(&pool, None).await.expect("list").total,
            0,
            "still dismissed"
        );
    }

    #[tokio::test]
    async fn what_is_always_dismissed_goes_last() {
        let pool = pool().await;
        for _ in 0..10 {
            sqlx::query(
                "INSERT INTO decision_log (family, decision, shown)
                 VALUES ('signal:all_caps_title', 'dismissed', '{}')",
            )
            .execute(&pool)
            .await
            .expect("history");
        }
        track(&pool, "DON'T STOP ME", None).await;
        track(&pool, "Song - 2011 Remaster", None).await;
        let codes: Vec<String> = list_signals(&pool, None)
            .await
            .expect("list")
            .signals
            .into_iter()
            .map(|s| s.code)
            .collect();
        assert_eq!(codes, ["qualifier_in_title", "all_caps_title"]);
    }

    #[tokio::test]
    async fn single_track_scan_matches_full_scan_for_multi_signal_and_title_accepts() {
        let pool = pool().await;
        let target_id = track(&pool, "DON'T STOP ME (EXPLICIT)", None).await;
        let _other_id = track(&pool, "Other Track - 2011 Remaster", None).await;
        let _clean_id = track(&pool, "Clean Song", None).await;
        sqlx::query("INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', ?)")
            .bind(target_id)
            .bind("What the fuck\nVisit www.example.com")
            .execute(&pool)
            .await
            .expect("lyrics");

        let single_before = scan(&pool, Some(target_id)).await.expect("single scan");
        let full_before: Vec<LibrarySignal> = scan(&pool, None)
            .await
            .expect("full scan")
            .into_iter()
            .filter(|s| s.track_id == target_id)
            .collect();
        assert_eq!(single_before, full_before);
        assert!(single_before.iter().any(|s| s.code == "qualifier_in_title"));
        assert!(single_before.iter().any(|s| s.code == "all_caps_title"));
        assert!(single_before.iter().any(|s| s.code == "lyrics_filler"));
        assert!(single_before.iter().any(|s| s.code == "explicit_unflagged"));

        // Single-track list_signals skips unflagged sampling.
        let scoped_list = list_signals(&pool, Some(target_id))
            .await
            .expect("scoped list");
        assert_eq!(scoped_list.total, single_before.len());
        let unflagged_samples: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_log WHERE family = 'unflagged'")
                .fetch_one(&pool)
                .await
                .expect("samples");
        assert_eq!(unflagged_samples, 0);

        // Accepting qualifier_in_title updates the title and sets explicit = 1,
        // which updates all_caps_title evidence and resolves explicit_unflagged.
        let qualifier = single_before
            .iter()
            .find(|s| s.code == "qualifier_in_title")
            .expect("qualifier");
        resolve_signal(&pool, target_id, &qualifier.code, &qualifier.evidence, true)
            .await
            .expect("accept qualifier");

        let single_after = scan(&pool, Some(target_id)).await.expect("single after");
        let full_after: Vec<LibrarySignal> = scan(&pool, None)
            .await
            .expect("full after")
            .into_iter()
            .filter(|s| s.track_id == target_id)
            .collect();
        assert_eq!(single_after, full_after);
        assert!(!single_after.iter().any(|s| s.code == "qualifier_in_title"));
        assert!(!single_after.iter().any(|s| s.code == "explicit_unflagged"));
        let updated_caps = single_after
            .iter()
            .find(|s| s.code == "all_caps_title")
            .expect("updated caps");
        assert_eq!(updated_caps.title, "DON'T STOP ME");
        assert_eq!(updated_caps.evidence, "DON'T STOP ME");
    }

    #[tokio::test]
    async fn a_resolved_review_queue_is_logged_by_its_trigger() {
        let pool = pool().await;
        let id = track(&pool, "Song", None).await;
        sqlx::query(
            "INSERT INTO metadata_reviews
                 (track_id, field, service_id, service_track_id, local_value, provider_value)
             SELECT ?, 'year', id, 'x', '1999', '2001' FROM services LIMIT 1",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("review");
        sqlx::query(
            "UPDATE metadata_reviews SET status = 'resolved_local', resolved_value = local_value,
             resolved_at = CURRENT_TIMESTAMP",
        )
        .execute(&pool)
        .await
        .expect("resolve");
        let row: (String, String) = sqlx::query_as(
            "SELECT decision, json_extract(shown, '$.provider') FROM decision_log
             WHERE family = 'metadata'",
        )
        .fetch_one(&pool)
        .await
        .expect("logged");
        assert_eq!(row, ("resolved_local".into(), "2001".into()));
    }
}
