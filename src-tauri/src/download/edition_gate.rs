//! #664 / ADR-0003: la única puerta por la que un resultado de búsqueda en un
//! catálogo llega a ser la fuente de una descarga. Primero la identidad
//! (`identity`: con ISRC basta con que el proveedor no se contradiga; por texto
//! han de coincidir título, artista y duración) y, entre las copias que la
//! superan, ED-03 (`resolver::select_edition`) decide la edición. No hay
//! «primer resultado»: sin candidato demostrable no se elige nada.

use super::identity::{
    identity_conflicts, identity_score, pick_identity_candidate_for, same_recording_by_metadata,
    IdentityCandidate,
};
use super::resolver::{
    select_edition, DiscoveryCoverage, EditionCandidate, EditionDecision, EditionFacts,
    EditionRejection, EditionScope, EditionSelectionIntent, ProviderItemLock, ReleaseKind,
};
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
                && (proof == CatalogProof::Isrc || same_recording_by_metadata(expected, candidate))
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
}
