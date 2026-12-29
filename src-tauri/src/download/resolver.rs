//! Resolver único de descargas (carril WF-RES-01).
//!
//! Antes de este módulo, el preflight (`commands/queue.rs::evaluate_track_preflight`),
//! el worker (`worker.rs::resolve_effective_download_quality`) y los fallbacks del
//! orquestador (`download/orchestrator.rs::resolve_edition_identity_fallback`)
//! decidían por separado pista, servicio, cuenta y calidad, cada uno con sus
//! propias reglas y sus propios techos. El resultado era un preflight que
//! prometía un candidato mientras la descarga intentaba otro, y un techo de
//! calidad que existía dos veces.
//!
//! `resolve_download_plan` calcula UNA decisión verificable: pista/edición,
//! servicio, cuenta concreta, `service_track_id`, calidad permitida y la
//! secuencia ordenada de alternativas.
//!
//! Reglas que este módulo NO reinterpreta:
//!
//! - El orden de cuentas es el de `commands::accounts::get_service_fallback_account_ids`
//!   (`accounts.rs:488-717`): inválidas al final, `sí > desconocido > no` en
//!   entitlement, activas primero, más nuevas primero. `streaming_entitled = -1`
//!   sigue siendo candidato, nunca una garantía.
//! - La calidad efectiva es el mínimo entre solicitud y techos, usando los
//!   mismos helpers que el worker (`commands::settings::*`).
//! - La identidad de edición se fija por `track_sources (service_id,
//!   service_track_id)`; cruzar servicios solo con la jerarquía de equivalencia
//!   del orquestador (ISRC validado, controles de edición/duración, ambigüedad
//!   falla cerrada). `SongLink` nunca es prueba de audio descargable.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::download::entitlements::{self, TrackEvidence};
use crate::download::identity::{release_title_is_live, same_release_title};
use syncify_core_domain::metadata::title_matches;

/// ED-03's bounded discovery policy. Adapters may feed observations, but this
/// pure accumulator never fetches pages or interprets a single page as complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryBudget {
    pub max_pages: usize,
    pub max_detail_calls: usize,
    pub max_candidates: usize,
}

impl DiscoveryBudget {
    pub const DEFAULT: Self = Self {
        max_pages: 4,
        max_detail_calls: 12,
        max_candidates: 100,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiscoveryCoverage {
    Complete,
    Partial,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryLedger {
    pub budget: DiscoveryBudget,
    pub pages: usize,
    pub detail_calls: usize,
    pub candidates: usize,
    pub coverage: DiscoveryCoverage,
}

impl DiscoveryLedger {
    pub fn new(budget: DiscoveryBudget) -> Self {
        Self {
            budget,
            pages: 0,
            detail_calls: 0,
            candidates: 0,
            coverage: DiscoveryCoverage::Partial,
        }
    }

    /// `has_next` must come from the provider's actual pagination response.
    pub fn observe_page(&mut self, count: usize, has_next: bool) -> bool {
        if self.coverage != DiscoveryCoverage::Partial {
            return false;
        }
        if self.pages >= self.budget.max_pages
            || count > self.budget.max_candidates.saturating_sub(self.candidates)
        {
            return false;
        }
        self.pages += 1;
        self.candidates += count;
        self.coverage = if has_next {
            DiscoveryCoverage::Partial
        } else {
            DiscoveryCoverage::Complete
        };
        has_next
            && self.pages < self.budget.max_pages
            && self.candidates < self.budget.max_candidates
    }

    pub fn reserve_detail(&mut self, plausible: bool) -> bool {
        if !plausible
            || self.coverage == DiscoveryCoverage::Failed
            || self.detail_calls >= self.budget.max_detail_calls
        {
            return false;
        }
        self.detail_calls += 1;
        true
    }

    pub fn fail(&mut self) {
        self.coverage = DiscoveryCoverage::Failed;
    }
}

/// ED-01 evidence is deliberately not a boolean: missing provider data is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Evidence<T> {
    Unknown,
    Observed(T),
    Verified(T),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingEvidence {
    pub musicbrainz_recording_id: Evidence<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseEvidence {
    pub provider_release_id: Evidence<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderItemEvidence {
    pub service_id: i64,
    pub service_track_id: String,
    pub release: ReleaseEvidence,
    pub recording: RecordingEvidence,
}

/// A typed lock carries the exact provider item, not a search phrase or ISRC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderItemLock {
    pub service_id: i64,
    pub service_track_id: String,
    pub provider_release_id: Option<String>,
}

/// ED-03 selector inputs. None is unknown, not a negative observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditionFacts {
    pub isrc: Option<String>,
    pub qualified_title: Option<String>,
    pub artist: Option<String>,
    pub duration_ms: Option<u64>,
    pub declared_version: Option<String>,
    pub confirmed_version: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditionScope {
    Item(ProviderItemLock),
    Release {
        service_id: i64,
        provider_release_id: String,
    },
    Recording(EditionFacts),
    /// #664: copias halladas en un catálogo cuya identidad el llamador ya probó
    /// (`download::identity`). Solo falta decidir la edición. `release_title` es
    /// el álbum que la biblioteca da a la pista.
    Discovered {
        release_title: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseKind {
    Album,
    /// #830: un EP va antes que un sencillo al elegir el lanzamiento original.
    Ep,
    Single,
    Compilation,
    #[default]
    Unknown,
}

impl ReleaseKind {
    /// Álbum, EP o sencillo: un lanzamiento del propio artista, no una
    /// recopilación ni un tipo desconocido.
    pub fn is_artist_release(self) -> bool {
        matches!(self, Self::Album | Self::Ep | Self::Single)
    }

    /// Clasificación positiva a partir de lo que declara la API: el tipo del
    /// release o un artista de álbum «Various Artists». Sin eso es `Unknown`;
    /// ni el número de pistas ni las colaboraciones prueban nada (ADR-0003).
    pub fn from_provider_evidence(
        release_type: Option<&str>,
        release_artist: Option<&str>,
    ) -> Self {
        if release_artist.is_some_and(syncify_core_domain::metadata::is_various_artists_variant) {
            return Self::Compilation;
        }
        match release_type.map(str::trim) {
            Some(t) if t.eq_ignore_ascii_case("compilation") => Self::Compilation,
            Some(t) if t.eq_ignore_ascii_case("ep") => Self::Ep,
            Some(t) if t.eq_ignore_ascii_case("single") => Self::Single,
            Some(t) if t.eq_ignore_ascii_case("album") => Self::Album,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditionCandidate {
    pub item: ProviderItemLock,
    pub facts: EditionFacts,
    /// Verified only when fetched from the provider's release relationship.
    pub verified_release_id: Option<String>,
    pub release_kind: ReleaseKind,
    /// Título del release según el proveedor.
    pub release_title: Option<String>,
    pub available: bool,
    pub advertised_tier: Option<AudioTier>,
    /// Already ordered by the existing account policy, never reordered here.
    pub accounts: Vec<CandidateAccount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditionSelectionIntent {
    pub scope: EditionScope,
    /// Optional trusted metadata for the selected item or release. None means
    /// unknown, not consent to bypass contradictory provider observations.
    pub reference_facts: Option<EditionFacts>,
    pub preferred_account_id: Option<i64>,
    pub strict_quality: bool,
    pub minimum_tier: AudioTier,
    pub replacement_authorized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditionRejection {
    ItemLockMismatch,
    ReleaseMismatch,
    RecordingConflict,
    MissingEvidence,
    AmbiguousSource,
    PartialCoverage,
    Unavailable,
    QualityBelowFloor,
    NoAccount,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EditionDecision {
    Selected {
        item: ProviderItemLock,
        account: CandidateAccount,
        allowed_tier: AudioTier,
        advertised_tier: AudioTier,
        evidence_score: u8,
        policy_version: u32,
    },
    /// Edición elegida para un alcance `Discovered`: la cuenta y la calidad las
    /// decide después el plan de descarga.
    Chosen {
        item: ProviderItemLock,
        policy_version: u32,
    },
    NeedsReview {
        reason: EditionRejection,
    },
    Rejected {
        reason: EditionRejection,
    },
}

pub const EDITION_POLICY_VERSION: u32 = 1;
/// Identity tolerance: max(1500ms, 1% of the reference duration).
pub fn duration_tolerance_ms(reference_ms: u64) -> u64 {
    1_500_u64.max(reference_ms / 100)
}

fn normalized_isrc(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect()
}

fn evidence_equal(a: &Option<String>, b: &Option<String>) -> Option<bool> {
    Some(a.as_ref()?.trim().eq_ignore_ascii_case(b.as_ref()?.trim()))
}

fn contradicts(reference: &EditionFacts, offered: &EditionFacts) -> bool {
    if reference
        .isrc
        .as_deref()
        .zip(offered.isrc.as_deref())
        .is_some_and(|(a, b)| normalized_isrc(a) != normalized_isrc(b))
    {
        return true;
    }
    if [
        evidence_equal(&reference.qualified_title, &offered.qualified_title),
        evidence_equal(&reference.artist, &offered.artist),
        evidence_equal(&reference.confirmed_version, &offered.confirmed_version),
    ]
    .contains(&Some(false))
    {
        return true;
    }
    reference
        .duration_ms
        .zip(offered.duration_ms)
        .is_some_and(|(a, b)| a.abs_diff(b) > duration_tolerance_ms(a))
}

fn corroborated(reference: &EditionFacts, offered: &EditionFacts) -> bool {
    reference
        .isrc
        .as_deref()
        .zip(offered.isrc.as_deref())
        .is_some_and(|(a, b)| {
            !normalized_isrc(a).is_empty() && normalized_isrc(a) == normalized_isrc(b)
        })
        && evidence_equal(&reference.qualified_title, &offered.qualified_title) == Some(true)
        && evidence_equal(&reference.artist, &offered.artist) == Some(true)
        && reference
            .duration_ms
            .zip(offered.duration_ms)
            .is_some_and(|(a, b)| a.abs_diff(b) <= duration_tolerance_ms(a))
        && reference.confirmed_version.is_some()
        && evidence_equal(&reference.confirmed_version, &offered.confirmed_version) == Some(true)
}

fn tier_rank(tier: AudioTier) -> u8 {
    match tier {
        AudioTier::HiRes => 3,
        AudioTier::Lossless => 2,
        AudioTier::Lossy => 1,
    }
}

/// ED-03 entre copias de identidad ya probada: primero el release de la
/// biblioteca, después una reedición suya, después cualquier release que no sea
/// recopilación; a igualdad manda el orden de entrada. Una recopilación ajena al
/// álbum de la biblioteca no se descarga sola (#574). #872: un directo va detrás
/// del estudio salvo que el álbum de la biblioteca sea él mismo un directo.
fn select_discovered(
    release_title: Option<&str>,
    coverage: DiscoveryCoverage,
    candidates: &[EditionCandidate],
) -> EditionDecision {
    let release_title = release_title.map(str::trim).filter(|t| !t.is_empty());
    let rank = |candidate: &EditionCandidate| -> Option<u8> {
        let offered = candidate.release_title.as_deref().unwrap_or_default();
        if release_title.is_some_and(|want| same_release_title(want, offered)) {
            return Some(0);
        }
        if candidate.release_kind == ReleaseKind::Compilation {
            return release_title.is_none().then_some(3);
        }
        if release_title_is_live(offered) && !release_title.is_some_and(release_title_is_live) {
            return Some(4);
        }
        if release_title.is_some_and(|want| title_matches(want, offered)) {
            return Some(1);
        }
        Some(2)
    };
    let best = candidates
        .iter()
        .filter(|candidate| candidate.available)
        .filter_map(|candidate| rank(candidate).map(|rank| (rank, candidate)))
        .min_by_key(|(rank, _)| *rank);
    match best {
        // Con la búsqueda a medias no se sabe que no exista un álbum.
        Some((3 | 4, _)) if coverage != DiscoveryCoverage::Complete => {
            EditionDecision::NeedsReview {
                reason: EditionRejection::PartialCoverage,
            }
        }
        Some((_, candidate)) => EditionDecision::Chosen {
            item: candidate.item.clone(),
            policy_version: EDITION_POLICY_VERSION,
        },
        None => EditionDecision::NeedsReview {
            reason: EditionRejection::AmbiguousSource,
        },
    }
}

/// Pure ED-03 selection. No SQL/network. Production uses the `Discovered` scope
/// (`download::edition_gate`); the locked scopes stay for ED-04.
/// A declared version never substitutes for a confirmed version.
pub fn select_edition(
    intent: &EditionSelectionIntent,
    coverage: DiscoveryCoverage,
    candidates: &[EditionCandidate],
) -> EditionDecision {
    if let EditionScope::Discovered { release_title } = &intent.scope {
        return select_discovered(release_title.as_deref(), coverage, candidates);
    }
    if coverage != DiscoveryCoverage::Complete {
        return EditionDecision::NeedsReview {
            reason: EditionRejection::PartialCoverage,
        };
    }
    let mut eligible = Vec::new();
    let mut conflict = false;
    let mut release_conflict = false;
    let mut lock_mismatch = false;
    for candidate in candidates {
        let identity = match &intent.scope {
            EditionScope::Item(lock) => {
                if candidate.item.service_id != lock.service_id
                    || candidate.item.service_track_id != lock.service_track_id
                {
                    lock_mismatch = true;
                    continue;
                }
                if let Some(release) = lock.provider_release_id.as_deref() {
                    if candidate.verified_release_id.as_deref() != Some(release) {
                        release_conflict = true;
                        continue;
                    }
                } else if intent.reference_facts.is_none() {
                    // An item ID without corroborating observations is a lock,
                    // not evidence that the observed metadata is compatible.
                    continue;
                }
                if intent
                    .reference_facts
                    .as_ref()
                    .is_some_and(|facts| contradicts(facts, &candidate.facts))
                {
                    conflict = true;
                    continue;
                }
                if intent
                    .reference_facts
                    .as_ref()
                    .is_some_and(|facts| !corroborated(facts, &candidate.facts))
                {
                    continue;
                }
                true
            }
            EditionScope::Release {
                service_id,
                provider_release_id,
            } => {
                if candidate.item.service_id != *service_id {
                    continue;
                }
                if candidate.verified_release_id.as_deref() != Some(provider_release_id.as_str()) {
                    release_conflict = true;
                    continue;
                }
                if let Some(reference) = intent.reference_facts.as_ref() {
                    if reference
                        .track_number
                        .zip(candidate.facts.track_number)
                        .is_some_and(|(a, b)| a != b)
                        || reference
                            .disc_number
                            .zip(candidate.facts.disc_number)
                            .is_some_and(|(a, b)| a != b)
                    {
                        conflict = true;
                        continue;
                    }
                }
                if intent
                    .reference_facts
                    .as_ref()
                    .is_some_and(|facts| contradicts(facts, &candidate.facts))
                {
                    conflict = true;
                    continue;
                }
                if intent
                    .reference_facts
                    .as_ref()
                    .is_some_and(|facts| !corroborated(facts, &candidate.facts))
                {
                    continue;
                }
                true
            }
            EditionScope::Recording(reference) => {
                if contradicts(reference, &candidate.facts) {
                    conflict = true;
                    continue;
                }
                if !corroborated(reference, &candidate.facts) {
                    continue;
                }
                true
            }
            // Resuelto arriba por `select_discovered`.
            EditionScope::Discovered { .. } => false,
        };
        if identity {
            eligible.push(candidate);
        }
    }
    if eligible.is_empty() {
        return EditionDecision::NeedsReview {
            reason: if conflict {
                EditionRejection::RecordingConflict
            } else if release_conflict {
                EditionRejection::ReleaseMismatch
            } else if lock_mismatch {
                EditionRejection::ItemLockMismatch
            } else {
                EditionRejection::MissingEvidence
            },
        };
    }
    if matches!(intent.scope, EditionScope::Item(_)) && eligible.len() != 1 {
        return EditionDecision::NeedsReview {
            reason: EditionRejection::AmbiguousSource,
        };
    }
    if matches!(intent.scope, EditionScope::Recording(_)) && eligible.len() > 1 {
        // A positive album/single classification is a preference only after
        // identity corroboration; distinct releases remain material ambiguity.
        let non_compilation = eligible
            .iter()
            .filter(|c| c.release_kind.is_artist_release())
            .count();
        if non_compilation != 1 {
            return EditionDecision::NeedsReview {
                reason: EditionRejection::AmbiguousSource,
            };
        }
        // Recording-only intent never silently promotes edition preference
        // into permission to replace a materially different release.
        if !intent.replacement_authorized {
            return EditionDecision::NeedsReview {
                reason: EditionRejection::AmbiguousSource,
            };
        }
        eligible.retain(|c| c.release_kind.is_artist_release());
    }
    if eligible.len() != 1 {
        return EditionDecision::NeedsReview {
            reason: EditionRejection::AmbiguousSource,
        };
    }
    // A contradicting candidate cannot disqualify a corroborated version on
    // recording-only search, but for a concrete release/item it is material.
    if conflict && !matches!(intent.scope, EditionScope::Recording(_)) {
        return EditionDecision::NeedsReview {
            reason: EditionRejection::RecordingConflict,
        };
    }
    let candidate = eligible[0];
    if !candidate.available {
        return EditionDecision::Rejected {
            reason: EditionRejection::Unavailable,
        };
    }
    let Some(tier) = candidate.advertised_tier else {
        return EditionDecision::NeedsReview {
            reason: EditionRejection::MissingEvidence,
        };
    };
    if intent.strict_quality && tier_rank(tier) < tier_rank(intent.minimum_tier) {
        return EditionDecision::Rejected {
            reason: EditionRejection::QualityBelowFloor,
        };
    }
    let allowed_tier = if tier_rank(tier) < tier_rank(intent.minimum_tier) {
        tier
    } else {
        intent.minimum_tier
    };
    let account_usable = |a: &&CandidateAccount| a.is_active && a.streaming_entitled != Some(0);
    let account = intent
        .preferred_account_id
        .and_then(|id| {
            candidate
                .accounts
                .iter()
                .filter(account_usable)
                .find(|a| a.account_id == id)
        })
        .or_else(|| candidate.accounts.iter().find(account_usable));
    let Some(account) = account else {
        return EditionDecision::Rejected {
            reason: EditionRejection::NoAccount,
        };
    };
    let evidence_score = match &intent.scope {
        EditionScope::Item(_) => {
            if intent.reference_facts.is_some() {
                100
            } else {
                80
            }
        }
        EditionScope::Release { .. } => {
            if intent.reference_facts.is_some() {
                95
            } else {
                75
            }
        }
        EditionScope::Recording(_) | EditionScope::Discovered { .. } => 90,
    };
    EditionDecision::Selected {
        item: candidate.item.clone(),
        account: account.clone(),
        allowed_tier,
        advertised_tier: tier,
        evidence_score,
        policy_version: EDITION_POLICY_VERSION,
    }
}

/// Future queue/plan identity contract, deliberately separate from the active
/// DownloadIntent/DownloadPlan until ED-02/03/04 validate their IPC boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditionIntentPlan {
    pub original: ProviderItemLock,
    pub selected: ProviderItemLock,
    pub replacement_authorized: bool,
}

impl EditionIntentPlan {
    pub fn preserves_lock(&self) -> bool {
        self.replacement_authorized || self.original == self.selected
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditionBridgeOutcome {
    Linked { item_id: i64, track_source_id: i64 },
    NeedsReview { reason: &'static str },
}

/// ED-01 opt-in bridge; never called by the active selector. Both ledgers are
/// updated together or not at all. Existing conflicting identities are audited,
/// not reassigned, and an unknown match is never promoted to verified.
pub async fn bridge_provider_item(
    db: &SqlitePool,
    track_id: i64,
    item: &ProviderItemLock,
    provenance: &str,
) -> Result<EditionBridgeOutcome, sqlx::Error> {
    if track_id <= 0
        || item.service_id <= 0
        || item.service_track_id.trim().is_empty()
        || item.service_track_id != item.service_track_id.trim()
        || provenance.trim().is_empty()
    {
        return Ok(EditionBridgeOutcome::NeedsReview {
            reason: "invalid_identity",
        });
    }
    let mut tx = db.begin().await?;
    let collisions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM track_sources WHERE service_id = ? AND service_track_id = ? AND track_id != ?",
    )
    .bind(item.service_id).bind(&item.service_track_id).bind(track_id)
    .fetch_one(&mut *tx).await?;
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM edition_legacy_collisions WHERE service_id = ? AND service_track_id = ?",
    )
    .bind(item.service_id).bind(&item.service_track_id)
    .fetch_one(&mut *tx).await?;
    let already: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM edition_provider_items WHERE service_id = ? AND service_track_id = ?",
    )
    .bind(item.service_id)
    .bind(&item.service_track_id)
    .fetch_optional(&mut *tx)
    .await?;
    if collisions > 0
        || audited > 0
        || already.is_some()
            && sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM edition_item_tracks WHERE item_id = ? AND track_id != ?",
            )
            .bind(already)
            .bind(track_id)
            .fetch_one(&mut *tx)
            .await?
                > 0
    {
        return Ok(EditionBridgeOutcome::NeedsReview {
            reason: "identity_collision",
        });
    }
    // Existing legacy mapping for this track must be unique; never silently
    // replace the UNIQUE(track_id,service_id) source of the old resolver.
    let existing = sqlx::query(
        "SELECT id, service_track_id FROM track_sources WHERE track_id = ? AND service_id = ?",
    )
    .bind(track_id)
    .bind(item.service_id)
    .fetch_optional(&mut *tx)
    .await?;
    if existing
        .as_ref()
        .is_some_and(|row| row.get::<String, _>("service_track_id") != item.service_track_id)
    {
        return Ok(EditionBridgeOutcome::NeedsReview {
            reason: "legacy_slot_occupied",
        });
    }
    let release_id = if let Some(release) = item.provider_release_id.as_deref() {
        if release.trim().is_empty() || release != release.trim() {
            return Ok(EditionBridgeOutcome::NeedsReview {
                reason: "invalid_release",
            });
        }
        sqlx::query("INSERT INTO edition_releases(service_id, provider_release_id, evidence_status, provenance) VALUES (?, ?, 'observed', ?) ON CONFLICT(service_id, provider_release_id) DO NOTHING")
            .bind(item.service_id).bind(release).bind(provenance).execute(&mut *tx).await?;
        Some(
            sqlx::query_scalar::<_, i64>(
                "SELECT id FROM edition_releases WHERE service_id = ? AND provider_release_id = ?",
            )
            .bind(item.service_id)
            .bind(release)
            .fetch_one(&mut *tx)
            .await?,
        )
    } else {
        None
    };
    if let Some(id) = already {
        let stored: Option<i64> =
            sqlx::query_scalar("SELECT release_id FROM edition_provider_items WHERE id = ?")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if stored.is_some() && release_id.is_some() && stored != release_id {
            return Ok(EditionBridgeOutcome::NeedsReview {
                reason: "release_collision",
            });
        }
    }
    sqlx::query("INSERT INTO edition_provider_items(service_id, service_track_id, release_id, provenance) VALUES (?, ?, ?, ?) ON CONFLICT(service_id, service_track_id) DO NOTHING")
        .bind(item.service_id).bind(&item.service_track_id).bind(release_id).bind(provenance)
        .execute(&mut *tx).await?;
    let item_id: i64 = sqlx::query_scalar(
        "SELECT id FROM edition_provider_items WHERE service_id = ? AND service_track_id = ?",
    )
    .bind(item.service_id)
    .bind(&item.service_track_id)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(release_id) = release_id {
        sqlx::query(
            "UPDATE edition_provider_items SET release_id = ? WHERE id = ? AND release_id IS NULL",
        )
        .bind(release_id)
        .bind(item_id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("INSERT INTO edition_item_tracks(item_id, track_id, validation_status, provenance) VALUES (?, ?, 'unknown', ?) ON CONFLICT(item_id,track_id) DO NOTHING")
        .bind(item_id).bind(track_id).bind(provenance).execute(&mut *tx).await?;
    let track_source_id = if let Some(row) = existing {
        row.get::<i64, _>("id")
    } else {
        sqlx::query(
            "INSERT INTO track_sources(track_id,service_id,service_track_id) VALUES (?,?,?)",
        )
        .bind(track_id)
        .bind(item.service_id)
        .bind(&item.service_track_id)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid()
    };
    tx.commit().await?;
    Ok(EditionBridgeOutcome::Linked {
        item_id,
        track_source_id,
    })
}

use syncify_core_domain::quality::{classify_audio_tier, AudioTier};

/// Tope de candidatos que un plan puede cargar. Una `track_sources` con muchos
/// servicios no puede producir una racha de reintentos sin acotar.
pub const MAX_PLAN_CANDIDATES: usize = 12;

/// Tope de destinos (servicios con adaptador) que un plan puede considerar por
/// pista. Evita recorrer todos los servicios del catálogo.
pub const MAX_PLAN_DESTINATIONS: usize = 3;

/// Tope de cuentas por destino dentro de un plan. La preferencia es blanda,
/// pero no puede convertirse en un sondeo de todas las cuentas del servicio.
pub const MAX_ACCOUNTS_PER_DESTINATION: usize = 2;

/// Tope de rondas de re-resolución tras un intento fallido.
pub const MAX_RE_RESOLUTIONS: u32 = 4;

/// Identidad de la edición elegida: la fila concreta de `track_sources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateIdentity {
    /// `track_sources.id` de la fila que fija esta edición.
    pub track_source_id: i64,
    /// `tracks.id` canónico de la pista.
    pub canonical_track_id: i64,
    /// ISRC de la pista, cuando existe.
    pub isrc: Option<String>,
}

/// Cuenta concreta, con el estado de entitlement que justifica su posición.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateAccount {
    pub account_id: i64,
    pub is_active: bool,
    /// `accounts.streaming_entitled`: 1 (sí) / 0 (no) / -1 (desconocido). Se
    /// conserva tal cual: un flag ausente no es evidencia de «no».
    pub streaming_entitled: Option<i64>,
}

/// Un candidato del plan: edición, servicio y cuenta concreta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanCandidate {
    pub service_id: i64,
    /// `services.name` en minúsculas ('qobuz', 'tidal', ...).
    pub service_name: String,
    /// `track_sources.service_track_id` de esta edición.
    pub service_track_id: String,
    /// Tier físico anunciado por `track_sources`.
    pub candidate_tier: AudioTier,
    pub identity: CandidateIdentity,
    /// Cuenta concreta para este candidato, cuando el servicio resuelve cuentas.
    pub account: Option<CandidateAccount>,
    /// Cuentas hermanas del MISMO servicio y la MISMA pista, en el orden que ya
    /// decidió `get_service_fallback_account_ids`. Nunca se reordenan aquí.
    pub sibling_accounts: Vec<CandidateAccount>,
    /// Clave de orden: `service_preferences.priority` (999 cuando no hay fila).
    pub service_priority: Option<i64>,
    /// Clave de orden: `track_sources.quality_score`.
    pub quality_score: Option<i64>,
    /// Clave de orden: `track_sources.bit_depth`.
    pub bit_depth: Option<i64>,
}

/// Calidad permitida para un candidato, ya bajo los techos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedQuality {
    /// Etiqueta que se entrega aguas abajo, ya recortada.
    pub effective: String,
    /// Etiqueta de lo que anuncia la fila de origen.
    pub candidate: String,
    /// `true` cuando la etiqueta efectiva quedó por debajo de la solicitada.
    pub clamped: bool,
}

/// UN plan de descarga: pista/edición, servicio, cuenta concreta,
/// `service_track_id`, calidad permitida y secuencia de alternativas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadPlan {
    pub canonical_track_id: i64,
    /// Alternativas ordenadas: índice 0 es la primaria.
    pub candidates: Vec<PlanCandidate>,
    /// Calidad efectiva del candidato primario, bajo el techo aplicado.
    pub quality: ResolvedQuality,
    pub strict_quality: bool,
    pub allow_fallback: bool,
}

impl DownloadPlan {
    /// Candidato primario (siempre `candidates[0]` cuando existe).
    pub fn primary(&self) -> Option<&PlanCandidate> {
        self.candidates.first()
    }
}

/// Por qué falló el intento anterior, para poder clasificarlo, excluir ESE
/// intento y volver a resolver en lugar de repetirlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReResolutionTrigger {
    /// Qobuz entregó un preview de 30 s en vez del flujo completo.
    QobuzPreview,
    /// El proveedor dice que esta edición no existe (404 / not found / stale).
    NotFound,
    /// Problema de credenciales de la cuenta/servicio usado (401/403/RequiresAuth).
    RequiresAuth,
    /// Fallo de transporte que agotó reintentos; otro intento puede funcionar.
    TransientFailure,
    /// La cuenta/región rechazó este ítem concreto (entitlement de región).
    RegionRestricted,
    /// El fichero recibido está físicamente por debajo de la calidad permitida.
    PhysicalQualityInsufficient,
}

/// Lo que el usuario pidió en esta descarga.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadIntent {
    /// `tracks.id` canónico del ítem a resolver.
    pub canonical_track_id: i64,
    /// Servicio pedido explícitamente ('qobuz', 'tidal', ...).
    ///
    /// Es el lock histórico de la fila de cola: con `allow_fallback = false`
    /// restringe la entrega a ese servicio. La preferencia de destino del job
    /// viaja en `destination_service`; no son el mismo selector.
    pub requested_service: Option<String>,
    /// Destino preferido del job ('qobuz', 'tidal', ...). Ordena sin encerrar:
    /// con `allow_fallback = true` el resto de destinos sigue disponible.
    pub destination_service: Option<String>,
    /// Fuente de biblioteca del job (informativa). No filtra destinos: la
    /// fuente dice de dónde salió la pista, no quién puede servirla.
    pub source_service: Option<String>,
    /// Calidad pedida: etiqueta de cola ('hires'/'lossless'/'high'/'any') o
    /// cualquier grafía estilo API.
    pub requested_quality: Option<String>,
    /// Modo estricto: prohíbe degradar la calidad.
    pub strict_quality: bool,
    /// Permiso para cambiar de edición/servicio tras agotar las hermanas.
    pub allow_fallback: bool,
    /// `track_sources.id` de la edición fijada, cuando el llamador la conoce.
    pub locked_track_source_id: Option<i64>,
    /// Cuenta preferida explícita: se coloca primera si es válida.
    pub preferred_account_id: Option<i64>,
}

impl Default for DownloadIntent {
    fn default() -> Self {
        Self {
            canonical_track_id: 0,
            requested_service: None,
            destination_service: None,
            source_service: None,
            requested_quality: None,
            strict_quality: false,
            allow_fallback: true,
            locked_track_source_id: None,
            preferred_account_id: None,
        }
    }
}

/// Combinaciones que NUNCA deben reintentarse.
///
/// La clave de la exclusión de cuenta lleva también el `canonical_track_id`: un
/// preview o un 401 es una observación de pista + cuenta + calidad, NO un
/// veredicto sobre el plan de la cuenta (plan §1.4). Excluir la cuenta solo para
/// esta pista evita que un fallo aislado la descalifique para el resto del lote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResolutionExclusions {
    /// (service_id, service_track_id) ya probados y descartados.
    pub excluded_identities: Vec<(i64, String)>,
    /// (canonical_track_id, service_id, account_id) ya probados y descartados
    /// para ESTA pista.
    pub excluded_accounts: Vec<(i64, i64, i64)>,
}

impl ResolutionExclusions {
    pub fn excludes_identity(&self, service_id: i64, service_track_id: &str) -> bool {
        self.excluded_identities
            .iter()
            .any(|(sid, tid)| *sid == service_id && tid == service_track_id)
    }

    /// ¿Está esta cuenta descartada para la pista indicada?
    pub fn excludes_account(
        &self,
        canonical_track_id: i64,
        service_id: i64,
        account_id: i64,
    ) -> bool {
        self.excluded_accounts.iter().any(|(tid, sid, aid)| {
            *tid == canonical_track_id && *sid == service_id && *aid == account_id
        })
    }

    /// Une otra lista de exclusiones sin duplicar entradas.
    pub fn merge(&mut self, other: &ResolutionExclusions) {
        for id in &other.excluded_identities {
            if !self.excluded_identities.contains(id) {
                self.excluded_identities.push(id.clone());
            }
        }
        for acc in &other.excluded_accounts {
            if !self.excluded_accounts.contains(acc) {
                self.excluded_accounts.push(*acc);
            }
        }
    }
}

/// Por qué una resolución no produjo ningún candidato.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ResolutionError {
    /// No hay ninguna fila de `track_sources` utilizable.
    NoDownloadableSource { reason: String },
    /// No hay ninguna cuenta con credenciales resolubles para el servicio.
    NoActiveAccount { service_name: String },
    /// La pista solo tiene fuentes de catálogo (Spotify/Apple Music) y ningún
    /// destino con adaptador. Se omite; no es un fallo de descarga.
    NoProvider { reason: String },
    /// Hay una fuente descargable, pero ninguna cuenta del servicio puede
    /// enrutarla (desactivada, sin sesión o con la suscripción vencida). El
    /// motivo nombra el servicio y la causa; no es «solo catálogo».
    NoUsableAccount {
        service_name: String,
        reason: String,
    },
    /// Varias ediciones compiten y la política falla cerrada.
    AmbiguousSource { reason: String },
    /// La calidad del candidato no cumple el modo estricto.
    RejectedQuality {
        reason: String,
        service_name: String,
        service_track_id: String,
    },
    /// Error de base de datos leyendo la decisión.
    DatabaseError { reason: String },
}

/// Registro libre de credenciales de la decisión que corrió.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolutionLog {
    pub canonical_track_id: i64,
    /// Posición en la lista de candidatos que corrió (0 = primaria).
    pub attempt_index: usize,
    pub service_name: String,
    pub service_track_id: String,
    /// Id de cuenta, cuando el plan resolvió una. Sin token ni credenciales.
    pub account_id: Option<i64>,
    pub effective_quality: String,
    pub candidate_tier: String,
    pub strict_quality: bool,
    pub allow_fallback: bool,
    /// Relleno cuando este intento vino de una re-resolución.
    pub re_resolution: Option<ReResolutionTrigger>,
}

impl DownloadPlan {
    /// Registro de la decisión efectiva, sin credenciales.
    pub fn log(&self, attempt_index: usize) -> Option<ResolutionLog> {
        let candidate = self.candidates.get(attempt_index)?;
        Some(ResolutionLog {
            canonical_track_id: self.canonical_track_id,
            attempt_index,
            service_name: candidate.service_name.clone(),
            service_track_id: candidate.service_track_id.clone(),
            account_id: candidate.account.as_ref().map(|a| a.account_id),
            effective_quality: self.quality.effective.clone(),
            candidate_tier: candidate.candidate_tier.as_str().to_string(),
            strict_quality: self.strict_quality,
            allow_fallback: self.allow_fallback,
            re_resolution: None,
        })
    }
}

/// Fila de `track_sources` tal como la lee el resolutor.
#[derive(sqlx::FromRow)]
struct SourceRow {
    id: i64,
    service_id: i64,
    service_name: String,
    service_track_id: String,
    format: Option<String>,
    bit_depth: Option<i64>,
    sample_rate: Option<i64>,
    quality_score: Option<i64>,
    available: Option<i64>,
    availability_status: Option<String>,
    supports_download: Option<i64>,
    service_priority: Option<i64>,
    isrc: Option<String>,
}

/// Fila de cuentas, con las mismas columnas que lee
/// `get_service_fallback_account_ids` (`accounts.rs:676-688`).
#[derive(Clone, sqlx::FromRow)]
struct AccountRow {
    id: i64,
    is_active: i64,
    credentials_invalid: Option<i64>,
    streaming_entitled: Option<i64>,
}

/// Mismo orden que `entitlement_rank` en `accounts.rs:488-493`:
/// 1 = sí, 0 = no, -1/ausente = desconocido (por encima de «no»).
fn entitlement_rank(value: Option<i64>) -> u8 {
    match value {
        Some(1) => 3,
        Some(0) => 1,
        _ => 2,
    }
}

/// 1 = válida, 0 = credenciales marcadas inválidas (van al final).
fn account_validity(row: &AccountRow) -> u8 {
    u8::from(row.credentials_invalid.unwrap_or(0) != 0)
}

/// Ordena cuentas con la política de `get_service_fallback_account_ids`
/// (`accounts.rs:690-717`) y las preferencias de D04:
/// inválidas al final; después preferida del job, preferida del servicio,
/// evidencia `granted` vigente, `sí > desconocido > no`, activas primero, más
/// nuevas primero. Una cuenta con `denied` vigente no entra en la lista.
fn rank_accounts(
    mut rows: Vec<AccountRow>,
    preferred_account_id: Option<i64>,
    service_preferred_account_id: Option<i64>,
    evidence: Option<(&TrackEvidence, &str)>,
) -> Vec<CandidateAccount> {
    // Una cuenta con las credenciales rechazadas no va de hermana de una sana:
    // su 401/403 taparía lo que la sana diga de la pista. Si no queda ninguna
    // sana se conserva la lista, y es el worker quien pausa el servicio.
    if rows.iter().any(|row| account_validity(row) == 0) {
        rows.retain(|row| account_validity(row) == 0);
    }
    rows.retain(|row| !evidence.is_some_and(|(facts, service)| facts.is_denied(service, row.id)));
    rows.sort_by(|a, b| {
        let preference_rank = |id: i64| {
            if Some(id) == preferred_account_id {
                0
            } else if Some(id) == service_preferred_account_id {
                1
            } else {
                2
            }
        };
        let evidence_rank = |id: i64| {
            if evidence.is_some_and(|(facts, service)| facts.is_granted(service, id)) {
                0
            } else {
                1
            }
        };
        account_validity(a)
            .cmp(&account_validity(b))
            .then_with(|| preference_rank(a.id).cmp(&preference_rank(b.id)))
            .then_with(|| evidence_rank(a.id).cmp(&evidence_rank(b.id)))
            .then_with(|| {
                entitlement_rank(b.streaming_entitled).cmp(&entitlement_rank(a.streaming_entitled))
            })
            .then_with(|| b.is_active.cmp(&a.is_active))
            .then_with(|| b.id.cmp(&a.id))
    });
    rows.into_iter()
        .map(|r| CandidateAccount {
            account_id: r.id,
            is_active: r.is_active != 0,
            streaming_entitled: r.streaming_entitled,
        })
        .collect()
}

/// ¿El mensaje nombra un 401/403 como número suelto? Un id de pista que lleve
/// esas cifras dentro (`142401376`) no es un status HTTP.
pub fn mentions_auth_status(error: &str) -> bool {
    error
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|token| token.trim_start_matches(|c: char| c.is_ascii_alphabetic()))
        .any(|token| token == "401" || token == "403")
}

/// Clasifica el mensaje de un proveedor en un motivo de re-resolución.
///
/// Devuelve `None` cuando NO debe dispararse una nueva resolución: cancelación
/// del usuario, o un fallo ya terminal. Nunca se extraen secretos: solo se
/// clasifica el texto.
pub fn classify_attempt_failure(error: &str) -> Option<ReResolutionTrigger> {
    if error.contains("Download cancelled")
        || error.contains("Download cancelled by user")
        || error.contains("operation was canceled")
    {
        return None;
    }

    if error.contains("QobuzPreviewPayload") {
        return Some(ReResolutionTrigger::QobuzPreview);
    }

    // Una edición cuyo id resuelve a OTRA grabación (ISRC duplicado en el
    // catálogo del proveedor; observado en vivo) es un problema de la EDICIÓN:
    // se excluye esa identidad y se re-resuelve, nunca se descarga audio ajeno.
    if error.contains("IdentityConflict") {
        return Some(ReResolutionTrigger::NotFound);
    }

    // Un fallo de TRANSPORTE no es veredicto de cuenta (misma regla que
    // `worker::classify_session_auth_failure`).
    if crate::worker::is_transport_failure(error) {
        return Some(ReResolutionTrigger::TransientFailure);
    }

    if error.contains("RegionRestricted")
        || error.contains("CountryNotAvailable")
        || error.contains("region not available")
    {
        return Some(ReResolutionTrigger::RegionRestricted);
    }

    // Un segmento DASH rechazado por el CDN (403 de una URL firmada) no es un
    // veredicto sobre la cuenta: una resolución nueva trae un manifiesto con
    // URLs firmadas nuevas. Antes de este caso, el 403 acababa en «reconecta
    // la cuenta» con la sesión válida.
    if error.contains("SegmentDownloadFailed") {
        return Some(ReResolutionTrigger::TransientFailure);
    }

    // Tidal tiene la pista en el catálogo pero no la sirve: es de la edición.
    if error.contains(syncify_tidal_downloader::ASSET_NOT_READY) {
        return Some(ReResolutionTrigger::NotFound);
    }

    if error.contains("RequiresAuth")
        || mentions_auth_status(error)
        || error.contains("authentication failed")
    {
        return Some(ReResolutionTrigger::RequiresAuth);
    }

    if error.contains("404")
        || error.contains("not found")
        || error.contains("NotFound")
        || error.contains("StaleSource")
        || error.contains("stale_404")
        || error.contains("not_found")
    {
        return Some(ReResolutionTrigger::NotFound);
    }

    if error.contains("InvalidAudioPayload")
        || error.contains("physical quality")
        || error.contains("below the minimum floor")
        || error.contains("quality floor")
    {
        return Some(ReResolutionTrigger::PhysicalQualityInsufficient);
    }

    None
}

/// Exclusiones que un intento fallido debe producir antes de re-resolver.
///
/// El (servicio, edición) fallido se excluye SIEMPRE: repetir la misma
/// combinación está prohibido. La CUENTA se excluye solo cuando la cuenta fue el
/// problema (auth/región) o cuando el proveedor entregó un preview, que es una
/// observación de pista + cuenta + calidad, no un veredicto universal del plan
/// de la cuenta (plan §1.4): esa cuenta sigue disponible para otras pistas.
pub fn exclusions_for_failure(
    trigger: ReResolutionTrigger,
    canonical_track_id: i64,
    service_id: i64,
    service_track_id: &str,
    account_id: Option<i64>,
) -> ResolutionExclusions {
    let mut ex = ResolutionExclusions::default();

    // La (edición, cuenta) que ya se probó es la unidad que no puede repetirse.
    // Excluir SIEMPRE la identidad haría imposible el hermano: el mismo
    // `service_track_id` con otra cuenta es justamente la re-resolución que la
    // política exige tras un preview o un 401. Por eso la identidad se excluye
    // solo cuando el problema es DE LA EDICIÓN; si el problema es de la cuenta,
    // se excluye la cuenta (para esta pista) y la edición sigue disponible.
    match trigger {
        ReResolutionTrigger::NotFound
        | ReResolutionTrigger::RegionRestricted
        | ReResolutionTrigger::PhysicalQualityInsufficient => {
            ex.excluded_identities
                .push((service_id, service_track_id.to_string()));
            if matches!(
                trigger,
                ReResolutionTrigger::RegionRestricted
                    | ReResolutionTrigger::PhysicalQualityInsufficient
            ) {
                if let Some(aid) = account_id {
                    ex.excluded_accounts
                        .push((canonical_track_id, service_id, aid));
                }
            }
        }
        // El preview y el 401 son hechos de pista + cuenta + calidad, no de la
        // edición: la edición sigue viva para la cuenta hermana (plan §4).
        ReResolutionTrigger::QobuzPreview | ReResolutionTrigger::RequiresAuth => {
            if let Some(aid) = account_id {
                ex.excluded_accounts
                    .push((canonical_track_id, service_id, aid));
            }
        }
        // Un fallo de transporte no implica nada: se marca la combinación
        // concreta para que el siguiente intento use otra cuenta.
        ReResolutionTrigger::TransientFailure => {
            if let Some(aid) = account_id {
                ex.excluded_accounts
                    .push((canonical_track_id, service_id, aid));
            }
        }
    }
    ex
}

/// Techo por servicio desde `quality_preferences.max_quality`. Una fila ausente
/// o con valor `inherit`/`global`/desconocido no añade techo (delega en el
/// techo global), exactamente como ya lo leía el worker.
fn service_cap_from_preferences(raw: Option<&str>) -> Option<u8> {
    crate::commands::settings::service_max_quality_rank(raw)
}

/// Fila de `track_sources` ya filtrada y con su tier calculado, antes de
/// consultar cuentas. Ordenar las filas primero permite acotar los destinos
/// ANTES de leer cuentas: nunca se recorren todas las cuentas de todos los
/// servicios por pista.
struct PreparedSource {
    row: SourceRow,
    tier: AudioTier,
}

/// Ordena destinos con la política de D04: destino preferido del job,
/// evidencia `granted` vigente, calidad, prioridad de servicio configurada,
/// `quality_score` y `bit_depth`. La edición fijada se coloca aparte antes de
/// esta ordenación.
fn rank_sources(
    sources: &mut [PreparedSource],
    preferred_destination: Option<&str>,
    evidence: &TrackEvidence,
) {
    sources.sort_by(|a, b| {
        if let Some(preferred) = preferred_destination {
            let a_preferred = a.row.service_name.eq_ignore_ascii_case(preferred);
            let b_preferred = b.row.service_name.eq_ignore_ascii_case(preferred);
            if a_preferred != b_preferred {
                return b_preferred.cmp(&a_preferred);
            }
        }

        let a_evidence = evidence.has_granted_service(&a.row.service_name);
        let b_evidence = evidence.has_granted_service(&b.row.service_name);
        if a_evidence != b_evidence {
            return b_evidence.cmp(&a_evidence);
        }

        b.tier
            .cmp(&a.tier)
            .then_with(|| {
                a.row
                    .service_priority
                    .unwrap_or(999)
                    .cmp(&b.row.service_priority.unwrap_or(999))
            })
            .then_with(|| {
                b.row
                    .quality_score
                    .unwrap_or(0)
                    .cmp(&a.row.quality_score.unwrap_or(0))
            })
            .then_with(|| {
                b.row
                    .bit_depth
                    .unwrap_or(0)
                    .cmp(&a.row.bit_depth.unwrap_or(0))
            })
            .then_with(|| a.row.id.cmp(&b.row.id))
    });
}

/// Conserva como máximo `MAX_PLAN_DESTINATIONS` servicios distintos, contando
/// cada servicio una sola vez. La lista ya viene ordenada por preferencia.
fn take_bounded_destinations(sources: Vec<PreparedSource>) -> Vec<PreparedSource> {
    let mut seen = HashSet::new();
    let mut kept = Vec::new();
    for source in sources {
        let service = source.row.service_name.to_ascii_lowercase();
        if seen.contains(&service) {
            kept.push(source);
            continue;
        }
        if seen.len() >= MAX_PLAN_DESTINATIONS {
            continue;
        }
        seen.insert(service);
        kept.push(source);
    }
    kept
}

/// S-04: servicios cuyas descargas el usuario apagó en Ajustes, en minúsculas.
pub async fn disabled_download_services(db: &SqlitePool) -> Result<HashSet<String>, sqlx::Error> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(crate::settings_defaults::DISABLED_DOWNLOAD_SERVICES_KEY)
        .fetch_optional(db)
        .await?;
    Ok(value
        .unwrap_or_default()
        .split(',')
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect())
}

/// [`disabled_download_services`] para quien no puede propagar el error: si la
/// lista no se puede leer, se avisa y no se descarta ningún servicio.
pub async fn disabled_download_services_or_none(db: &SqlitePool) -> HashSet<String> {
    disabled_download_services(db)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "[S-04] disabled download services unreadable");
            HashSet::new()
        })
}

/// Lee `track_sources`, filtra y ordena, y adjunta a cada candidato el orden de
/// cuentas. La edición fijada (`locked_track_source_id`) va primera siempre.
///
/// Los destinos se acotan ANTES de leer cuentas: como máximo
/// `MAX_PLAN_DESTINATIONS` servicios distintos y, para cada uno,
/// `MAX_ACCOUNTS_PER_DESTINATION` cuentas. Una pista no dispara consultas de
/// cuentas para servicios que ni siquiera la tienen en `track_sources`.
async fn build_candidates(
    db: &SqlitePool,
    intent: &DownloadIntent,
    exclusions: &ResolutionExclusions,
) -> Result<Vec<PlanCandidate>, ResolutionError> {
    let rows: Vec<SourceRow> = sqlx::query_as(
        r#"
        SELECT ts.id, ts.service_id, s.name as service_name, ts.service_track_id,
               ts.format, ts.bit_depth, ts.sample_rate, ts.quality_score,
               COALESCE(ts.available, 1) as available,
               ts.availability_status,
               COALESCE(s.supports_download, 0) as supports_download,
               (SELECT COALESCE(sp.priority, 999) FROM service_preferences sp
                 WHERE sp.service_name = s.name) as service_priority,
               t.isrc
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        JOIN tracks t ON t.id = ts.track_id
        WHERE ts.track_id = ? OR ts.id = ?
        "#,
    )
    .bind(intent.canonical_track_id)
    // La edición fijada puede ser de otra pista de la misma grabación (#739):
    // `resolve_locked_track_source_id` es quien lo comprueba.
    .bind(intent.locked_track_source_id)
    .fetch_all(db)
    .await
    .map_err(|e| ResolutionError::DatabaseError {
        reason: format!("reading track_sources: {e}"),
    })?;

    let saw_source = !rows.is_empty();
    let saw_downloadable = rows
        .iter()
        .any(|row| row.supports_download.unwrap_or(0) == 1 && row.available.unwrap_or(1) == 1);

    let evidence = entitlements::load_track_evidence(db, intent.canonical_track_id)
        .await
        .map_err(|e| ResolutionError::DatabaseError {
            reason: format!("reading download_entitlements: {e}"),
        })?;

    let service_preferred: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT service_name, account_id FROM service_preferred_accounts",
    )
    .fetch_all(db)
    .await
    .map_err(|e| ResolutionError::DatabaseError {
        reason: format!("reading service_preferred_accounts: {e}"),
    })?
    .into_iter()
    .map(|(service, account_id)| (service.to_ascii_lowercase(), account_id))
    .collect();

    // El destino preferido ordena. Con fallback prohibido se convierte en
    // candado, igual que la preferencia explícita de servicio de la cola.
    let preferred_destination = intent
        .destination_service
        .as_deref()
        .or(intent.requested_service.as_deref())
        .map(str::trim)
        .filter(|service| !service.is_empty());

    let disabled =
        disabled_download_services(db)
            .await
            .map_err(|e| ResolutionError::DatabaseError {
                reason: format!("reading disabled download services: {e}"),
            })?;
    let mut switched_off: Option<String> = None;

    let mut prepared: Vec<PreparedSource> = Vec::with_capacity(rows.len());
    for row in rows {
        if row.supports_download.unwrap_or(0) != 1 || row.available.unwrap_or(1) != 1 {
            continue;
        }
        if disabled.contains(&row.service_name.to_ascii_lowercase()) {
            switched_off = Some(row.service_name.clone());
            continue;
        }
        // Una fuente que el proveedor ya declaró ausente no es candidata; es la
        // misma exclusión que aplica el preflight.
        if matches!(
            row.availability_status.as_deref(),
            Some("stale_404") | Some("not_found")
        ) {
            continue;
        }
        let source_track_id = row.service_track_id.trim();
        if source_track_id.is_empty() {
            continue;
        }
        if !intent.allow_fallback {
            if let Some(preferred) = preferred_destination {
                if !row.service_name.eq_ignore_ascii_case(preferred) {
                    continue;
                }
            }
        }
        if exclusions.excludes_identity(row.service_id, source_track_id) {
            continue;
        }

        let tier = classify_audio_tier(
            row.bit_depth.map(|v| v as i32),
            row.sample_rate.map(|v| v as i32),
            None,
            row.format.as_deref(),
        );
        prepared.push(PreparedSource { row, tier });
    }

    rank_sources(&mut prepared, preferred_destination, &evidence);

    // La edición fijada se aparta después de ordenar y antes de acotar destinos
    // para que ninguna preferencia la deje fuera del plan.
    if let Some(locked_id) = intent.locked_track_source_id {
        if let Some(pos) = prepared
            .iter()
            .position(|source| source.row.id == locked_id)
        {
            let locked = prepared.remove(pos);
            prepared.insert(0, locked);
        }
    }

    let prepared = take_bounded_destinations(prepared);

    // Una sola consulta de cuentas por servicio, aunque haya varias ediciones
    // del mismo servicio en `track_sources`.
    let mut accounts_by_service: HashMap<String, Vec<CandidateAccount>> = HashMap::new();
    let mut candidates: Vec<PlanCandidate> = Vec::with_capacity(prepared.len());
    let mut services_without_routable_accounts: Vec<String> = Vec::new();

    for source in prepared {
        let row = source.row;
        let service_key = row.service_name.to_ascii_lowercase();
        let ranked = if let Some(cached) = accounts_by_service.get(&service_key) {
            cached.clone()
        } else {
            let query = format!(
                r#"
                SELECT a.id, a.is_active, IFNULL(a.credentials_invalid, 0) as credentials_invalid,
                       a.streaming_entitled
                FROM accounts a
                JOIN services s ON s.id = a.service_id
                WHERE LOWER(s.name) = LOWER(?)
                  -- #85 ciclo de vida: una cuenta desactivada o archivada deja de
                  -- recibir descargas; ni primaria ni como fallback de hermanas.
                  AND a.state = 'enabled'
                  -- #443: tampoco una cuya suscripción no esté vigente.
                  AND {routes}
                "#,
                routes = crate::services::account_subscription::ROUTES_DOWNLOADS_SQL,
            );
            let account_rows: Vec<AccountRow> = sqlx::query_as(&query)
                .bind(&row.service_name)
                .fetch_all(db)
                .await
                .unwrap_or_default();

            let ranked = rank_accounts(
                account_rows,
                intent.preferred_account_id,
                service_preferred.get(&service_key).copied(),
                Some((&evidence, row.service_name.as_str())),
            );
            accounts_by_service.insert(service_key.clone(), ranked.clone());
            ranked
        };

        let no_routable_account = ranked.is_empty();
        let mut usable: Vec<CandidateAccount> = ranked
            .into_iter()
            .filter(|account| {
                !exclusions.excludes_account(
                    intent.canonical_track_id,
                    row.service_id,
                    account.account_id,
                )
            })
            .take(MAX_ACCOUNTS_PER_DESTINATION)
            .collect();
        if usable.is_empty() {
            if no_routable_account
                && !services_without_routable_accounts
                    .iter()
                    .any(|service| service.eq_ignore_ascii_case(&row.service_name))
            {
                services_without_routable_accounts.push(row.service_name.clone());
            }
            continue;
        }

        let primary = usable.remove(0);
        candidates.push(PlanCandidate {
            service_id: row.service_id,
            service_name: row.service_name,
            service_track_id: row.service_track_id.trim().to_string(),
            candidate_tier: source.tier,
            identity: CandidateIdentity {
                track_source_id: row.id,
                canonical_track_id: intent.canonical_track_id,
                isrc: row.isrc,
            },
            account: Some(primary),
            sibling_accounts: usable,
            service_priority: row.service_priority,
            quality_score: row.quality_score,
            bit_depth: row.bit_depth,
        });
    }

    if candidates.is_empty() && saw_source && !saw_downloadable {
        return Err(ResolutionError::NoProvider {
            reason:
                "Track only has catalogue sources (Spotify/Apple Music); no adapter destination"
                    .to_string(),
        });
    }

    // Hay fuente descargable, pero ninguna cuenta del servicio pasó el corte de
    // enrutado. Se nombra el servicio y la causa (desactivada / suscripción
    // vencida) para que la cola no diga «solo catálogo» cuando sí hay fuente.
    if candidates.is_empty() {
        if let Some(service_name) = services_without_routable_accounts.first() {
            return Err(ResolutionError::NoUsableAccount {
                service_name: service_name.clone(),
                reason: no_usable_account_reason(db, service_name).await?,
            });
        }
        if let Some(service_name) = switched_off {
            return Err(ResolutionError::NoUsableAccount {
                reason: format!(
                    "Downloads are turned off for {service_name} in Settings › Services"
                ),
                service_name,
            });
        }
    }

    candidates.truncate(MAX_PLAN_CANDIDATES);
    Ok(candidates)
}

/// Motivo para una fuente descargable que se quedó sin cuenta que la enrute.
/// La consulta de causa solo corre en el camino de error: el plan normal no
/// paga una lectura extra de cuentas.
async fn no_usable_account_reason(
    db: &SqlitePool,
    service_name: &str,
) -> Result<String, ResolutionError> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT a.state, \
                IFNULL( \
                    a.subscription_status = 'expired' \
                    OR (a.subscription_valid_until IS NOT NULL \
                        AND julianday(a.subscription_valid_until) <= julianday('now')), \
                    0) \
         FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = LOWER(?)",
    )
    .bind(service_name)
    .fetch_all(db)
    .await
    // Un fallo de la consulta no es «no hay cuenta»: daría una instrucción falsa.
    .map_err(|e| ResolutionError::DatabaseError {
        reason: e.to_string(),
    })?;

    let display = display_service_name(service_name);
    let cause = if rows.is_empty() {
        format!("no {display} account is configured")
    } else if rows.iter().all(|(state, _)| state != "enabled") {
        format!("every {display} account is disabled")
    } else if rows
        .iter()
        .filter(|(state, _)| state == "enabled")
        .all(|(_, lapsed)| *lapsed != 0)
    {
        // Solo si TODAS las cuentas activas tienen la suscripción vencida: una
        // cuenta vigente descartada por la pista no prueba que haya vencido.
        format!("no {display} account has a valid subscription")
    } else {
        format!("no {display} account can be used")
    };
    Ok(format!("{display} has this track, but {cause}"))
}

/// Nombre del servicio tal como lo ve la persona: la primera letra en
/// mayúscula y el resto como lo guarda la tabla.
fn display_service_name(service_name: &str) -> String {
    let mut chars = service_name.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Unknown".to_string(),
    }
}

/// Resuelve la `track_sources.id` a la que está fijada una fila de cola.
///
/// La cola guarda `service_name` + `service_track_id`, no el surrogado. Esto es
/// lo que permite que la re-resolución conserve la MISMA edición en lugar de que
/// el orden por prioridad elija otra. Devuelve `None` si no existe esa fila.
pub async fn resolve_locked_track_source_id(
    db: &SqlitePool,
    canonical_track_id: i64,
    service_name: Option<&str>,
    service_track_id: Option<&str>,
) -> Option<i64> {
    let svc = service_name.map(str::trim).filter(|s| !s.is_empty())?;
    let track_id = service_track_id.map(str::trim).filter(|s| !s.is_empty())?;

    let row: Option<(i64,)> = sqlx::query_as(
        r#"
        SELECT ts.id
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE ts.track_id = ? AND LOWER(s.name) = LOWER(?) AND ts.service_track_id = ?
        LIMIT 1
        "#,
    )
    .bind(canonical_track_id)
    .bind(svc)
    .bind(track_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();
    if let Some((id,)) = row {
        return Some(id);
    }

    // #739: the queue row can name a provider item that another library track
    // owns (the same recording on another release). It stays that track's
    // source, and this track may download it.
    let donor: Option<(i64, i64)> = sqlx::query_as(
        r#"
        SELECT ts.id, ts.track_id
        FROM track_sources ts
        JOIN services s ON s.id = ts.service_id
        WHERE LOWER(s.name) = LOWER(?) AND ts.service_track_id = ?
        LIMIT 1
        "#,
    )
    .bind(svc)
    .bind(track_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();
    let (id, owner) = donor?;
    match same_library_recording(db, canonical_track_id, owner).await {
        Ok(true) => Some(id),
        Ok(false) => None,
        Err(e) => {
            tracing::warn!(canonical_track_id, owner, error = %e, "Could not compare library tracks");
            None
        }
    }
}

/// Are two library rows the same recording? Same ISRC, or title, artist and
/// duration all agreeing (`download::identity`).
pub(crate) async fn same_library_recording(
    db: &SqlitePool,
    track_id: i64,
    other_track_id: i64,
) -> Result<bool, sqlx::Error> {
    const IDENTITY_SQL: &str = r#"
        SELECT t.title,
               (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                 JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id),
               t.duration_ms,
               UPPER(REPLACE(COALESCE(t.isrc, ''), '-', ''))
        FROM tracks t WHERE t.id = ?
        "#;
    let mut rows = Vec::with_capacity(2);
    for id in [track_id, other_track_id] {
        let row: Option<(String, Option<String>, Option<i64>, String)> =
            sqlx::query_as(IDENTITY_SQL)
                .bind(id)
                .fetch_optional(db)
                .await?;
        let Some((title, artist, duration_ms, isrc)) = row else {
            return Ok(false);
        };
        rows.push((
            crate::download::identity::IdentityCandidate::new(
                title,
                artist.unwrap_or_default(),
                duration_ms.unwrap_or(0),
            ),
            isrc,
        ));
    }
    let same_isrc = !rows[0].1.is_empty() && rows[0].1 == rows[1].1;
    Ok(same_isrc || crate::download::identity::same_recording_by_metadata(&rows[0].0, &rows[1].0))
}

/// LA decisión única que comparten preflight y ejecución.
///
/// Preflight la presenta como propuesta; el worker la recalcula justo antes de
/// tocar la red y registra el resultado sin credenciales.
pub async fn resolve_download_plan(
    db: &SqlitePool,
    intent: &DownloadIntent,
    exclusions: &ResolutionExclusions,
) -> Result<DownloadPlan, ResolutionError> {
    let mut candidates = build_candidates(db, intent, exclusions).await?;
    if candidates.is_empty() {
        return Err(ResolutionError::NoDownloadableSource {
            reason: "No available source with a usable account for this track".to_string(),
        });
    }
    candidates.truncate(MAX_PLAN_CANDIDATES);

    let global_raw: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = ? LIMIT 1")
            .bind(crate::commands::GLOBAL_MAX_QUALITY_KEY)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    let global_canonical = crate::commands::settings::canonical_global_max_quality(
        global_raw.map(|(v,)| v).as_deref(),
    );

    let primary_tier = candidates[0].candidate_tier.as_str().to_string();
    let primary_service_name = candidates[0].service_name.clone();
    let service_cap: Option<(String,)> = sqlx::query_as(
        "SELECT max_quality FROM quality_preferences WHERE service_name = ? LIMIT 1",
    )
    .bind(&primary_service_name)
    .fetch_optional(db)
    .await
    .ok()
    .flatten();
    let service_cap_raw = service_cap.map(|(v,)| v);
    let service_cap =
        if crate::commands::settings::is_service_quality_inherited(service_cap_raw.as_deref()) {
            None
        } else {
            service_cap_from_preferences(service_cap_raw.as_deref())
        };

    let requested = intent
        .requested_quality
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("hires");
    let ceiling_rank =
        service_cap
            .unwrap_or(3)
            .min(crate::commands::settings::global_ceiling_rank(
                global_canonical,
            ));
    let effective = crate::commands::settings::clamp_quality_request(Some(requested), ceiling_rank);
    let unclamped = crate::commands::settings::clamp_quality_request(Some(requested), 3);

    Ok(DownloadPlan {
        canonical_track_id: intent.canonical_track_id,
        candidates,
        quality: ResolvedQuality {
            effective: effective.clone(),
            candidate: primary_tier,
            clamped: effective != unclamped,
        },
        strict_quality: intent.strict_quality,
        allow_fallback: intent.allow_fallback,
    })
}

/// Un paso de la secuencia de intentos: candidato + cuenta concreta.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttemptStep {
    pub candidate_index: usize,
    /// 0 = cuenta primaria del candidato, 1.. = cuentas hermanas.
    pub account_index: usize,
}

impl AttemptStep {
    /// Candidato al que apunta este paso.
    pub fn identity<'a>(&self, plan: &'a DownloadPlan) -> Option<&'a PlanCandidate> {
        plan.candidates.get(self.candidate_index)
    }

    /// Cuenta concreta de este paso, si queda alguna.
    pub fn account<'a>(&self, plan: &'a DownloadPlan) -> Option<&'a CandidateAccount> {
        let candidate = plan.candidates.get(self.candidate_index)?;
        match self.account_index {
            0 => candidate.account.as_ref(),
            n => candidate.sibling_accounts.get(n - 1),
        }
    }
}

/// Expande un plan en la secuencia de intentos: cada candidato con su cuenta
/// primaria seguida INMEDATAMENTE por sus cuentas hermanas, y los candidatos en
/// el orden del plan.
///
/// Este es el orden que la política exige tras un preview o un 401: las
/// hermanas del MISMO `service_track_id` corren antes que otra edición.
///
/// La secuencia está acotada por `MAX_RE_RESOLUTIONS`: una vez superado ese
/// número de rondas de re-resolución, el plan deja de ofrecer pasos nuevos en
/// lugar de alargar la racha indefinidamente.
pub fn expand_attempt_sequence(plan: &DownloadPlan) -> Vec<AttemptStep> {
    let mut steps = Vec::new();
    // El tope de rondas se mide sobre pasos, no sobre candidatos, porque cada
    // paso es una combinación (edición, cuenta) que puede fallar.
    let step_budget = MAX_RE_RESOLUTIONS as usize * MAX_PLAN_CANDIDATES;
    // D04: ninguna pista puede acabar probando más de dos cuentas distintas por
    // destino, aunque `track_sources` tenga varias ediciones del mismo servicio.
    let mut accounts_per_destination: HashMap<String, HashSet<i64>> = HashMap::new();
    for candidate_index in 0..plan.candidates.len() {
        let candidate = &plan.candidates[candidate_index];
        let service = candidate.service_name.to_ascii_lowercase();
        let account_slots = candidate
            .sibling_accounts
            .len()
            .saturating_add(usize::from(candidate.account.is_some()));
        for account_index in 0..account_slots {
            if steps.len() >= step_budget {
                return steps;
            }
            let step = AttemptStep {
                candidate_index,
                account_index,
            };
            if let Some(account) = step.account(plan) {
                let seen = accounts_per_destination.entry(service.clone()).or_default();
                if !seen.contains(&account.account_id) && seen.len() >= MAX_ACCOUNTS_PER_DESTINATION
                {
                    continue;
                }
                seen.insert(account.account_id);
            }
            steps.push(step);
        }
    }
    steps
}

/// Snapshot input row representing a `track_sources` entry for batch primary
/// candidate selection in [`BatchResolverContext`].
#[derive(Debug, Clone)]
pub(crate) struct BatchSourceInput {
    pub id: i64,
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
    pub format: Option<String>,
    pub bit_depth: Option<i64>,
    pub sample_rate: Option<i64>,
    pub quality_score: Option<i64>,
    pub available: i64,
    pub availability_status: Option<String>,
    pub supports_download: i64,
    pub service_priority: Option<i64>,
    pub isrc: Option<String>,
}

/// Hoisted resolver state loaded once per batch preflight call so primary
/// candidate selection matches [`resolve_download_plan`] without per-track SQL
/// queries.
pub(crate) struct BatchResolverContext {
    disabled_services: HashSet<String>,
    service_preferred_accounts: HashMap<String, i64>,
    routable_accounts_by_service: HashMap<String, Vec<AccountRow>>,
    evidence_by_track: HashMap<i64, TrackEvidence>,
}

impl BatchResolverContext {
    /// Loads hoisted resolver invariants (`service_preferred_accounts`, routable
    /// accounts across all services, and chunked `download_entitlements`).
    pub(crate) async fn load(
        db: &SqlitePool,
        track_ids: &[i64],
        disabled_services: HashSet<String>,
        chunk_size: usize,
    ) -> Result<Self, String> {
        let service_preferred_accounts: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
            "SELECT service_name, account_id FROM service_preferred_accounts",
        )
        .fetch_all(db)
        .await
        .map_err(|e| format!("reading service_preferred_accounts: {e}"))?
        .into_iter()
        .map(|(service, account_id)| (service.to_ascii_lowercase(), account_id))
        .collect();

        #[derive(sqlx::FromRow)]
        struct ServiceAccountRow {
            service_name: String,
            id: i64,
            is_active: i64,
            credentials_invalid: Option<i64>,
            streaming_entitled: Option<i64>,
        }

        let accounts_query = format!(
            r#"
            SELECT LOWER(s.name) as service_name,
                   a.id,
                   a.is_active,
                   IFNULL(a.credentials_invalid, 0) as credentials_invalid,
                   a.streaming_entitled
            FROM accounts a
            JOIN services s ON s.id = a.service_id
            WHERE a.state = 'enabled'
              AND {routes}
            "#,
            routes = crate::services::account_subscription::ROUTES_DOWNLOADS_SQL,
        );
        let account_rows: Vec<ServiceAccountRow> = sqlx::query_as(&accounts_query)
            .fetch_all(db)
            .await
            .unwrap_or_default();

        let mut routable_accounts_by_service: HashMap<String, Vec<AccountRow>> = HashMap::new();
        for row in account_rows {
            routable_accounts_by_service
                .entry(row.service_name)
                .or_default()
                .push(AccountRow {
                    id: row.id,
                    is_active: row.is_active,
                    credentials_invalid: row.credentials_invalid,
                    streaming_entitled: row.streaming_entitled,
                });
        }

        let evidence_by_track = entitlements::load_tracks_evidence_batch(db, track_ids, chunk_size)
            .await
            .map_err(|e| format!("reading download_entitlements: {e}"))?;

        Ok(Self {
            disabled_services,
            service_preferred_accounts,
            routable_accounts_by_service,
            evidence_by_track,
        })
    }

    /// Selects the primary `(service_id, service_track_id)` candidate for a
    /// track using the exact same filtering and ranking predicates as
    /// [`resolve_download_plan`] / `build_candidates`.
    pub(crate) fn select_primary_candidate(
        &self,
        track_id: i64,
        sources: &[BatchSourceInput],
        preferred_destination: Option<&str>,
        allow_fallback: bool,
    ) -> Option<(i64, String)> {
        let preferred_destination = preferred_destination
            .map(str::trim)
            .filter(|service| !service.is_empty());

        let empty_evidence = TrackEvidence::default();
        let evidence = self
            .evidence_by_track
            .get(&track_id)
            .unwrap_or(&empty_evidence);

        let mut prepared: Vec<PreparedSource> = Vec::with_capacity(sources.len());
        for src in sources {
            if src.supports_download != 1 || src.available != 1 {
                continue;
            }
            if self
                .disabled_services
                .contains(&src.service_name.to_ascii_lowercase())
            {
                continue;
            }
            if matches!(
                src.availability_status.as_deref(),
                Some("stale_404") | Some("not_found")
            ) {
                continue;
            }
            let source_track_id = src.service_track_id.trim();
            if source_track_id.is_empty() {
                continue;
            }
            if !allow_fallback {
                if let Some(preferred) = preferred_destination {
                    if !src.service_name.eq_ignore_ascii_case(preferred) {
                        continue;
                    }
                }
            }

            let tier = classify_audio_tier(
                src.bit_depth.map(|v| v as i32),
                src.sample_rate.map(|v| v as i32),
                None,
                src.format.as_deref(),
            );
            prepared.push(PreparedSource {
                row: SourceRow {
                    id: src.id,
                    service_id: src.service_id,
                    service_name: src.service_name.clone(),
                    service_track_id: src.service_track_id.clone(),
                    format: src.format.clone(),
                    bit_depth: src.bit_depth,
                    sample_rate: src.sample_rate,
                    quality_score: src.quality_score,
                    available: Some(src.available),
                    availability_status: src.availability_status.clone(),
                    supports_download: Some(src.supports_download),
                    service_priority: src.service_priority,
                    isrc: src.isrc.clone(),
                },
                tier,
            });
        }

        rank_sources(&mut prepared, preferred_destination, evidence);
        let prepared = take_bounded_destinations(prepared);

        for source in prepared {
            let row = source.row;
            let service_key = row.service_name.to_ascii_lowercase();
            let account_rows = self
                .routable_accounts_by_service
                .get(&service_key)
                .cloned()
                .unwrap_or_default();
            let ranked = rank_accounts(
                account_rows,
                None,
                self.service_preferred_accounts.get(&service_key).copied(),
                Some((evidence, row.service_name.as_str())),
            );
            if !ranked.is_empty() {
                return Some((row.service_id, row.service_track_id.trim().to_string()));
            }
        }

        None
    }
}
