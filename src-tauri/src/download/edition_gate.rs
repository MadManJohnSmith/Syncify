//! #664 / ADR-0003: la única puerta por la que un resultado de búsqueda en un
//! catálogo llega a ser la fuente de una descarga. Primero la identidad
//! (`identity`: con ISRC basta con que el proveedor no se contradiga; por texto
//! han de coincidir título, artista y duración) y, entre las copias que la
//! superan, ED-03 (`resolver::select_edition`) decide la edición. No hay
//! «primer resultado»: sin candidato demostrable no se elige nada.

use super::identity::{
    identity_conflicts, identity_score, pick_identity_candidate_for, release_title_is_live,
    same_recording_by_metadata, IdentityCandidate,
};
use super::resolver::{
    select_edition, DiscoveryCoverage, EditionCandidate, EditionDecision, EditionFacts,
    EditionRejection, EditionScope, EditionSelectionIntent, ProviderItemLock, ReleaseKind,
};
use syncify_core_domain::library_signals::{impostor_markers, TrackText};
use syncify_core_domain::quality::AudioTier;

/// Una copia devuelta por la búsqueda de un proveedor.
#[derive(Debug, Clone)]
pub struct CatalogEdition {
    pub service_track_id: String,
    /// Título, artista, duración y release según el proveedor.
    pub identity: IdentityCandidate,
    pub release_kind: ReleaseKind,
}

/// Cómo se encontraron las copias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogProof {
    Isrc,
    Text,
}

/// Una página llena puede haber dejado copias fuera.
pub fn coverage_of(returned: usize, page_size: usize) -> DiscoveryCoverage {
    if returned < page_size {
        DiscoveryCoverage::Complete
    } else {
        DiscoveryCoverage::Partial
    }
}

/// DT-04 (#526): karaoke, tributo, versión acelerada o censurada que no se
/// pidió. Solo cuenta sin ISRC: con él manda la identidad.
fn is_impostor(expected: &IdentityCandidate, candidate: &IdentityCandidate) -> bool {
    fn text(c: &IdentityCandidate) -> TrackText<'_> {
        TrackText {
            title: &c.title,
            version: None,
            artist: &c.artist,
            album: c.album.as_deref(),
        }
    }
    !impostor_markers(text(expected), text(candidate)).is_empty()
}

/// Índices de las copias que pueden fijarse como fuente de `expected`, la mejor
/// primero. El `Err` dice por qué ninguna puede.
pub fn rank_editions(
    expected: &IdentityCandidate,
    proof: CatalogProof,
    editions: &[CatalogEdition],
    coverage: DiscoveryCoverage,
) -> Result<Vec<usize>, EditionRejection> {
    let mut pool: Vec<usize> = (0..editions.len())
        .filter(|&i| {
            let candidate = &editions[i].identity;
            !identity_conflicts(&expected.title, expected.duration_ms, candidate)
                && (proof == CatalogProof::Isrc
                    || (same_recording_by_metadata(expected, candidate)
                        && !is_impostor(expected, candidate)))
        })
        .collect();

    // Orden de evidencia: identidad, release, orden del catálogo.
    let mut ordered = Vec::with_capacity(pool.len());
    while !pool.is_empty() {
        let identities: Vec<IdentityCandidate> =
            pool.iter().map(|&i| editions[i].identity.clone()).collect();
        match pick_identity_candidate_for(expected, &identities) {
            Some(position) => ordered.push(pool.remove(position)),
            None => break,
        }
    }
    if ordered.is_empty() {
        return Err(EditionRejection::MissingEvidence);
    }

    let proof_of = |index: usize| {
        identity_score(
            &expected.title,
            &expected.artist,
            expected.duration_ms,
            &editions[index].identity,
        )
    };
    let intent = EditionSelectionIntent {
        scope: EditionScope::Discovered {
            release_title: expected.album.clone(),
        },
        reference_facts: None,
        preferred_account_id: None,
        strict_quality: false,
        minimum_tier: AudioTier::Lossy,
        replacement_authorized: false,
    };

    // ED-03 decide dentro de cada nivel de identidad: una grabación peor
    // probada nunca adelanta a otra mejor probada por estar en un álbum.
    let mut ranked = Vec::new();
    let mut refusal = None;
    let mut rest = ordered.as_slice();
    while let Some(&first) = rest.first() {
        let level = proof_of(first);
        let split = rest
            .iter()
            .position(|&i| proof_of(i) != level)
            .unwrap_or(rest.len());
        let (tier, next) = rest.split_at(split);
        rest = next;

        let mut tier = tier.to_vec();
        while !tier.is_empty() {
            let candidates: Vec<EditionCandidate> = tier
                .iter()
                .map(|&i| edition_candidate(&editions[i]))
                .collect();
            match select_edition(&intent, coverage, &candidates) {
                EditionDecision::Chosen { item, .. } => {
                    let Some(position) = tier
                        .iter()
                        .position(|&i| editions[i].service_track_id == item.service_track_id)
                    else {
                        break;
                    };
                    ranked.push(tier.remove(position));
                }
                EditionDecision::NeedsReview { reason } | EditionDecision::Rejected { reason } => {
                    refusal.get_or_insert(reason);
                    break;
                }
                // Los alcances bloqueados no se usan aquí.
                EditionDecision::Selected { .. } => break,
            }
        }
    }

    if ranked.is_empty() {
        Err(refusal.unwrap_or(EditionRejection::AmbiguousSource))
    } else {
        Ok(ranked)
    }
}

/// Tolerancia de duración (ms) con la que una búsqueda por texto reconoce la
/// misma grabación en el lanzamiento original (#830).
const ORIGINAL_RELEASE_TEXT_TOLERANCE_MS: i64 = 2_000;

/// Preferencia entre lanzamientos del propio artista (#830): álbum, después EP,
/// después sencillo. Una recopilación o un tipo desconocido no son prueba de
/// que sea el original.
pub fn original_release_rank(kind: ReleaseKind) -> Option<u8> {
    match kind {
        ReleaseKind::Album => Some(0),
        ReleaseKind::Ep => Some(1),
        ReleaseKind::Single => Some(2),
        ReleaseKind::Compilation | ReleaseKind::Unknown => None,
    }
}

/// #860: ¿el título del lanzamiento es el de un recopilatorio del propio
/// artista («The Best Of», «Greatest Hits», «Anthology»…)? Los proveedores lo
/// declaran `album`, así que el tipo no basta para descartarlo como original.
/// Se reconocen frases enteras de palabras, no subcadenas.
pub fn looks_like_best_of(release_title: &str) -> bool {
    const PHRASES: [&[&str]; 11] = [
        &["best", "of"],
        &["the", "best"],
        &["very", "best"],
        &["greatest", "hits"],
        &["hits"],
        &["anthology"],
        &["collection"],
        &["essentials"],
        &["retrospective"],
        &["compilation"],
        &["singles", "collection"],
    ];
    let words: Vec<String> = release_title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    PHRASES.iter().any(|phrase| {
        words.windows(phrase.len()).any(|window| {
            window
                .iter()
                .zip(phrase.iter())
                .all(|(word, wanted)| word == wanted)
        })
    })
}

/// #860: título reducido a sus palabras, conservando los calificativos
/// («1999 Remaster», «Live»…): dos tomas distintas no comparten esta clave.
fn title_words(title: &str) -> Vec<String> {
    title
        .to_lowercase()
        .replace('&', " and ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// #860: el tipo con el que una copia puede competir como lanzamiento original.
///
/// - #872: un directo (por el título del lanzamiento) no es el original de una
///   pista de estudio: cuenta como `Unknown`.
/// - Un lanzamiento con título de recopilatorio propio cuenta como
///   `Compilation`, diga lo que diga el proveedor.
/// - Por texto, la copia ha de llevar el mismo título que la pista, con sus
///   calificativos: «Song» no es el original de «Song - 1999 Remaster» (otra
///   masterización, otra grabación). Si no, `Unknown` (no es original).
///
/// Con ISRC la identidad ya está probada y solo cuenta el título del lanzamiento.
pub fn original_candidate_kind(
    kind: ReleaseKind,
    release_title: Option<&str>,
    proof: CatalogProof,
    expected_title: &str,
    copy_title: &str,
) -> ReleaseKind {
    if release_title.is_some_and(looks_like_best_of) {
        return ReleaseKind::Compilation;
    }
    // #872: un directo no es el lanzamiento original de una pista de estudio.
    let release_is_live = release_title.is_some_and(release_title_is_live);
    if release_is_live && !release_title_is_live(expected_title) {
        return ReleaseKind::Unknown;
    }
    if proof == CatalogProof::Text && title_words(expected_title) != title_words(copy_title) {
        return ReleaseKind::Unknown;
    }
    kind
}

/// #872: título para una segunda consulta de texto: sin sufijo de remasterización
/// («Song - 2011 Remaster») ni paréntesis o corchetes («Song (feat. X)»).
/// `None` si no hay nada que quitar o no queda título. Solo cambia lo que se le
/// pregunta al catálogo: la identidad de la copia se sigue juzgando con el
/// título completo (#860).
pub fn simplified_search_title(title: &str) -> Option<String> {
    let title = title.trim();
    let cut = [" - ", "(", "["]
        .iter()
        .filter_map(|marker| title.find(*marker))
        .min()?;
    let simplified = title[..cut].trim();
    (!simplified.is_empty() && simplified != title).then(|| simplified.to_string())
}

/// #830: de las copias ya ordenadas por `rank_editions` (tipo de lanzamiento y
/// duración de cada una), las que están en un lanzamiento del propio artista,
/// el mejor primero (álbum > EP > sencillo; a igualdad manda el orden
/// recibido). Con una búsqueda por texto la duración ha de caer en ±2 s: con
/// ISRC basta la identidad que ya probó `rank_editions`. Devuelve índices.
pub fn order_original_releases(
    expected_duration_ms: i64,
    proof: CatalogProof,
    copies: &[(ReleaseKind, i64)],
) -> Vec<usize> {
    let mut kept: Vec<(u8, usize)> = copies
        .iter()
        .enumerate()
        .filter(|(_, (_, duration_ms))| {
            proof == CatalogProof::Isrc
                || (duration_ms - expected_duration_ms).abs() <= ORIGINAL_RELEASE_TEXT_TOLERANCE_MS
        })
        .filter_map(|(i, (kind, _))| original_release_rank(*kind).map(|rank| (rank, i)))
        .collect();
    kept.sort_by_key(|(rank, _)| *rank);
    kept.into_iter().map(|(_, i)| i).collect()
}

/// #872: preferencia (menor = mejor) entre las copias de una misma grabación
/// que halla la búsqueda de refresco de una fuente caducada.
///
/// 0. el álbum del catálogo (`catalog_album`);
/// 1. un lanzamiento del propio artista (álbum, EP o sencillo);
/// 2. un lanzamiento de tipo desconocido;
/// 3. un directo, salvo que el catálogo sea él mismo un directo;
/// 4. una compilación (por tipo o por título de recopilatorio): último recurso.
///
/// `catalog_album` es `None` cuando el álbum de la biblioteca es una
/// compilación: no puede puntuar como «el álbum del catálogo» (#830).
pub fn release_preference(
    catalog_album: Option<&str>,
    offered_album: Option<&str>,
    kind: ReleaseKind,
) -> u8 {
    let catalog_album = catalog_album.map(str::trim).filter(|t| !t.is_empty());
    let offered = offered_album.map(str::trim).filter(|t| !t.is_empty());
    if let (Some(want), Some(got)) = (catalog_album, offered) {
        if super::identity::same_release_title(want, got) {
            return 0;
        }
    }
    if kind == ReleaseKind::Compilation || offered.is_some_and(looks_like_best_of) {
        return 4;
    }
    let offered_is_live = offered.is_some_and(release_title_is_live);
    if offered_is_live && !catalog_album.is_some_and(release_title_is_live) {
        return 3;
    }
    if kind.is_artist_release() {
        1
    } else {
        2
    }
}

fn edition_candidate(edition: &CatalogEdition) -> EditionCandidate {
    let identity = &edition.identity;
    EditionCandidate {
        // El servicio lo conoce el llamador: todas las copias son del mismo.
        item: ProviderItemLock {
            service_id: 0,
            service_track_id: edition.service_track_id.clone(),
            provider_release_id: None,
        },
        facts: EditionFacts {
            isrc: None,
            qualified_title: Some(identity.title.clone()),
            artist: Some(identity.artist.clone()),
            duration_ms: u64::try_from(identity.duration_ms).ok().filter(|d| *d > 0),
            declared_version: None,
            confirmed_version: None,
            track_number: identity.track_number.and_then(|n| u32::try_from(n).ok()),
            disc_number: None,
        },
        verified_release_id: None,
        release_kind: edition.release_kind,
        release_title: identity.album.clone(),
        available: true,
        advertised_tier: None,
        accounts: Vec::new(),
    }
}

/// #939 (punto 2): ISRC antes que álbum o posición. Reordena un ranking por
/// texto cuando el catálogo trae el ISRC de la pista: primero las copias con
/// ese mismo ISRC, después las que no declaran ninguno y al final las que
/// declaran otro. Dentro de cada grupo se conserva el orden de `ranked`.
///
/// Solo reordena, nunca descarta: una copia con otro ISRC puede seguir siendo
/// la misma grabación (#831, #881) y el gate de entrega lo decide. Pero si el
/// catálogo tiene una copia con el ISRC pedido, no la adelanta otra que solo
/// coincide por título de álbum o número de pista (caso 2 de #939: otro
/// recopilatorio con otra grabación). Sin ISRC en el catálogo, `ranked` queda
/// igual.
pub fn prefer_catalog_isrc<'a>(
    ranked: Vec<usize>,
    catalog_isrc: Option<&str>,
    hit_isrc: impl Fn(usize) -> Option<&'a str>,
) -> Vec<usize> {
    let Some(catalog) = catalog_isrc
        .map(crate::services::track_identity::normalize_isrc)
        .filter(|isrc| !isrc.is_empty())
    else {
        return ranked;
    };
    let group = |index: usize| match hit_isrc(index)
        .map(crate::services::track_identity::normalize_isrc)
        .filter(|isrc| !isrc.is_empty())
    {
        Some(found) if found == catalog => 0u8,
        None => 1,
        Some(_) => 2,
    };
    let mut ordered = ranked;
    // `sort_by_key` es estable: el orden del ranking sobrevive en cada grupo.
    ordered.sort_by_key(|&index| group(index));
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(id: &str, duration_ms: i64, album: &str, kind: ReleaseKind) -> CatalogEdition {
        CatalogEdition {
            service_track_id: id.to_string(),
            identity: IdentityCandidate::new("Number 1", "Goldfrapp", duration_ms)
                .with_release(Some(album.to_string()), None),
            release_kind: kind,
        }
    }

    fn expected() -> IdentityCandidate {
        IdentityCandidate::new("Number 1", "Goldfrapp", 203_000)
            .with_release(Some("Supernature".to_string()), None)
    }

    #[test]
    fn ranks_the_library_release_first_and_drops_foreign_compilations() {
        let editions = [
            copy("comp", 203_000, "Now 62", ReleaseKind::Compilation),
            copy("single", 203_000, "Number 1", ReleaseKind::Single),
            copy("own", 203_000, "Supernature", ReleaseKind::Album),
        ];
        assert_eq!(
            rank_editions(
                &expected(),
                CatalogProof::Isrc,
                &editions,
                DiscoveryCoverage::Complete
            ),
            Ok(vec![2, 1])
        );
        assert_eq!(
            rank_editions(
                &expected(),
                CatalogProof::Isrc,
                &editions[..1],
                DiscoveryCoverage::Complete
            ),
            Err(EditionRejection::AmbiguousSource)
        );
    }

    #[test]
    fn better_identity_proof_goes_before_the_library_release() {
        let editions = [
            copy("padded", 211_000, "Supernature", ReleaseKind::Album),
            copy("single", 203_000, "Number 1", ReleaseKind::Single),
        ];
        assert_eq!(
            rank_editions(
                &expected(),
                CatalogProof::Isrc,
                &editions,
                DiscoveryCoverage::Complete
            ),
            Ok(vec![1, 0])
        );
    }

    #[test]
    fn a_text_hit_that_disagrees_is_never_ranked() {
        let editions = [copy("padded", 211_000, "Supernature", ReleaseKind::Album)];
        assert_eq!(
            rank_editions(
                &expected(),
                CatalogProof::Text,
                &editions,
                DiscoveryCoverage::Complete
            ),
            Err(EditionRejection::MissingEvidence)
        );
        assert_eq!(coverage_of(24, 25), DiscoveryCoverage::Complete);
        assert_eq!(coverage_of(25, 25), DiscoveryCoverage::Partial);
    }

    /// #830: el lanzamiento del propio artista va antes que la recopilación, y
    /// entre ellos álbum > EP > sencillo; la recopilación y lo desconocido no
    /// cuentan como original.
    #[test]
    fn original_releases_prefer_album_then_ep_then_single() {
        let copies = [
            (ReleaseKind::Compilation, 200_000),
            (ReleaseKind::Single, 200_000),
            (ReleaseKind::Unknown, 200_000),
            (ReleaseKind::Ep, 200_000),
            (ReleaseKind::Album, 200_000),
        ];
        assert_eq!(
            order_original_releases(200_000, CatalogProof::Isrc, &copies),
            vec![4, 3, 1]
        );
        assert_eq!(
            order_original_releases(200_000, CatalogProof::Isrc, &copies[..1]),
            Vec::<usize>::new(),
            "sin lanzamiento propio no hay original"
        );
    }

    /// #830: por texto, la duración del original ha de caer en ±2 s; con ISRC
    /// no hace falta.
    #[test]
    fn a_text_hit_needs_the_duration_within_two_seconds() {
        let copies = [(ReleaseKind::Album, 201_900), (ReleaseKind::Album, 203_000)];
        assert_eq!(
            order_original_releases(200_000, CatalogProof::Text, &copies),
            vec![0]
        );
        assert_eq!(
            order_original_releases(200_000, CatalogProof::Isrc, &copies),
            vec![0, 1]
        );
    }
    /// #860: un recopilatorio del propio artista llega declarado `album`; el
    /// título lo delata. Frases enteras: un título corriente no se descarta.
    #[test]
    fn best_of_titles_are_recognised_by_whole_words() {
        for title in [
            "THE BEST ~Singles 1990-2000~",
            "Greatest Hits",
            "The Very Best of Arc",
            "Arc Anthology",
            "Hits Collection Vol. 2",
        ] {
            assert!(looks_like_best_of(title), "{title}");
        }
        for title in ["Original LP", "Bestiary", "Whitsun", "Meet the Bands"] {
            assert!(!looks_like_best_of(title), "{title}");
        }
    }

    /// #860: un best-of declarado `album` no compite como original; por texto,
    /// tampoco una toma con otros calificativos; con ISRC sí cuenta el tipo.
    #[test]
    fn original_candidates_drop_best_of_and_other_takes() {
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Album,
                Some("THE BEST ~Arc~"),
                CatalogProof::Isrc,
                "Lavish",
                "Lavish"
            ),
            ReleaseKind::Compilation
        );
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Ep,
                Some("Early EP"),
                CatalogProof::Text,
                "Lavish - 1999 Remaster",
                "Lavish"
            ),
            ReleaseKind::Unknown
        );
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Ep,
                Some("Early EP"),
                CatalogProof::Isrc,
                "Lavish - 1999 Remaster",
                "Lavish"
            ),
            ReleaseKind::Ep
        );
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Album,
                Some("Original LP"),
                CatalogProof::Text,
                "Lavish",
                "Lavish"
            ),
            ReleaseKind::Album
        );
    }

    /// #872: el álbum del catálogo > el original del artista > desconocido >
    /// directo > compilación; un directo cuenta si el catálogo es un directo.
    #[test]
    fn release_preference_orders_catalog_album_studio_live_compilation() {
        let catalog = Some("Original LP");
        let rank = |album: Option<&str>, kind| release_preference(catalog, album, kind);
        assert_eq!(rank(Some("Original LP"), ReleaseKind::Album), 0);
        assert_eq!(rank(Some("Early EP"), ReleaseKind::Ep), 1);
        assert_eq!(rank(Some("Early LP"), ReleaseKind::Unknown), 2);
        assert_eq!(rank(Some("Live at the Park"), ReleaseKind::Album), 3);
        assert_eq!(rank(Some("Summer Mix 5"), ReleaseKind::Compilation), 4);
        assert_eq!(rank(Some("The Best of Arc"), ReleaseKind::Album), 4);
        assert_eq!(
            release_preference(
                Some("Live at the Park"),
                Some("Live at the Park"),
                ReleaseKind::Album
            ),
            0
        );
        assert_eq!(
            release_preference(
                Some("Live at the Hall"),
                Some("Live at the Park"),
                ReleaseKind::Album
            ),
            1,
            "con un catálogo en directo, otro directo no se baja de rango"
        );
        // Álbum de la biblioteca compilación (`None`): ni él puntúa 0.
        assert_eq!(
            release_preference(None, Some("Summer Mix 5"), ReleaseKind::Compilation),
            4
        );
        assert_eq!(
            release_preference(None, Some("Original LP"), ReleaseKind::Album),
            1
        );
    }

    /// #872: un directo no es el lanzamiento original de una pista de estudio.
    #[test]
    fn a_live_album_is_not_the_original_release() {
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Album,
                Some("Arc Festival (Live at the Park)"),
                CatalogProof::Isrc,
                "Lavish",
                "Lavish"
            ),
            ReleaseKind::Unknown
        );
        assert_eq!(
            original_candidate_kind(
                ReleaseKind::Album,
                Some("Arc Festival (Live at the Park)"),
                CatalogProof::Isrc,
                "Lavish (Live)",
                "Lavish (Live)"
            ),
            ReleaseKind::Album,
            "si la pista del catálogo es un directo, el directo puede ser el original"
        );
    }

    /// #872: la segunda consulta de texto quita remaster y feat., y no inventa
    /// un título cuando no hay nada que quitar.
    #[test]
    fn search_titles_drop_remaster_suffixes_and_featured_credits() {
        assert_eq!(
            simplified_search_title("Lavish - 2011 Remaster").as_deref(),
            Some("Lavish")
        );
        assert_eq!(
            simplified_search_title("Lavish (feat. Guest) [Remastered]").as_deref(),
            Some("Lavish")
        );
        assert_eq!(simplified_search_title("Lavish"), None);
        assert_eq!(simplified_search_title("(Intro) - Live"), None);
    }

    /// #939 (punto 2): con ISRC en el catálogo, la copia con ese ISRC va antes
    /// que la que solo coincide por álbum o posición; sin ISRC no cambia nada.
    #[test]
    fn catalog_isrc_outranks_album_and_position_matches() {
        // 0: otro recopilatorio que coincide por álbum (otra grabación).
        // 1: la copia sin ISRC declarado. 2: la copia con el ISRC del catálogo.
        let isrcs = [Some("USA560790989"), None, Some("es-64e-24-03644")];
        let ranked = vec![0, 1, 2];
        assert_eq!(
            prefer_catalog_isrc(ranked.clone(), Some("ES64E2403644"), |i| isrcs[i]),
            vec![2, 1, 0]
        );
        assert_eq!(
            prefer_catalog_isrc(ranked.clone(), None, |i| isrcs[i]),
            ranked
        );
        assert_eq!(
            prefer_catalog_isrc(ranked.clone(), Some("  "), |i| isrcs[i]),
            ranked
        );
    }

    /// Dentro de cada grupo manda el ranking previo, y no se descarta ninguna
    /// copia: el gate de entrega decide si otro ISRC es la misma grabación.
    #[test]
    fn isrc_preference_is_stable_and_never_drops_a_copy() {
        let isrcs = [Some("B1"), Some("A1"), None, Some("A1"), Some("C1"), None];
        let ordered = prefer_catalog_isrc(vec![0, 1, 2, 3, 4, 5], Some("a1"), |i| isrcs[i]);
        assert_eq!(ordered, vec![1, 3, 2, 5, 0, 4]);
    }
}
