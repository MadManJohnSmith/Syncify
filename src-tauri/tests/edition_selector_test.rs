use syncify_core_domain::quality::AudioTier;
use syncify_tauri_lib::download::resolver::{
    select_edition, CandidateAccount, DiscoveryBudget, DiscoveryCoverage, DiscoveryLedger,
    EditionCandidate, EditionDecision, EditionFacts, EditionRejection, EditionScope,
    EditionSelectionIntent, ProviderItemLock, ReleaseKind,
};

fn facts(version: Option<&str>) -> EditionFacts {
    EditionFacts {
        isrc: Some("GB-ABC-12-34567".into()),
        qualified_title: Some("Song (Radio Edit)".into()),
        artist: Some("Artist".into()),
        duration_ms: Some(200_000),
        declared_version: version.map(str::to_owned),
        confirmed_version: version.map(str::to_owned),
        track_number: Some(1),
        disc_number: Some(1),
    }
}
fn candidate(id: &str, version: Option<&str>, kind: ReleaseKind) -> EditionCandidate {
    EditionCandidate {
        item: ProviderItemLock {
            service_id: 2,
            service_track_id: id.into(),
            provider_release_id: Some(id.into()),
        },
        facts: facts(version),
        verified_release_id: Some(id.into()),
        release_kind: kind,
        release_title: None,
        available: true,
        advertised_tier: Some(AudioTier::HiRes),
        accounts: vec![account(12), account(13)],
    }
}
fn account(id: i64) -> CandidateAccount {
    CandidateAccount {
        account_id: id,
        is_active: true,
        streaming_entitled: Some(1),
    }
}
fn intent(scope: EditionScope) -> EditionSelectionIntent {
    EditionSelectionIntent {
        scope,
        reference_facts: None,
        preferred_account_id: None,
        strict_quality: true,
        minimum_tier: AudioTier::Lossless,
        replacement_authorized: false,
    }
}
#[test]
fn different_versions_with_same_isrc_never_merge() {
    let reference = facts(Some("radio edit"));
    let pool = [
        candidate("edit", Some("radio edit"), ReleaseKind::Single),
        candidate("live", Some("live"), ReleaseKind::Album),
    ];
    let selected = select_edition(
        &intent(EditionScope::Recording(reference)),
        DiscoveryCoverage::Complete,
        &pool,
    );
    assert!(
        matches!(selected, EditionDecision::Selected { item, .. } if item.service_track_id == "edit")
    );
    let unknown = [candidate("unconfirmed", None, ReleaseKind::Single)];
    assert_eq!(
        select_edition(
            &intent(EditionScope::Recording(facts(Some("radio edit")))),
            DiscoveryCoverage::Complete,
            &unknown
        ),
        EditionDecision::NeedsReview {
            reason: EditionRejection::MissingEvidence
        }
    );
}
#[test]
fn material_ambiguity_and_incomplete_coverage_are_review() {
    let pool = [
        candidate("album", Some("radio edit"), ReleaseKind::Album),
        candidate("single", Some("radio edit"), ReleaseKind::Single),
    ];
    let request = intent(EditionScope::Recording(facts(Some("radio edit"))));
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Complete, &pool),
        EditionDecision::NeedsReview {
            reason: EditionRejection::AmbiguousSource
        }
    );
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Partial, &pool),
        EditionDecision::NeedsReview {
            reason: EditionRejection::PartialCoverage
        }
    );
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Failed, &pool),
        EditionDecision::NeedsReview {
            reason: EditionRejection::PartialCoverage
        }
    );
}
#[test]
fn exact_item_and_release_locks_reject_substitution() {
    let fixed = candidate("fixed", Some("radio edit"), ReleaseKind::Compilation);
    let other = candidate("other", Some("radio edit"), ReleaseKind::Album);
    let mut request = intent(EditionScope::Item(fixed.item.clone()));
    assert!(
        matches!(select_edition(&request, DiscoveryCoverage::Complete, &[other.clone(),fixed.clone()]),
        EditionDecision::Selected { item, .. } if item.service_track_id == "fixed")
    );
    request.replacement_authorized = true;
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Complete, &[other]),
        EditionDecision::NeedsReview {
            reason: EditionRejection::ItemLockMismatch
        }
    );
    let release = intent(EditionScope::Release {
        service_id: 2,
        provider_release_id: "fixed".into(),
    });
    assert!(matches!(
        select_edition(&release, DiscoveryCoverage::Complete, &[fixed]),
        EditionDecision::Selected { .. }
    ));
}
#[test]
fn quality_and_account_order_follow_verified_item() {
    let mut offered = candidate("fixed", Some("radio edit"), ReleaseKind::Unknown);
    offered.advertised_tier = Some(AudioTier::Lossy);
    let mut request = intent(EditionScope::Item(offered.item.clone()));
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Complete, &[offered.clone()]),
        EditionDecision::Rejected {
            reason: EditionRejection::QualityBelowFloor
        }
    );
    request.strict_quality = false;
    assert!(
        matches!(select_edition(&request, DiscoveryCoverage::Complete, &[offered.clone()]),
        EditionDecision::Selected { account, allowed_tier: AudioTier::Lossy, .. } if account.account_id == 12)
    );
    request.preferred_account_id = Some(13);
    assert!(
        matches!(select_edition(&request, DiscoveryCoverage::Complete, &[offered.clone()]),
        EditionDecision::Selected { account, .. } if account.account_id == 13)
    );
    offered.accounts[0].streaming_entitled = Some(0);
    request.preferred_account_id = None;
    assert!(
        matches!(select_edition(&request, DiscoveryCoverage::Complete, &[offered]),
        EditionDecision::Selected { account, .. } if account.account_id == 13)
    );
}
#[test]
fn paged_discovery_and_detail_calls_have_hard_limits() {
    let mut ledger = DiscoveryLedger::new(DiscoveryBudget {
        max_pages: 2,
        max_detail_calls: 1,
        max_candidates: 3,
    });
    assert!(ledger.observe_page(2, true));
    assert!(!ledger.observe_page(1, true));
    assert_eq!(ledger.coverage, DiscoveryCoverage::Partial);
    assert!(!ledger.observe_page(1, false));
    assert!(!ledger.reserve_detail(false));
    assert!(ledger.reserve_detail(true));
    assert!(!ledger.reserve_detail(true));
    ledger.fail();
    assert_eq!(ledger.coverage, DiscoveryCoverage::Failed);
}

#[test]
fn discovered_copies_prefer_the_library_release_over_catalogue_order() {
    let on = |id: &str, album: &str, kind: ReleaseKind| EditionCandidate {
        release_title: Some(album.to_string()),
        ..candidate(id, None, kind)
    };
    let request = intent(EditionScope::Discovered {
        release_title: Some("Supernature".into()),
    });
    let chosen =
        |coverage, pool: &[EditionCandidate]| match select_edition(&request, coverage, pool) {
            EditionDecision::Chosen { item, .. } => Some(item.service_track_id),
            _ => None,
        };
    let compilation = on("comp", "Now 62", ReleaseKind::Compilation);
    let single = on("single", "Number 1", ReleaseKind::Single);
    let reissue = on("deluxe", "Supernature (Deluxe Edition)", ReleaseKind::Album);
    let own = on("own", "Supernature", ReleaseKind::Unknown);

    let all = [compilation.clone(), single.clone(), reissue.clone(), own];
    assert_eq!(
        chosen(DiscoveryCoverage::Complete, &all).as_deref(),
        Some("own")
    );
    assert_eq!(
        chosen(DiscoveryCoverage::Complete, &all[..3]).as_deref(),
        Some("deluxe")
    );
    // Con cobertura parcial un release que no es recopilación sigue valiendo.
    assert_eq!(
        chosen(DiscoveryCoverage::Partial, &all[..2]).as_deref(),
        Some("single")
    );
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Complete, &[compilation]),
        EditionDecision::NeedsReview {
            reason: EditionRejection::AmbiguousSource
        }
    );
}

#[test]
fn a_compilation_is_chosen_only_without_a_library_release_and_with_full_coverage() {
    let request = intent(EditionScope::Discovered {
        release_title: None,
    });
    let pool = [candidate("comp", None, ReleaseKind::Compilation)];
    assert!(matches!(
        select_edition(&request, DiscoveryCoverage::Complete, &pool),
        EditionDecision::Chosen { .. }
    ));
    assert_eq!(
        select_edition(&request, DiscoveryCoverage::Partial, &pool),
        EditionDecision::NeedsReview {
            reason: EditionRejection::PartialCoverage
        }
    );
}

fn discovered(id: &str, release_title: &str, kind: ReleaseKind) -> EditionCandidate {
    let mut offered = candidate(id, None, kind);
    offered.release_title = Some(release_title.into());
    offered
}

fn discovered_choice(album: &str, pool: &[EditionCandidate]) -> Option<String> {
    let request = intent(EditionScope::Discovered {
        release_title: Some(album.into()),
    });
    match select_edition(&request, DiscoveryCoverage::Complete, pool) {
        EditionDecision::Chosen { item, .. } => Some(item.service_track_id),
        _ => None,
    }
}

/// #872: la copia del álbum del catálogo gana, y el estudio va antes que un
/// directo de festival aunque el directo llegue primero en la búsqueda.
#[test]
fn discovered_scope_prefers_the_catalog_album_then_studio_over_a_live_album() {
    let pool = [
        discovered(
            "live",
            "Arc Festival (Live at the Park)",
            ReleaseKind::Album,
        ),
        discovered("studio", "Other Studio LP", ReleaseKind::Album),
        discovered("catalog", "Original LP", ReleaseKind::Album),
    ];
    assert_eq!(
        discovered_choice("Original LP", &pool).as_deref(),
        Some("catalog")
    );
    assert_eq!(
        discovered_choice("Original LP", &pool[..2]).as_deref(),
        Some("studio")
    );
}

/// #872: el directo es el último recurso entre los lanzamientos del artista, y
/// no es un descarte si el catálogo mismo es un directo.
#[test]
fn discovered_scope_keeps_a_live_album_as_last_resort_or_when_the_catalog_is_live() {
    let pool = [discovered(
        "live",
        "Arc (Live at the Park)",
        ReleaseKind::Album,
    )];
    assert_eq!(
        discovered_choice("Original LP", &pool).as_deref(),
        Some("live")
    );
    let pool = [
        discovered("studio", "Original LP", ReleaseKind::Album),
        discovered("live", "Arc (Live at the Park)", ReleaseKind::Album),
    ];
    assert_eq!(
        discovered_choice("Arc (Live at the Park)", &pool).as_deref(),
        Some("live")
    );
}
