//! Señales de calidad de biblioteca (#527 letras basura, #529 etiquetas, #532
//! explícito sin marca) y familias de género (#528). Reglas locales
//! (`syncify_core_domain::library_signals`): listar no escribe nada en el
//! catálogo y solo una persona acepta o descarta.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use syncify_core_domain::library_signals::{
    explicit_word_count, lyrics_issues, tag_issues, title_declares_explicit,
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

/// Todas las señales sin decidir.
async fn scan(pool: &SqlitePool) -> Result<Vec<LibrarySignal>, String> {
    let decided: HashSet<(i64, String, String)> =
        sqlx::query_as("SELECT track_id, code, evidence FROM library_signal_decisions")
            .fetch_all(pool)
            .await
            .map_err(db)?
            .into_iter()
            .collect();

    // Un artista por fila: un nombre puede llevar comas.
    let mut artists: HashMap<i64, Vec<String>> = HashMap::new();
    let credits: Vec<(i64, String)> = sqlx::query_as(
        "SELECT ta.track_id, a.name FROM track_artists ta
         JOIN artists a ON a.id = ta.artist_id
         ORDER BY ta.track_id, ta.role = 'primary' DESC, ta.rowid",
    )
    .fetch_all(pool)
    .await
    .map_err(db)?;
    for (track_id, name) in credits {
        artists.entry(track_id).or_default().push(name);
    }

    let tracks: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, title, COALESCE(explicit, 0) FROM tracks ORDER BY id")
            .fetch_all(pool)
            .await
            .map_err(db)?;
    let lyrics: Vec<(i64, String)> =
        sqlx::query_as("SELECT track_id, content FROM lyrics WHERE track_id IS NOT NULL")
            .fetch_all(pool)
            .await
            .map_err(db)?;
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
            for code in lyrics_issues(content, &title) {
                push(code, fingerprint(content), None, false);
            }
            if explicit == 0 && explicit_word_count(content) > 0 {
                push("explicit_unflagged", fingerprint(content), None, true);
            }
        }
    }
    Ok(signals)
}

pub async fn list_signals(pool: &SqlitePool) -> Result<LibrarySignals, String> {
    let mut signals = scan(pool).await?;
    let total = signals.len();
    signals.truncate(LIST_LIMIT);
    Ok(LibrarySignals { total, signals })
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
    let signal = scan(pool)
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
        let listed = list_signals(&pool).await.expect("list");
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
        assert_eq!(list_signals(&pool).await.expect("list").total, 0);
    }

    #[tokio::test]
    async fn a_dismissed_signal_stays_dismissed_until_the_evidence_changes() {
        let pool = pool().await;
        let id = track(&pool, "DON'T STOP ME", None).await;
        let s = list_signals(&pool).await.expect("list").signals[0].clone();
        resolve_signal(&pool, id, &s.code, &s.evidence, false)
            .await
            .expect("dismiss");
        assert_eq!(list_signals(&pool).await.expect("list").total, 0);
        assert_eq!(title_of(&pool, id).await, "DON'T STOP ME");

        sqlx::query("UPDATE tracks SET title = 'KEEP ME ALIVE' WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .expect("rename");
        assert_eq!(list_signals(&pool).await.expect("list").total, 1);
    }

    #[tokio::test]
    async fn accepting_an_explicit_qualifier_keeps_the_flag() {
        let pool = pool().await;
        let id = track(&pool, "Song (Explicit)", None).await;
        let s = list_signals(&pool).await.expect("list").signals[0].clone();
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
        let signals = list_signals(&pool).await.expect("list").signals;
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
}
