//! Álbumes y artistas repetidos (#815, #816) y las reparaciones de la
//! migración 0151 (#816, #817) contra el esquema real: todas las migraciones
//! sobre `:memory:` y, para el upgrade, el migrador truncado en 0150 con la
//! biblioteca ya duplicada antes de aplicar 0151.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    run_migrations(&pool, max_version).await;
    pool
}

async fn run_migrations(pool: &Pool<Sqlite>, max_version: Option<i64>) {
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(pool).await.expect("migraciones reales");
}

async fn artist(pool: &Pool<Sqlite>, name: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("artista")
}

async fn album(pool: &Pool<Sqlite>, title: &str, artist_id: i64, total: Option<i64>) -> i64 {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, total_tracks, release_date) VALUES (?, ?, '2018-10-05') RETURNING id",
    )
    .bind(title)
    .bind(total)
    .fetch_one(pool)
    .await
    .expect("álbum");
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("album_artists");
    id
}

async fn set(pool: &Pool<Sqlite>, sql: &str, value: &str, id: i64) {
    sqlx::query(sql)
        .bind(value)
        .bind(id)
        .execute(pool)
        .await
        .expect("set");
}

async fn favorite_album(pool: &Pool<Sqlite>, id: i64) {
    sqlx::query("UPDATE albums SET is_favorite = 1, favorite_at = '2024-02-02' WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .expect("favorito");
}

/// Pista de un artista, opcionalmente en un álbum.
async fn track(
    pool: &Pool<Sqlite>,
    title: &str,
    artist_id: i64,
    album_id: Option<i64>,
    isrc: Option<&str>,
) -> i64 {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc) VALUES (?, ?, 200000, ?) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(isrc)
    .fetch_one(pool)
    .await
    .expect("pista");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("track_artists");
    id
}

async fn scalar(pool: &Pool<Sqlite>, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .expect("escalar")
}

fn ids(keep: i64, merge: &[i64]) -> DedupGroupIds {
    DedupGroupIds {
        keep_id: keep,
        merge_ids: merge.to_vec(),
    }
}

#[test]
fn album_title_key_drops_neutral_qualifiers_and_keeps_the_rest() {
    let trench = album_title_key("Trench");
    for same in [
        "Trench (Deluxe)",
        "Trench [Explicit]",
        "TRENCH - EP",
        "Trench (Remastered 2011)",
        "Trench (2018 Remaster)",
        "trench",
    ] {
        assert_eq!(album_title_key(same), trench, "{same}");
    }
    for other in [
        "Trench (Live)",
        "Trench (Acoustic)",
        "Trench II",
        "Trench Remixes",
    ] {
        assert_ne!(album_title_key(other), trench, "{other}");
    }
    assert_eq!(album_title_key("÷ (Deluxe)"), "÷");
}

#[test]
fn artist_name_key_ignores_case_dots_and_spaces() {
    assert_eq!(
        artist_name_key("Albert Hammond Jr"),
        artist_name_key("Albert Hammond Jr.")
    );
    assert_eq!(
        artist_name_key("BC Camplight"),
        artist_name_key("B.C. Camplight")
    );
    assert_eq!(artist_name_key("AJ Hall"), artist_name_key("A.j. Hall"));
    // La clave sola no distingue: por eso hace falta evidencia.
    assert_eq!(artist_name_key("Air"), artist_name_key("A.I.R."));
}

#[tokio::test]
async fn el_mismo_upc_entre_servicios_se_propone_y_se_fusiona_sin_perder_nada() {
    let pool = pool_through(None).await;
    let band = artist(&pool, "Fixture Band").await;
    let spotify = album(&pool, "Trench", band, Some(2)).await;
    let tidal = album(&pool, "Trench (Deluxe Edition)", band, Some(14)).await;
    set(
        &pool,
        "UPDATE albums SET upc = ? WHERE id = ?",
        "0602577000011",
        spotify,
    )
    .await;
    // Mismo código sin el cero inicial: el relleno cambia según el proveedor.
    set(
        &pool,
        "UPDATE albums SET upc = ? WHERE id = ?",
        "602577000011",
        tidal,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET spotify_id = ? WHERE id = ?",
        "sp-1",
        spotify,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET tidal_id = ? WHERE id = ?",
        "td-1",
        tidal,
    )
    .await;
    favorite_album(&pool, tidal).await;
    let first = track(&pool, "Jumpsuit", band, Some(spotify), None).await;
    track(&pool, "Levitate", band, Some(spotify), None).await;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, 'fan', 'fan@example.test' FROM services WHERE name = 'tidal' RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("cuenta");
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id)
         VALUES (?, ?, 'album', ?)",
    )
    .bind(account)
    .bind(first)
    .bind(tidal)
    .execute(&pool)
    .await
    .expect("pertenencia");

    let preview = preview(&pool).await.expect("vista previa");
    assert_eq!(preview.albums.len(), 1, "{preview:?}");
    let group = &preview.albums[0];
    assert_eq!(group.basis, "upc");
    assert_eq!(group.keep.id, spotify, "queda el que tiene las pistas");
    assert_eq!(
        group.merge.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![tidal]
    );

    // La vista previa no escribe.
    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM albums").await, 2);

    let applied = apply(&pool, &[ids(spotify, &[tidal])], &[])
        .await
        .expect("aplicar");
    assert_eq!(applied.albums_merged, 1);

    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM albums").await, 1);
    let row: (bool, Option<String>, Option<String>, Option<String>, i64) = sqlx::query_as(
        "SELECT is_favorite, favorite_at, spotify_id, tidal_id,
                (SELECT COUNT(*) FROM tracks WHERE album_id = albums.id) FROM albums",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(row.0, "el favorito pasa al álbum que queda");
    assert_eq!(row.1.as_deref(), Some("2024-02-02"));
    assert_eq!(row.2.as_deref(), Some("sp-1"));
    assert_eq!(
        row.3.as_deref(),
        Some("td-1"),
        "el id del otro servicio se conserva"
    );
    assert_eq!(row.4, 2, "las pistas no se tocan");
    assert_eq!(
        scalar(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM library_memberships WHERE collection_type = 'album' AND collection_id = {spotify}"
            )
        )
        .await,
        1,
        "la pertenencia de cuenta se reapunta al álbum que queda"
    );
}

#[tokio::test]
async fn mismo_titulo_artista_y_numero_de_pistas_se_proponen_pero_las_ediciones_distintas_no() {
    let pool = pool_through(None).await;
    let band = artist(&pool, "Fixture Band").await;
    let spotify = album(&pool, "Trench", band, Some(14)).await;
    let qobuz = album(&pool, "Trench [Explicit]", band, Some(14)).await;
    // Edición con pistas extra, directo y otro UPC: no son el mismo lanzamiento.
    let deluxe = album(&pool, "Trench (Deluxe)", band, Some(20)).await;
    let live = album(&pool, "Trench (Live)", band, Some(14)).await;
    let other_upc = album(&pool, "Trench", band, Some(14)).await;
    set(
        &pool,
        "UPDATE albums SET upc = ? WHERE id = ?",
        "111",
        spotify,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET upc = ? WHERE id = ?",
        "222",
        other_upc,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET spotify_id = ? WHERE id = ?",
        "sp-1",
        spotify,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET qobuz_id = ? WHERE id = ?",
        "qb-1",
        qobuz,
    )
    .await;

    let groups = preview(&pool).await.unwrap().albums;
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0].basis, "title_artist_tracks");
    let mut grouped: Vec<i64> = std::iter::once(groups[0].keep.id)
        .chain(groups[0].merge.iter().map(|a| a.id))
        .collect();
    grouped.sort_unstable();
    assert_eq!(
        grouped,
        vec![spotify, qobuz],
        "{deluxe} {live} {other_upc} quedan aparte"
    );
}

#[tokio::test]
async fn un_id_de_proveedor_distinto_o_una_compilacion_impiden_la_fusion() {
    let pool = pool_through(None).await;
    let band = artist(&pool, "Fixture Band").await;
    let a = album(&pool, "Greatest Hits", band, Some(12)).await;
    let b = album(&pool, "Greatest Hits", band, Some(12)).await;
    set(
        &pool,
        "UPDATE albums SET spotify_id = ? WHERE id = ?",
        "sp-a",
        a,
    )
    .await;
    set(
        &pool,
        "UPDATE albums SET spotify_id = ? WHERE id = ?",
        "sp-b",
        b,
    )
    .await;
    assert!(preview(&pool).await.unwrap().albums.is_empty());

    let various = artist(&pool, "Various Artists").await;
    album(&pool, "Now 99", various, Some(30)).await;
    album(&pool, "Now 99", various, Some(30)).await;
    assert!(preview(&pool).await.unwrap().albums.is_empty());
}

#[tokio::test]
async fn un_favorito_sin_pistas_se_pliega_en_su_copia_con_pistas() {
    let pool = pool_through(None).await;
    let band = artist(&pool, "Fixture Band").await;
    let full = album(&pool, "Trench", band, Some(14)).await;
    let empty = album(&pool, "Trench", band, None).await;
    sqlx::query("UPDATE albums SET release_date = NULL WHERE id = ?")
        .bind(empty)
        .execute(&pool)
        .await
        .unwrap();
    favorite_album(&pool, empty).await;
    track(&pool, "Jumpsuit", band, Some(full), None).await;

    let groups = preview(&pool).await.unwrap().albums;
    assert_eq!(groups.len(), 1, "{groups:?}");
    apply(&pool, &[ids(full, &[empty])], &[]).await.unwrap();
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM albums WHERE is_favorite = 1").await,
        1,
        "el favorito sigue siendo favorito"
    );
}

#[tokio::test]
async fn una_vista_previa_caducada_o_inventada_no_escribe() {
    let pool = pool_through(None).await;
    let band = artist(&pool, "Fixture Band").await;
    let a = album(&pool, "Trench", band, Some(14)).await;
    let b = album(&pool, "Trench", band, Some(14)).await;
    let other = album(&pool, "Another", band, Some(14)).await;
    set(
        &pool,
        "UPDATE albums SET spotify_id = ? WHERE id = ?",
        "sp-1",
        a,
    )
    .await;

    // Un grupo que la detección no propone se rechaza entero, y con él el
    // grupo válido que lo acompañaba.
    let result = apply(&pool, &[ids(a, &[b]), ids(a, &[other])], &[]).await;
    assert_eq!(result, Err(DedupError::Stale));
    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM albums").await, 3);
}

#[tokio::test]
async fn artistas_variantes_con_evidencia_se_fusionan_y_los_creditos_quedan_una_vez() {
    // La biblioteca ya duplicada viene de antes de 0151: el disparador nuevo
    // habría impedido sembrar el crédito doble.
    let pool = pool_through(Some(150)).await;
    let with_dot = artist(&pool, "Albert Hammond Jr.").await;
    let without = artist(&pool, "Albert Hammond Jr").await;
    sqlx::query("UPDATE artists SET musicbrainz_id = 'mbid-1', is_favorite = 0 WHERE id = ?")
        .bind(with_dot)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE artists SET is_favorite = 1, favorite_at = '2024-03-03', spotify_id = 'sp-art' WHERE id = ?")
        .bind(without)
        .execute(&pool)
        .await
        .unwrap();
    let doubled = track(&pool, "Call Me Back", with_dot, None, None).await;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(doubled)
        .bind(without)
        .execute(&pool)
        .await
        .unwrap();
    let only_variant = track(&pool, "Holiday", without, None, None).await;
    run_migrations(&pool, None).await;

    let preview = preview(&pool).await.unwrap();
    assert_eq!(preview.artists.len(), 1, "{:?}", preview.artists);
    let group = &preview.artists[0];
    assert!(
        group
            .evidence
            .iter()
            .any(|e| e == "are credited on the same track"),
        "{:?}",
        group.evidence
    );

    let applied = apply(
        &pool,
        &[],
        &[ids(
            group.keep.id,
            &group.merge.iter().map(|a| a.id).collect::<Vec<_>>(),
        )],
    )
    .await
    .unwrap();
    assert_eq!(applied.artists_merged, 1);

    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM artists").await, 1);
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT COUNT(*) FROM track_artists WHERE track_id = {doubled}")
        )
        .await,
        1,
        "la misma persona dos veces en una pista queda como un solo crédito"
    );
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT COUNT(*) FROM track_artists WHERE track_id = {only_variant}")
        )
        .await,
        1,
        "una pista que solo tenía la variante conserva su artista"
    );
    let row: (bool, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at, spotify_id, musicbrainz_id FROM artists")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(row.0, "el favorito sobrevive a la fusión");
    assert_eq!(row.1.as_deref(), Some("2024-03-03"));
    assert_eq!(row.2.as_deref(), Some("sp-art"));
    assert_eq!(row.3.as_deref(), Some("mbid-1"));
}

#[tokio::test]
async fn air_y_a_i_r_no_se_fusionan_sin_evidencia_ni_con_ids_contradictorios() {
    let pool = pool_through(Some(150)).await;
    let air = artist(&pool, "Air").await;
    let a_i_r = artist(&pool, "A.I.R.").await;
    track(&pool, "La Femme d'Argent", air, None, None).await;
    track(&pool, "Another Tune", a_i_r, None, None).await;
    assert!(
        preview(&pool).await.unwrap().artists.is_empty(),
        "sin evidencia"
    );

    // Aun con una pista en común, un id externo distinto es otra persona.
    let shared = track(&pool, "Shared", air, None, None).await;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
        .bind(shared)
        .bind(a_i_r)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(preview(&pool).await.unwrap().artists.len(), 1);
    sqlx::query("UPDATE artists SET spotify_id = 'sp-air' WHERE id = ?")
        .bind(air)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE artists SET spotify_id = 'sp-air-2' WHERE id = ?")
        .bind(a_i_r)
        .execute(&pool)
        .await
        .unwrap();
    assert!(preview(&pool).await.unwrap().artists.is_empty());
}

#[tokio::test]
async fn el_disparador_de_0151_no_inserta_la_variante_en_la_misma_pista_pero_si_a_air() {
    let pool = pool_through(None).await;
    let with_dot = artist(&pool, "Albert Hammond Jr.").await;
    let without = artist(&pool, "Albert Hammond Jr").await;
    let t = track(&pool, "Call Me Back", with_dot, None, None).await;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t)
        .bind(without)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT COUNT(*) FROM track_artists WHERE track_id = {t}")
        )
        .await,
        1
    );

    // Con otro rol sí (principal y colaborador no son el mismo crédito), y
    // «Air» / «A.I.R.» (menos de cuatro letras) nunca se descartan.
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
        .bind(t)
        .bind(without)
        .execute(&pool)
        .await
        .unwrap();
    let air = artist(&pool, "Air").await;
    let a_i_r = artist(&pool, "A.I.R.").await;
    let both = track(&pool, "Collab", air, None, None).await;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(both)
        .bind(a_i_r)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT COUNT(*) FROM track_artists WHERE track_id = {t}")
        )
        .await,
        2
    );
    assert_eq!(
        scalar(
            &pool,
            &format!("SELECT COUNT(*) FROM track_artists WHERE track_id = {both}")
        )
        .await,
        2
    );
}

#[tokio::test]
async fn upgrade_a_0151_normaliza_isrc_y_marca_los_albumes_vacios_sin_borrar_favoritos() {
    let pool = pool_through(Some(150)).await;
    let band = artist(&pool, "Fixture Band").await;
    let lower = track(&pool, "Lowercase", band, None, Some("ushm81513710")).await;
    let upper = track(&pool, "Upper", band, None, Some("USHM81513711")).await;
    let full = album(&pool, "Has Tracks", band, Some(1)).await;
    track(&pool, "Inside", band, Some(full), None).await;
    let empty = album(&pool, "Orphan", band, Some(5)).await;
    let favorite_empty = album(&pool, "Favorite Without Tracks", band, None).await;
    favorite_album(&pool, favorite_empty).await;
    // Un álbum que solo conserva sus pistas por un enlace de fusión no está vacío.
    let linked = album(&pool, "Linked Only", band, Some(1)).await;
    let folded = track(&pool, "Folded", band, None, None).await;
    sqlx::query("INSERT INTO track_album_links (track_id, album_id) VALUES (?, ?)")
        .bind(folded)
        .bind(linked)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM albums WHERE is_stub = 1").await,
        0
    );

    run_migrations(&pool, None).await;

    let isrc = |id: i64| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT isrc FROM tracks WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(isrc(lower).await, "USHM81513710");
    assert_eq!(isrc(upper).await, "USHM81513711");
    let stub = |id: i64| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, bool>("SELECT is_stub FROM albums WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert!(!stub(full).await);
    assert!(!stub(linked).await);
    assert!(stub(empty).await, "el huérfano deja de contar como álbum");
    assert!(stub(favorite_empty).await);
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM albums WHERE is_favorite = 1").await,
        1,
        "ningún favorito se borra"
    );
    assert_eq!(scalar(&pool, "SELECT COUNT(*) FROM albums").await, 4);
    // Una pista nueva en un stub lo desmarca (disparadores de 0078).
    track(&pool, "Arrives", band, Some(empty), None).await;
    assert!(!stub(empty).await);

    let preview = preview(&pool).await.unwrap();
    assert_eq!(
        preview.hidden_empty_albums, 0,
        "el único vacío ya tiene pista"
    );
}

#[test]
fn la_clave_de_artista_ignora_tildes_the_inicial_y_ampersand() {
    for (a, b) in [
        ("Beyoncé", "Beyonce"),
        ("The Beatles", "Beatles"),
        ("Simon & Garfunkel", "Simon and Garfunkel"),
        ("Simon \\u0026 Garfunkel", "Simon & Garfunkel"),
    ] {
        assert_eq!(artist_name_key(a), artist_name_key(b), "{a} / {b}");
    }
    // La marca que cambia la letra se conserva fuera del alfabeto latino.
    assert_ne!(artist_name_key("がく"), artist_name_key("かく"));
    assert_ne!(artist_name_key("Йога"), artist_name_key("Иога"));
    // «The The» y «Theory» no pierden nada que los confunda.
    assert_eq!(artist_name_key("The The"), "the");
    assert_eq!(artist_name_key("Theory"), "theory");
}

async fn numbered(pool: &Pool<Sqlite>, title: &str, artist_id: i64, album_id: i64, n: i64) {
    let id = track(pool, title, artist_id, Some(album_id), None).await;
    sqlx::query("UPDATE tracks SET track_number = ?, disc_number = 1 WHERE id = ?")
        .bind(n)
        .bind(id)
        .execute(pool)
        .await
        .expect("posición");
}

#[tokio::test]
async fn dos_importaciones_parciales_se_proponen_y_dos_listas_que_se_contradicen_no() {
    let pool = pool_through(None).await;
    let who = artist(&pool, "Muse").await;
    let first = album(&pool, "Drones", who, None).await;
    numbered(&pool, "Dead Inside", who, first, 1).await;
    numbered(&pool, "Psycho", who, first, 3).await;
    let second = album(&pool, "Drones", who, None).await;
    numbered(&pool, "Mercy", who, second, 4).await;
    // Otra edición: la posición 1 es otra canción.
    let other = album(&pool, "Drones", who, None).await;
    numbered(&pool, "Intro", who, other, 1).await;

    let groups = preview(&pool).await.expect("preview").albums;

    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0].basis, "title_artist_partial");
    let mut members: Vec<i64> = std::iter::once(groups[0].keep.id)
        .chain(groups[0].merge.iter().map(|m| m.id))
        .collect();
    members.sort_unstable();
    assert_eq!(members, vec![first, second]);
}

#[tokio::test]
async fn una_parcial_no_entra_en_un_album_de_otro_ano_ni_con_otro_titulo_literal() {
    let pool = pool_through(None).await;
    let who = artist(&pool, "Muse").await;
    let first = album(&pool, "Drones", who, None).await;
    numbered(&pool, "Dead Inside", who, first, 1).await;
    numbered(&pool, "Psycho", who, first, 3).await;
    let deluxe = album(&pool, "Drones (Deluxe)", who, None).await;
    numbered(&pool, "Mercy", who, deluxe, 4).await;
    let later = album(&pool, "Drones", who, None).await;
    numbered(&pool, "Reapers", who, later, 5).await;
    set(
        &pool,
        "UPDATE albums SET release_date = ? WHERE id = ?",
        "2025-01-01",
        later,
    )
    .await;

    assert!(preview(&pool).await.expect("preview").albums.is_empty());
}

async fn choice(pool: &Pool<Sqlite>, id: i64, on: bool, at: &str) {
    sqlx::query(
        "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only, updated_at) \
         VALUES ('album', ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(on)
    .bind(on)
    .bind(at)
    .execute(pool)
    .await
    .expect("override");
}

/// (favorito del destino, decisiones de corazón de álbum que quedan).
async fn merged_favorite(
    pool: &Pool<Sqlite>,
    source: i64,
    target: i64,
) -> (bool, Vec<(i64, bool)>) {
    let mut conn = pool.acquire().await.expect("conn");
    merge_album(&mut conn, source, target).await.expect("merge");
    drop(conn);
    let favorite = sqlx::query_scalar("SELECT is_favorite FROM albums WHERE id = ?")
        .bind(target)
        .fetch_one(pool)
        .await
        .expect("favorite");
    let choices = sqlx::query_as(
        "SELECT entity_id, is_favorite FROM favorite_local_overrides WHERE entity_type = 'album'",
    )
    .fetch_all(pool)
    .await
    .expect("overrides");
    (favorite, choices)
}

/// Corazones (0163): la decisión local del álbum que desaparece no se pierde
/// por el disparador de borrado, y la del destino no la pisa una más vieja.
#[tokio::test]
async fn la_fusion_de_albumes_conserva_la_decision_local_de_corazon() {
    const OLD: &str = "2026-01-01 00:00:00";
    const NEW: &str = "2026-06-01 00:00:00";
    // (favorito de origen y destino, decisión de cada uno, resultado)
    type Case = (
        (bool, bool),
        Option<(bool, &'static str)>,
        Option<(bool, &'static str)>,
        bool,
    );
    let cases: [Case; 6] = [
        // «Local favorite» del que desaparece.
        ((true, false), Some((true, OLD)), None, true),
        // Apagado a mano: gana al favorito del servicio del otro lado.
        ((false, true), Some((false, OLD)), None, false),
        ((true, false), None, Some((false, OLD)), false),
        // Dos decisiones: la más reciente; a igualdad, la que enciende.
        ((false, true), Some((false, NEW)), Some((true, OLD)), false),
        ((true, false), Some((true, NEW)), Some((false, OLD)), true),
        ((true, false), Some((true, OLD)), Some((false, OLD)), true),
    ];
    for (index, (flags, source_choice, target_choice, expected)) in cases.into_iter().enumerate() {
        let pool = pool_through(None).await;
        let who = artist(&pool, "Muse").await;
        let source = album(&pool, "Drones", who, None).await;
        let target = album(&pool, "Drones", who, None).await;
        for (id, on) in [(source, flags.0), (target, flags.1)] {
            if on {
                favorite_album(&pool, id).await;
            }
        }
        for (id, picked) in [(source, source_choice), (target, target_choice)] {
            if let Some((on, at)) = picked {
                choice(&pool, id, on, at).await;
            }
        }

        let (favorite, choices) = merged_favorite(&pool, source, target).await;

        assert_eq!(favorite, expected, "case {index}");
        assert_eq!(choices, vec![(target, expected)], "case {index}");
    }
}

#[tokio::test]
async fn la_fusion_de_albumes_pasa_el_release_group() {
    let pool = pool_through(None).await;
    let who = artist(&pool, "Muse").await;
    let source = album(&pool, "Drones", who, None).await;
    let target = album(&pool, "Drones", who, None).await;
    set(
        &pool,
        "UPDATE albums SET musicbrainz_release_group_id = ? WHERE id = ?",
        "group",
        source,
    )
    .await;

    merged_favorite(&pool, source, target).await;

    let group: Option<String> =
        sqlx::query_scalar("SELECT musicbrainz_release_group_id FROM albums WHERE id = ?")
            .bind(target)
            .fetch_one(&pool)
            .await
            .expect("release group");
    assert_eq!(group.as_deref(), Some("group"));
}

/// ADR-0029: la decisión de corazón del artista que desaparece pasa al que
/// queda, con la misma regla que en álbumes.
#[tokio::test]
async fn la_fusion_de_artistas_conserva_la_decision_local_de_corazon() {
    let pool = pool_through(None).await;
    let source = artist(&pool, "Muse").await;
    let target = artist(&pool, "Muse (duplicate)").await;
    sqlx::query("UPDATE artists SET is_favorite = 1 WHERE id = ?")
        .bind(target)
        .execute(&pool)
        .await
        .expect("favorite");
    sqlx::query(
        "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) \
         VALUES ('artist', ?, 0, 0)",
    )
    .bind(source)
    .execute(&pool)
    .await
    .expect("override");

    let mut conn = pool.acquire().await.expect("conn");
    merge_artist(&mut conn, source, target)
        .await
        .expect("merge");
    drop(conn);

    let favorite: bool = sqlx::query_scalar("SELECT is_favorite FROM artists WHERE id = ?")
        .bind(target)
        .fetch_one(&pool)
        .await
        .expect("favorite");
    let choices: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT entity_id, is_favorite FROM favorite_local_overrides WHERE entity_type = 'artist'",
    )
    .fetch_all(&pool)
    .await
    .expect("overrides");
    assert!(!favorite, "el apagado a mano gana al favorito del servicio");
    assert_eq!(choices, vec![(target, false)]);
}
