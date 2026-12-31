//! Álbumes guardados y artistas seguidos por cuenta — #887.
//!
//! La migración por cuenta (`commands::migration::fetch_migration_source_albums`
//! y `fetch_migration_source_artists`) lee las filas de `favorites` (0045) de
//! tipo `album` y `artist`, con el id del propio proveedor en
//! `service_item_id`. Hasta #887 solo las escribían `sync_favorites` (modal de
//! descargas) y el push de un favorito: el sync normal marcaba
//! `albums.is_favorite` / `artists.is_favorite`, que son globales y no dicen de
//! qué cuenta vienen, y la migración de álbumes y artistas salía con 0 ítems.
//!
//! Los brazos del sync llaman aquí por cada álbum guardado y cada artista
//! seguido que devuelve el proveedor. La escritura es idempotente por
//! (cuenta, tipo, ítem del proveedor) —el índice único de 0045— y solo
//! completa datos: `favorited_at` se fija la primera vez y un campo opcional
//! ausente no borra el que ya había.

use sqlx::SqlitePool;

/// Un álbum guardado tal como lo da el proveedor.
#[derive(Debug, Clone, Copy)]
pub struct FavoriteAlbum<'a> {
    /// Id del álbum en el proveedor (no el id local de `albums`).
    pub provider_album_id: &'a str,
    pub title: &'a str,
    pub artist_name: Option<&'a str>,
    pub upc: Option<&'a str>,
    pub image_url: Option<&'a str>,
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// Registra un álbum guardado de la cuenta. Devuelve `false` sin escribir
/// cuando el proveedor no dio id: sin él la migración no puede buscarlo.
pub async fn record_favorite_album(
    db: &SqlitePool,
    account_id: i64,
    service_id: i64,
    album: FavoriteAlbum<'_>,
) -> Result<bool, sqlx::Error> {
    let Some(provider_album_id) = non_blank(Some(album.provider_album_id)) else {
        return Ok(false);
    };
    let title = album.title.trim();
    sqlx::query(
        r#"
        INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, artist_name, album_name, upc, image_url, favorited_at)
        VALUES (?, ?, 'album', ?, ?, ?, ?, ?, ?, datetime('now'))
        ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
            service_id = excluded.service_id,
            title = excluded.title,
            album_name = excluded.album_name,
            artist_name = COALESCE(excluded.artist_name, favorites.artist_name),
            upc = COALESCE(excluded.upc, favorites.upc),
            image_url = COALESCE(excluded.image_url, favorites.image_url)
        "#,
    )
    .bind(account_id)
    .bind(service_id)
    .bind(provider_album_id)
    .bind(title)
    .bind(non_blank(album.artist_name))
    .bind(title)
    .bind(non_blank(album.upc))
    .bind(non_blank(album.image_url))
    .execute(db)
    .await?;
    Ok(true)
}

/// Registra un artista seguido de la cuenta dentro de una conexión o
/// transacción abierta.
pub async fn record_favorite_artist_conn(
    conn: &mut sqlx::SqliteConnection,
    account_id: i64,
    service_id: i64,
    provider_artist_id: &str,
    name: &str,
) -> Result<bool, sqlx::Error> {
    let Some(provider_artist_id) = non_blank(Some(provider_artist_id)) else {
        return Ok(false);
    };
    let name = name.trim();
    sqlx::query(
        r#"
        INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, artist_name, favorited_at)
        VALUES (?, ?, 'artist', ?, ?, ?, datetime('now'))
        ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
            service_id = excluded.service_id,
            title = excluded.title,
            artist_name = excluded.artist_name
        "#,
    )
    .bind(account_id)
    .bind(service_id)
    .bind(provider_artist_id)
    .bind(name)
    .bind(name)
    .execute(&mut *conn)
    .await?;
    Ok(true)
}

/// Registra un artista seguido de la cuenta; el nombre va en `title`, que es
/// lo que lee la migración. Devuelve `false` sin escribir cuando el proveedor
/// no dio id.
pub async fn record_favorite_artist(
    db: &SqlitePool,
    account_id: i64,
    service_id: i64,
    provider_artist_id: &str,
    name: &str,
) -> Result<bool, sqlx::Error> {
    let mut conn = db.acquire().await?;
    record_favorite_artist_conn(&mut conn, account_id, service_id, provider_artist_id, name).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::migration::{
        fetch_migration_source_albums, fetch_migration_source_artists,
    };

    async fn fixture(service: &str) -> (SqlitePool, i64, i64) {
        let pool = crate::db::test_migrated_memory_pool().await;
        let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
            .bind(service)
            .fetch_one(&pool)
            .await
            .expect("servicio sembrado por las migraciones");
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name) VALUES (?, 'fixture') RETURNING id",
        )
        .bind(service_id)
        .fetch_one(&pool)
        .await
        .expect("cuenta de prueba");
        (pool, service_id, account_id)
    }

    fn album<'a>(id: &'a str, title: &'a str) -> FavoriteAlbum<'a> {
        FavoriteAlbum {
            provider_album_id: id,
            title,
            artist_name: Some("Artist"),
            upc: None,
            image_url: None,
        }
    }

    #[tokio::test]
    async fn favorite_album_reaches_the_per_account_migration_read() {
        let (pool, service_id, account_id) = fixture("tidal").await;
        assert!(
            record_favorite_album(&pool, account_id, service_id, album("1001", "Blue"))
                .await
                .unwrap()
        );

        let albums = fetch_migration_source_albums(&pool, "tidal", Some(account_id))
            .await
            .unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].external_id, "1001");
        assert_eq!(albums[0].title, "Blue");
        assert_eq!(albums[0].artist, "Artist");
    }

    #[tokio::test]
    async fn favorite_artist_reaches_the_per_account_migration_read() {
        let (pool, service_id, account_id) = fixture("spotify").await;
        assert!(
            record_favorite_artist(&pool, account_id, service_id, "sp-art-1", " Björk ")
                .await
                .unwrap()
        );

        let artists = fetch_migration_source_artists(&pool, "spotify", Some(account_id))
            .await
            .unwrap();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].external_id, "sp-art-1");
        assert_eq!(artists[0].name, "Björk");
    }

    #[tokio::test]
    async fn repeated_sync_keeps_one_row_and_never_erases_known_fields() {
        let (pool, service_id, account_id) = fixture("qobuz").await;
        let first = FavoriteAlbum {
            upc: Some("0602"),
            image_url: Some("https://img/1.jpg"),
            ..album("q-1", "Old title")
        };
        record_favorite_album(&pool, account_id, service_id, first)
            .await
            .unwrap();
        let favorited_at: String = sqlx::query_scalar(
            "SELECT favorited_at FROM favorites WHERE item_type = 'album' AND service_item_id = 'q-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        let second = FavoriteAlbum {
            artist_name: None,
            ..album("q-1", "New title")
        };
        record_favorite_album(&pool, account_id, service_id, second)
            .await
            .unwrap();

        let rows: Vec<(
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
        )> = sqlx::query_as(
            "SELECT title, artist_name, upc, image_url, favorited_at FROM favorites \
                 WHERE account_id = ? AND item_type = 'album'",
        )
        .bind(account_id)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            rows,
            vec![(
                "New title".to_string(),
                Some("Artist".to_string()),
                Some("0602".to_string()),
                Some("https://img/1.jpg".to_string()),
                favorited_at,
            )]
        );
    }

    #[tokio::test]
    async fn blank_provider_id_writes_nothing() {
        let (pool, service_id, account_id) = fixture("deezer").await;
        assert!(
            !record_favorite_album(&pool, account_id, service_id, album("  ", "No id"))
                .await
                .unwrap()
        );
        assert!(
            !record_favorite_artist(&pool, account_id, service_id, "", "No id")
                .await
                .unwrap()
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorites")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
