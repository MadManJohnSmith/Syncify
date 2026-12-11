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
}
