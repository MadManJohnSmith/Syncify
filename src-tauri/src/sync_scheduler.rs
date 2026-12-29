//! Scheduled library synchronization (Item 29 / #455)
//!
//! Arms a background scheduler that fires the same sync flow as the manual
//! one (`tray::sync_all_services`, which drives the canonical
//! `perform_sync_service_with_emitter` engine) using the per-account profiling
//! from #69: the global `auto_sync_enabled` toggle is the opt-in, and each
//! participating account runs every `SyncProfile::interval_hours`.
//!
//! Guarantees:
//! - The toggle and every profile are re-read on each tick, so enabling or
//!   changing an interval takes effect without restarting the app.
//! - **Catch-up:** the first tick runs at startup. An account whose
//!   `last_synced + interval` already passed is dispatched immediately instead
//!   of waiting another whole interval.
//! - **Backoff:** a failed account retries with exponential backoff. The
//!   failure only moves that account's next turn; other accounts and other
//!   services are untouched.
//! - **Offline pause:** when NetworkManager reports no usable connectivity the
//!   scheduler pauses. The next tick after reconnection resumes dispatching,
//!   including any account whose interval elapsed while offline.
//! - **Per-service queue:** accounts of the same service are drained serially;
//!   different services are dispatched in parallel ([`drain_by_service`]). The
//!   canonical engine additionally shares `acquire_service_sync_gate` with
//!   manual syncs, so a manual and a scheduled run of the same service never
//!   overlap either.
//! - **Manual requests (#463):** the `sync_service` command, the manual sync
//!   scopes and the tray's "Sync All Services" ask for their turn through
//!   [`request_manual_turn`]: a request that shares a service with a running
//!   sync is announced as `queued` and waits behind it instead of running in
//!   parallel; requests for other services still run at once.
//! - **Observable state:** [`scheduler_snapshot`] exposes, per account, the
//!   next turn and whether the scheduler is paused (with its cause).

use futures::future::BoxFuture;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use syncify_core_domain::account_failure::{
    AccountDisposition, AccountFailure, BACKOFF_BASE_SECS, BACKOFF_MAX_SECS,
};
use tauri::Manager;

/// Group accounts by service (case-insensitive, like the service gate) while
/// keeping each account's original service name and the input order.
fn group_by_service(accounts: Vec<(i64, String)>) -> BTreeMap<String, Vec<(i64, String)>> {
    let mut groups: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
    for (account_id, service) in accounts {
        groups
            .entry(service.to_lowercase())
            .or_default()
            .push((account_id, service));
    }
    groups
}

/// The per-service queue: accounts of the same service run one after another,
/// different services run in parallel. Results come back grouped by service.
///
/// Shared by the scheduler tick and the tray's manual "Sync All Services", so
/// both drain a set of accounts the same way.
pub async fn drain_by_service<'a, T, F>(
    accounts: Vec<(i64, String)>,
    run: F,
) -> Vec<(i64, String, T)>
where
    F: Fn(i64, String) -> BoxFuture<'a, T>,
    T: 'a,
{
    let run = &run;
    futures::future::join_all(group_by_service(accounts).into_values().map(
        |service_accounts| async move {
            let mut service_results = Vec::with_capacity(service_accounts.len());
            for (account_id, service) in service_accounts {
                let outcome = run(account_id, service.clone()).await;
                service_results.push((account_id, service, outcome));
            }
            service_results
        },
    ))
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// Entry point of a manual sync request onto the per-service queue (#463).
///
/// `run` is the canonical engine call, which takes the service gate itself.
/// When that service already has a run in flight (scheduled or manual), the
/// request first announces the `queued` phase on `sync-progress` and then
/// waits its turn behind it; it never cancels the running sync. A request for
/// a different service does not wait.
///
/// The busy check is a hint, not a reservation: the gate inside the engine is
/// what actually serializes the runs.
pub async fn request_manual_turn<E, Fut, T>(
    service: &str,
    account_id: Option<i64>,
    emitter: Option<&E>,
    run: Fut,
) -> T
where
    E: crate::commands::SyncProgressEmitter + ?Sized,
    Fut: std::future::Future<Output = T>,
{
    if let Some(emitter) = emitter {
        if crate::services::concurrency_manager::service_sync_gate_busy(service) {
            tracing::info!(
                service,
                account_id,
                "Manual sync queued behind a running sync of the same service"
            );
            emitter.emit_sync_progress(&crate::commands::SyncProgressEvent::running(
                service,
                account_id,
                "queued",
                0,
                None,
                format!("Waiting for the running {} sync to finish...", service),
                0,
                0,
            ));
        }
    }
    run.await
}

/// How often the scheduler re-evaluates the persisted schedule and profiles.
pub const SCHEDULER_TICK_SECS: u64 = 30;

/// First retry delay after a failed account sync; doubles on each failure.
pub const BACKOFF_BASE: Duration = Duration::from_secs(BACKOFF_BASE_SECS);

/// Ceiling of the exponential backoff.
pub const BACKOFF_MAX: Duration = Duration::from_secs(BACKOFF_MAX_SECS);

/// Map the persisted `sync_interval_value`/`sync_interval_unit` pair to a
/// duration. Unknown units fall back to hours (the persisted default), and the
/// value is clamped to at least 1.
pub fn interval_duration(value: u32, unit: &str) -> Duration {
    let value = value.max(1) as u64;
    match unit.trim().to_ascii_lowercase().as_str() {
        "minute" | "minutes" => Duration::from_secs(value * 60),
        "day" | "days" => Duration::from_secs(value * 60 * 60 * 24),
        // "hours" es el valor por defecto de sync_settings; cualquier unidad
        // desconocida cae aquí para que el scheduler nunca quede sin cadencia.
        _ => Duration::from_secs(value * 60 * 60),
    }
}

/// Retry delay for the n-th consecutive failure (1-based). The first failure
/// waits [`BACKOFF_BASE`], then the delay doubles until [`BACKOFF_MAX`]. La
/// fórmula vive en la taxonomía compartida ([`AccountFailure::retry_delay`]),
/// para que el scheduler y los demás orquestadores no se separen.
pub fn backoff_for(consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return Duration::ZERO;
    }
    AccountFailure::ProviderUnavailable
        .retry_delay(consecutive_failures)
        .unwrap_or(Duration::ZERO)
}

/// Injectable clock so scheduling decisions can be tested without sleeping.
pub trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}

/// Production clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

impl<T: Clock + ?Sized> Clock for std::sync::Arc<T> {
    fn now(&self) -> SystemTime {
        (**self).now()
    }
}

/// Manual clock for deterministic tests.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now: std::sync::Arc<Mutex<SystemTime>>,
}

impl ManualClock {
    pub fn new(start: SystemTime) -> Self {
        Self {
            now: std::sync::Arc::new(Mutex::new(start)),
        }
    }

    /// Move the clock forward. Saturates instead of panicking on overflow.
    pub fn advance(&self, delta: Duration) {
        let mut now = self.now.lock().expect("manual clock poisoned");
        *now = now.checked_add(delta).unwrap_or(*now);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> SystemTime {
        *self.now.lock().expect("manual clock poisoned")
    }
}

/// Seam that runs one account sync or one scheduled migration template. The
/// production implementation delegates to the canonical engines; tests inject
/// a fake and never touch the network.
pub trait SyncProvider: Send + Sync {
    fn sync_account<'a>(
        &'a self,
        account_id: i64,
        service: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn sync_template<'a>(
        &'a self,
        _template: &'a TemplateScheduleInput,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

impl<T: SyncProvider + ?Sized> SyncProvider for std::sync::Arc<T> {
    fn sync_account<'a>(
        &'a self,
        account_id: i64,
        service: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        (**self).sync_account(account_id, service)
    }

    fn sync_template<'a>(
        &'a self,
        template: &'a TemplateScheduleInput,
    ) -> BoxFuture<'a, Result<(), String>> {
        (**self).sync_template(template)
    }
}

/// Production provider: the same engine and progress channels as the tray.
#[derive(Clone)]
pub struct CommandSyncProvider {
    app: tauri::AppHandle,
}

impl CommandSyncProvider {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

impl SyncProvider for CommandSyncProvider {
    fn sync_account<'a>(
        &'a self,
        account_id: i64,
        service: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let db = self.app.state::<crate::AppState>().db.clone();
            let result = crate::commands::perform_sync_service_with_emitter(
                &db,
                service,
                Some(account_id),
                None,
                Some(&self.app),
            )
            .await;

            match result {
                Ok(sync) if sync.success => Ok(()),
                // `Ok` with `success = false` is still a failed run for the
                // scheduler: it must back off instead of waiting a full interval.
                Ok(sync) => Err(sync.message),
                Err(error) => Err(error),
            }
        })
    }

    fn sync_template<'a>(
        &'a self,
        template: &'a TemplateScheduleInput,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let _guards = acquire_template_sync_gates(
                &template.source_service,
                &template.destination_service,
            )
            .await;

            let db = self.app.state::<crate::AppState>().db.clone();
            crate::commands::migration::run_scheduled_migration_template(
                &self.app,
                &db,
                template.template_id,
            )
            .await
            .map(|_| ())
        })
    }
}

/// Gates for both ends of a template run, in deterministic sorted order
/// (deduplicated for same-service transfers) so template runs serialize with
/// manual syncs, account imports and other templates without deadlocking.
pub(crate) async fn acquire_template_sync_gates(
    source_service: &str,
    destination_service: &str,
) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
    let mut services = [
        source_service.to_lowercase(),
        destination_service.to_lowercase(),
    ]
    .to_vec();
    services.sort();
    services.dedup();
    let mut guards = Vec::with_capacity(services.len());
    for service in &services {
        guards.push(crate::services::concurrency_manager::acquire_service_sync_gate(service).await);
    }
    guards
}

/// Seam for connectivity detection. `None` means "unknown": the scheduler
/// treats it as online and lets the sync itself decide.
pub trait NetworkProbe: Send + Sync {
    fn is_online<'a>(&'a self) -> BoxFuture<'a, Option<bool>>;
}

impl<T: NetworkProbe + ?Sized> NetworkProbe for std::sync::Arc<T> {
    fn is_online<'a>(&'a self) -> BoxFuture<'a, Option<bool>> {
        (**self).is_online()
    }
}

/// Production probe over NetworkManager's `Connectivity` property.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemNetworkProbe;

impl NetworkProbe for SystemNetworkProbe {
    fn is_online<'a>(&'a self) -> BoxFuture<'a, Option<bool>> {
        Box::pin(async move {
            crate::system_conditions::query_nm_connectivity()
                .await
                .and_then(crate::system_conditions::nm_connectivity_is_online)
        })
    }
}

/// Why the scheduler is not dispatching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseCause {
    /// Paused from the UI/Rust surface (`pause_auto_sync`).
    User,
    /// The global `sync_settings.auto_sync_enabled` toggle is off.
    AutoSyncDisabled,
    /// NetworkManager reports no usable connectivity.
    Offline,
    /// Item 28 environment pause (metered network / low battery).
    Environment,
}

impl PauseCause {
    /// Stable literal for logs and future IPC consumers (#464).
    pub fn as_str(self) -> &'static str {
        match self {
            PauseCause::User => "user_paused",
            PauseCause::AutoSyncDisabled => "auto_sync_disabled",
            PauseCause::Offline => "offline",
            PauseCause::Environment => "environment_paused",
        }
    }
}

/// Inputs the scheduler needs for one participating account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountScheduleInput {
    pub account_id: i64,
    pub service: String,
    pub interval: Duration,
    pub last_synced: Option<SystemTime>,
}

/// Observable state for one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountScheduleState {
    pub account_id: i64,
    pub service: String,
    /// Next turn already computed (`last_synced + interval`, or a backoff
    /// deadline after a failure).
    pub next_run: Option<SystemTime>,
    pub paused: bool,
    pub pause_cause: Option<PauseCause>,
    pub consecutive_failures: u32,
    /// Clase del ÚLTIMO fallo del sync programado (#449). `None` cuando el
    /// último turno terminó bien o la cuenta aún no se ha intentado. Permite
    /// que la ficha distinga una credencial rechazada de un proveedor caído
    /// sin volver a clasificar el mensaje en la UI.
    pub last_failure: Option<AccountFailure>,
}

/// Inputs the scheduler needs for one scheduled migration template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateScheduleInput {
    pub template_id: i64,
    pub name: String,
    pub source_service: String,
    pub destination_service: String,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub playlist_ids: Option<Vec<String>>,
    pub interval: Duration,
    pub last_run_at: Option<SystemTime>,
}

/// Observable state for one scheduled migration template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateScheduleState {
    pub template_id: i64,
    pub name: String,
    pub source_service: String,
    pub destination_service: String,
    pub next_run: Option<SystemTime>,
    pub paused: bool,
    pub pause_cause: Option<PauseCause>,
    pub consecutive_failures: u32,
    pub last_failure: Option<AccountFailure>,
}

/// Observable scheduler state. Empty until the scheduler starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerSnapshot {
    pub auto_sync_enabled: bool,
    pub paused: bool,
    pub pause_cause: Option<PauseCause>,
    pub accounts: Vec<AccountScheduleState>,
    pub templates: Vec<TemplateScheduleState>,
}

#[derive(Debug, Clone)]
struct TemplateRuntime {
    input: TemplateScheduleInput,
    next_run: SystemTime,
    consecutive_failures: u32,
    last_failure: Option<AccountFailure>,
}

impl TemplateRuntime {
    fn from_input(now: SystemTime, input: &TemplateScheduleInput) -> Self {
        Self {
            input: input.clone(),
            next_run: initial_next_run(now, input.last_run_at, input.interval),
            consecutive_failures: 0,
            last_failure: None,
        }
    }
}

/// Partition due templates into connected components by shared source or
/// destination service (case-insensitive). Templates within a component run
/// serially; disjoint components run in parallel.
fn group_templates_by_shared_services(
    templates: Vec<TemplateScheduleInput>,
) -> Vec<Vec<TemplateScheduleInput>> {
    let n = templates.len();
    if n <= 1 {
        return if n == 0 { Vec::new() } else { vec![templates] };
    }
    let service_sets: Vec<[String; 2]> = templates
        .iter()
        .map(|t| {
            [
                t.source_service.to_lowercase(),
                t.destination_service.to_lowercase(),
            ]
        })
        .collect();
    let mut visited = vec![false; n];
    let mut groups = Vec::new();
    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut component_indices = Vec::new();
        let mut stack = vec![start];
        visited[start] = true;
        while let Some(idx) = stack.pop() {
            component_indices.push(idx);
            for other in 0..n {
                if visited[other] {
                    continue;
                }
                let overlaps = service_sets[idx]
                    .iter()
                    .any(|s| service_sets[other].iter().any(|o| s == o));
                if overlaps {
                    visited[other] = true;
                    stack.push(other);
                }
            }
        }
        component_indices.sort_unstable();
        groups.push(component_indices);
    }

    let mut slots: Vec<Option<TemplateScheduleInput>> = templates.into_iter().map(Some).collect();
    groups
        .into_iter()
        .map(|indices| {
            indices
                .into_iter()
                .filter_map(|idx| slots[idx].take())
                .collect()
        })
        .collect()
}

/// Drain due scheduled templates: templates sharing a source or destination
/// service run serially, while templates on disjoint service pairs run in
/// parallel.
async fn drain_templates_by_service<'a, T, F>(
    templates: Vec<TemplateScheduleInput>,
    run: F,
) -> Vec<(i64, T)>
where
    F: Fn(TemplateScheduleInput) -> BoxFuture<'a, T>,
    T: 'a,
{
    let run = &run;
    futures::future::join_all(
        group_templates_by_shared_services(templates)
            .into_iter()
            .map(|component| async move {
                let mut results = Vec::with_capacity(component.len());
                for template in component {
                    let template_id = template.template_id;
                    let outcome = run(template).await;
                    results.push((template_id, outcome));
                }
                results
            }),
    )
    .await
    .into_iter()
    .flatten()
    .collect()
}

#[derive(Debug, Clone)]
struct AccountRuntime {
    service: String,
    interval: Duration,
    last_synced: Option<SystemTime>,
    next_run: SystemTime,
    consecutive_failures: u32,
    last_failure: Option<AccountFailure>,
}

impl AccountRuntime {
    fn from_input(now: SystemTime, input: &AccountScheduleInput) -> Self {
        Self {
            service: input.service.clone(),
            interval: input.interval,
            last_synced: input.last_synced,
            next_run: initial_next_run(now, input.last_synced, input.interval),
            consecutive_failures: 0,
            last_failure: None,
        }
    }
}

fn initial_next_run(
    now: SystemTime,
    last_synced: Option<SystemTime>,
    interval: Duration,
) -> SystemTime {
    last_synced
        .and_then(|timestamp| timestamp.checked_add(interval))
        .unwrap_or(now)
}

/// Core scheduler. Holds the queue, the per-account state and the injected
/// seams; the Tauri loop only feeds it DB inputs and publishes its snapshot.
pub struct SchedulerCore<C: Clock, P: SyncProvider, N: NetworkProbe> {
    clock: C,
    provider: P,
    network: N,
    accounts: BTreeMap<i64, AccountRuntime>,
    templates: BTreeMap<i64, TemplateRuntime>,
    auto_sync_enabled: bool,
    user_paused: bool,
    environment_paused: bool,
    offline: bool,
}

impl<C: Clock, P: SyncProvider, N: NetworkProbe> SchedulerCore<C, P, N> {
    pub fn new(clock: C, provider: P, network: N) -> Self {
        Self {
            clock,
            provider,
            network,
            accounts: BTreeMap::new(),
            templates: BTreeMap::new(),
            auto_sync_enabled: true,
            user_paused: false,
            environment_paused: false,
            offline: false,
        }
    }

    pub fn set_auto_sync_enabled(&mut self, enabled: bool) {
        self.auto_sync_enabled = enabled;
    }

    pub fn set_user_paused(&mut self, paused: bool) {
        self.user_paused = paused;
    }

    pub fn set_environment_paused(&mut self, paused: bool) {
        self.environment_paused = paused;
    }

    /// Effective pause reason, or `None` when the scheduler may dispatch.
    pub fn pause_cause(&self) -> Option<PauseCause> {
        if self.user_paused {
            Some(PauseCause::User)
        } else if !self.auto_sync_enabled {
            Some(PauseCause::AutoSyncDisabled)
        } else if self.offline {
            Some(PauseCause::Offline)
        } else if self.environment_paused {
            Some(PauseCause::Environment)
        } else {
            None
        }
    }

    /// Reconcile the known accounts with the persisted profiles. Accounts no
    /// longer present are dropped; an interval change recomputes the next turn
    /// from `last_synced`. A `last_synced` change only recomputes while the
    /// account is healthy: the engine may persist a timestamp during a failed
    /// run and that must not erase the pending backoff.
    pub fn reconcile(&mut self, accounts: &[AccountScheduleInput]) {
        let now = self.clock.now();
        let known: HashSet<i64> = accounts.iter().map(|input| input.account_id).collect();
        self.accounts
            .retain(|account_id, _| known.contains(account_id));

        for input in accounts {
            match self.accounts.get_mut(&input.account_id) {
                None => {
                    self.accounts
                        .insert(input.account_id, AccountRuntime::from_input(now, input));
                }
                Some(state) => {
                    let schedule_changed =
                        state.service != input.service || state.interval != input.interval;
                    let last_synced_changed = state.last_synced != input.last_synced;
                    if schedule_changed {
                        state.next_run = initial_next_run(now, input.last_synced, input.interval);
                        state.consecutive_failures = 0;
                    } else if last_synced_changed && state.consecutive_failures == 0 {
                        state.next_run = initial_next_run(now, input.last_synced, input.interval);
                    }
                    state.service = input.service.clone();
                    state.interval = input.interval;
                    state.last_synced = input.last_synced;
                }
            }
        }
    }

    /// Reconcile known scheduled migration templates with persisted rows.
    /// Removed or disabled templates are dropped; configuration changes
    /// recompute `next_run` and clear backoff; a `last_run_at` change only
    /// recomputes while the template is healthy.
    pub fn reconcile_templates(&mut self, templates: &[TemplateScheduleInput]) {
        let now = self.clock.now();
        let known: HashSet<i64> = templates.iter().map(|input| input.template_id).collect();
        self.templates
            .retain(|template_id, _| known.contains(template_id));

        for input in templates {
            match self.templates.get_mut(&input.template_id) {
                None => {
                    self.templates
                        .insert(input.template_id, TemplateRuntime::from_input(now, input));
                }
                Some(state) => {
                    let config_changed = state.input.source_service != input.source_service
                        || state.input.destination_service != input.destination_service
                        || state.input.source_account_id != input.source_account_id
                        || state.input.destination_account_id != input.destination_account_id
                        || state.input.playlist_ids != input.playlist_ids
                        || state.input.interval != input.interval;
                    let last_run_changed = state.input.last_run_at != input.last_run_at;
                    if config_changed {
                        state.next_run = initial_next_run(now, input.last_run_at, input.interval);
                        state.consecutive_failures = 0;
                        state.last_failure = None;
                    } else if last_run_changed && state.consecutive_failures == 0 {
                        state.next_run = initial_next_run(now, input.last_run_at, input.interval);
                    }
                    state.input = input.clone();
                }
            }
        }
    }

    /// One scheduler turn. Probes connectivity, dispatches every due account
    /// grouped by service (serial inside a group, parallel between groups),
    /// then dispatches due scheduled migration templates (serialized on shared
    /// source/destination services), and records outcomes per item. Returns
    /// total attempted accounts + templates.
    pub async fn tick(&mut self) -> usize {
        let was_offline = self.offline;
        let online = self.network.is_online().await;
        self.offline = online == Some(false);
        if self.offline && !was_offline {
            tracing::warn!("Auto-sync paused: no usable network connection");
        } else if !self.offline && was_offline {
            tracing::info!("Auto-sync resumed: network connection is back");
        }

        if let Some(cause) = self.pause_cause() {
            tracing::debug!(cause = cause.as_str(), "Auto-sync is paused for this tick");
            return 0;
        }

        let now = self.clock.now();
        let due: Vec<(i64, String)> = self
            .accounts
            .iter()
            .filter(|(_, state)| state.next_run <= now)
            .map(|(account_id, state)| (*account_id, state.service.clone()))
            .collect();

        let mut attempted = 0usize;

        if !due.is_empty() {
            // Un servicio se drena en serie; los servicios corren en paralelo. El
            // motor canónico toma además `acquire_service_sync_gate`, así que esto
            // se compone con las peticiones manuales (#463).
            let provider = &self.provider;
            let results = drain_by_service(due, |account_id, service| {
                Box::pin(async move { provider.sync_account(account_id, &service).await })
            })
            .await;

            let finished_at = self.clock.now();
            for (account_id, _service, outcome) in results {
                attempted += 1;
                let Some(state) = self.accounts.get_mut(&account_id) else {
                    continue;
                };
                match outcome {
                    Ok(()) => {
                        state.consecutive_failures = 0;
                        state.last_failure = None;
                        state.next_run = finished_at
                            .checked_add(state.interval)
                            .unwrap_or(finished_at);
                        tracing::info!(
                            account_id,
                            service = %state.service,
                            interval_secs = state.interval.as_secs(),
                            "Scheduled sync completed"
                        );
                    }
                    Err(error) => {
                        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
                        // #448: la clase decide el siguiente turno. Una credencial
                        // rechazada se pausa hasta reautenticar (la cuenta sale del
                        // universo de participación en el siguiente reconcile); el
                        // techo de backoff es la red de seguridad para que un
                        // marcado que no persistió tampoco entre en bucle.
                        let failure = AccountFailure::classify(&error);
                        state.last_failure = Some(failure);
                        let (backoff, action) = match failure
                            .disposition(state.consecutive_failures)
                        {
                            AccountDisposition::PauseForReauth => (BACKOFF_MAX, "pause_for_reauth"),
                            AccountDisposition::RetryAfter(delay) => (delay, "retry_after"),
                            AccountDisposition::RecordGap => {
                                (backoff_for(state.consecutive_failures), "record_gap")
                            }
                        };
                        state.next_run = finished_at.checked_add(backoff).unwrap_or(finished_at);
                        tracing::warn!(
                            account_id,
                            service = %state.service,
                            consecutive_failures = state.consecutive_failures,
                            failure = failure.as_str(),
                            action,
                            backoff_secs = backoff.as_secs(),
                            "Scheduled sync failed: {}",
                            error
                        );
                    }
                }
            }
        }

        let template_now = self.clock.now();
        let due_templates: Vec<TemplateScheduleInput> = self
            .templates
            .values()
            .filter(|state| state.next_run <= template_now)
            .map(|state| state.input.clone())
            .collect();

        if !due_templates.is_empty() {
            let provider = &self.provider;
            let template_results = drain_templates_by_service(due_templates, |template| {
                Box::pin(async move { provider.sync_template(&template).await })
            })
            .await;

            let finished_at = self.clock.now();
            for (template_id, outcome) in template_results {
                attempted += 1;
                let Some(state) = self.templates.get_mut(&template_id) else {
                    continue;
                };
                match outcome {
                    Ok(()) => {
                        state.consecutive_failures = 0;
                        state.last_failure = None;
                        state.input.last_run_at = Some(finished_at);
                        state.next_run = finished_at
                            .checked_add(state.input.interval)
                            .unwrap_or(finished_at);
                        tracing::info!(
                            template_id,
                            name = %state.input.name,
                            source_service = %state.input.source_service,
                            destination_service = %state.input.destination_service,
                            interval_secs = state.input.interval.as_secs(),
                            "Scheduled migration template sync completed"
                        );
                    }
                    Err(error) => {
                        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
                        let failure = AccountFailure::classify(&error);
                        state.last_failure = Some(failure);
                        let (backoff, action) = match failure
                            .disposition(state.consecutive_failures)
                        {
                            AccountDisposition::PauseForReauth => (BACKOFF_MAX, "pause_for_reauth"),
                            AccountDisposition::RetryAfter(delay) => (delay, "retry_after"),
                            AccountDisposition::RecordGap => {
                                (backoff_for(state.consecutive_failures), "record_gap")
                            }
                        };
                        state.next_run = finished_at.checked_add(backoff).unwrap_or(finished_at);
                        tracing::warn!(
                            template_id,
                            name = %state.input.name,
                            source_service = %state.input.source_service,
                            destination_service = %state.input.destination_service,
                            consecutive_failures = state.consecutive_failures,
                            failure = failure.as_str(),
                            action,
                            backoff_secs = backoff.as_secs(),
                            "Scheduled migration template sync failed: {}",
                            error
                        );
                    }
                }
            }
        }

        attempted
    }

    /// State snapshot for [`scheduler_snapshot`] and the tests.
    pub fn snapshot(&self) -> SchedulerSnapshot {
        let cause = self.pause_cause();
        SchedulerSnapshot {
            auto_sync_enabled: self.auto_sync_enabled,
            paused: cause.is_some(),
            pause_cause: cause,
            accounts: self
                .accounts
                .iter()
                .map(|(account_id, state)| AccountScheduleState {
                    account_id: *account_id,
                    service: state.service.clone(),
                    next_run: Some(state.next_run),
                    paused: cause.is_some(),
                    pause_cause: cause,
                    consecutive_failures: state.consecutive_failures,
                    last_failure: state.last_failure,
                })
                .collect(),
            templates: self
                .templates
                .iter()
                .map(|(template_id, state)| TemplateScheduleState {
                    template_id: *template_id,
                    name: state.input.name.clone(),
                    source_service: state.input.source_service.clone(),
                    destination_service: state.input.destination_service.clone(),
                    next_run: Some(state.next_run),
                    paused: cause.is_some(),
                    pause_cause: cause,
                    consecutive_failures: state.consecutive_failures,
                    last_failure: state.last_failure,
                })
                .collect(),
        }
    }
}

fn snapshot_cell() -> &'static Mutex<SchedulerSnapshot> {
    static SNAPSHOT: std::sync::OnceLock<Mutex<SchedulerSnapshot>> = std::sync::OnceLock::new();
    SNAPSHOT.get_or_init(|| Mutex::new(SchedulerSnapshot::default()))
}

fn publish_snapshot(snapshot: SchedulerSnapshot) {
    *snapshot_cell().lock().expect("scheduler snapshot poisoned") = snapshot;
}

/// Superpone la pausa manual a una instantánea publicada. El bucle publica
/// cada [`SCHEDULER_TICK_SECS`], pero pausar o reanudar desde IPC (#464) debe
/// verse de inmediato y no hasta el siguiente tick.
fn snapshot_with_user_pause(mut snapshot: SchedulerSnapshot) -> SchedulerSnapshot {
    if USER_PAUSED.load(Ordering::SeqCst) {
        snapshot.paused = true;
        snapshot.pause_cause = Some(PauseCause::User);
    } else if snapshot.pause_cause == Some(PauseCause::User) {
        // La última publicación ocurrió con la pausa manual activa. Sin las
        // causas internas solo se puede conservar la que la instantánea sí
        // conoce; el siguiente tick republica la causa real (offline, entorno).
        snapshot.pause_cause = if snapshot.auto_sync_enabled {
            None
        } else {
            Some(PauseCause::AutoSyncDisabled)
        };
        snapshot.paused = snapshot.pause_cause.is_some();
    }

    for account in &mut snapshot.accounts {
        account.paused = snapshot.paused;
        account.pause_cause = snapshot.pause_cause;
    }
    for template in &mut snapshot.templates {
        template.paused = snapshot.paused;
        template.pause_cause = snapshot.pause_cause;
    }
    snapshot
}

/// Latest scheduler state: next turn per account plus the pause cause.
pub fn scheduler_snapshot() -> SchedulerSnapshot {
    snapshot_with_user_pause(
        snapshot_cell()
            .lock()
            .expect("scheduler snapshot poisoned")
            .clone(),
    )
}

/// Next turn of one account, if the scheduler already knows it.
pub fn next_run_for_account(account_id: i64) -> Option<SystemTime> {
    scheduler_snapshot()
        .accounts
        .into_iter()
        .find(|account| account.account_id == account_id)
        .and_then(|account| account.next_run)
}

/// Reflect a successful on-demand template run immediately in the published
/// snapshot so `get_sync_scheduler_state` clears prior failures right away.
pub fn record_template_manual_run_success(template_id: i64, next_run: Option<SystemTime>) {
    let mut snapshot = snapshot_cell().lock().expect("scheduler snapshot poisoned");
    if let Some(template) = snapshot
        .templates
        .iter_mut()
        .find(|item| item.template_id == template_id)
    {
        template.consecutive_failures = 0;
        template.last_failure = None;
        if let Some(next_run) = next_run {
            template.next_run = Some(next_run);
        }
    }
}

/// Reflect a failed on-demand template run immediately in the published
/// snapshot so `get_sync_scheduler_state` exposes the failure without waiting
/// for the next scheduler tick.
pub fn record_template_manual_run_failure(template_id: i64, error: &str) {
    let failure = AccountFailure::classify(error);
    let mut snapshot = snapshot_cell().lock().expect("scheduler snapshot poisoned");
    if let Some(template) = snapshot
        .templates
        .iter_mut()
        .find(|item| item.template_id == template_id)
    {
        template.consecutive_failures = template.consecutive_failures.saturating_add(1);
        template.last_failure = Some(failure);
    }
}

static USER_PAUSED: AtomicBool = AtomicBool::new(false);

/// Pause automatic syncs from the Rust surface (#464 will expose the IPC).
pub fn pause_auto_sync() {
    USER_PAUSED.store(true, Ordering::SeqCst);
}

/// Resume automatic syncs; an overdue account fires on the next tick.
pub fn resume_auto_sync() {
    USER_PAUSED.store(false, Ordering::SeqCst);
}

/// Whether the user paused automatic syncs.
pub fn is_auto_sync_paused() -> bool {
    USER_PAUSED.load(Ordering::SeqCst)
}

/// Parse the SQLite `accounts.last_synced` text (`CURRENT_TIMESTAMP` is
/// `YYYY-MM-DD HH:MM:SS` in UTC; RFC 3339 is accepted too).
fn parse_last_synced(raw: &str) -> Option<SystemTime> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }

    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S") {
        return unix_millis_to_system_time(naive.and_utc().timestamp_millis());
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f") {
        return unix_millis_to_system_time(naive.and_utc().timestamp_millis());
    }
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .and_then(|timestamp| unix_millis_to_system_time(timestamp.timestamp_millis()))
}

fn unix_millis_to_system_time(millis: i64) -> Option<SystemTime> {
    if millis >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_millis(millis as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_millis(millis.unsigned_abs()))
    }
}

async fn load_auto_sync_enabled(db: &crate::DbPool) -> bool {
    let row: Option<(bool,)> =
        sqlx::query_as("SELECT auto_sync_enabled FROM sync_settings WHERE id = 1")
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    // Sin fila (o con error de lectura) el auto-sync queda apagado: es opt-in.
    row.map(|(enabled,)| enabled).unwrap_or(false)
}

async fn load_last_synced(db: &crate::DbPool, account_id: i64) -> Option<SystemTime> {
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT last_synced FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
    row.and_then(|(raw,)| raw)
        .and_then(|raw| parse_last_synced(&raw))
}

/// Build the scheduler inputs from the persisted profiles. `active_participating_accounts`
/// already excludes accounts whose participation toggle is off.
async fn load_scheduled_accounts(db: &crate::DbPool) -> Result<Vec<AccountScheduleInput>, String> {
    let accounts = crate::sync::profile::active_participating_accounts(db).await?;
    let mut scheduled = Vec::with_capacity(accounts.len());

    for (account_id, service) in accounts {
        let profile = crate::sync::profile::load_sync_profile(db, account_id).await?;
        if !profile.enabled {
            continue;
        }
        let interval = interval_duration(profile.interval_hours.max(1) as u32, "hours");
        scheduled.push(AccountScheduleInput {
            account_id,
            service,
            interval,
            last_synced: load_last_synced(db, account_id).await,
        });
    }

    Ok(scheduled)
}

/// Load enabled scheduled migration templates from SQLite.
async fn load_scheduled_templates(
    db: &crate::DbPool,
) -> Result<Vec<TemplateScheduleInput>, String> {
    let rows = sqlx::query_as::<_, crate::models::MigrationTemplate>(
        "SELECT * FROM migration_templates WHERE schedule_enabled = 1 ORDER BY id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to load scheduled migration templates: {}", e))?;

    let mut scheduled = Vec::with_capacity(rows.len());
    for row in rows {
        let interval_hours = row.schedule_interval_hours.unwrap_or(24).max(1) as u32;
        let playlist_ids = row
            .playlist_ids
            .as_deref()
            .filter(|raw| !raw.trim().is_empty())
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .filter(|ids| !ids.is_empty());
        let last_run_at = row.last_run_at.as_deref().and_then(parse_last_synced);
        scheduled.push(TemplateScheduleInput {
            template_id: row.id,
            name: row.name,
            source_service: row.source_service,
            destination_service: row.destination_service,
            source_account_id: row.source_account_id,
            destination_account_id: row.destination_account_id,
            playlist_ids,
            interval: interval_duration(interval_hours, "hours"),
            last_run_at,
        });
    }

    Ok(scheduled)
}

/// Scheduler loop: re-reads the toggle and profiles on every tick, publishes
/// the observable state and fires due accounts and scheduled templates. The
/// first tick is immediate, which is the startup catch-up.
async fn scheduler_loop(app: tauri::AppHandle) {
    let mut core = SchedulerCore::new(
        SystemClock,
        CommandSyncProvider::new(app.clone()),
        SystemNetworkProbe,
    );

    let mut tick = tokio::time::interval(Duration::from_secs(SCHEDULER_TICK_SECS));
    // Un tick perdido (equipo suspendido) no debe encolar una ráfaga de syncs.
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tick.tick().await;

        let db = app.state::<crate::AppState>().db.clone();
        core.set_auto_sync_enabled(load_auto_sync_enabled(&db).await);
        core.set_user_paused(is_auto_sync_paused());
        core.set_environment_paused(crate::system_conditions::environment_pause_active());

        let mut loaded_any = false;
        match load_scheduled_accounts(&db).await {
            Ok(accounts) => {
                core.reconcile(&accounts);
                loaded_any = true;
            }
            Err(error) => {
                tracing::warn!("Scheduler could not load accounts: {}", error);
            }
        }

        match load_scheduled_templates(&db).await {
            Ok(templates) => {
                core.reconcile_templates(&templates);
                loaded_any = true;
            }
            Err(error) => {
                tracing::warn!(
                    "Scheduler could not load scheduled migration templates: {}",
                    error
                );
            }
        }

        if loaded_any {
            // Publica el próximo turno y la pausa antes de despachar: un
            // catch-up largo no debe dejar la superficie sin estado.
            publish_snapshot(core.snapshot());
            let attempted = core.tick().await;
            if attempted > 0 {
                tracing::info!(
                    dispatched = attempted,
                    "Scheduled sync cycle dispatched (catch-up included)"
                );
            }
        }

        publish_snapshot(core.snapshot());
    }
}

/// Arms the scheduled sync background task. Called once from `.setup()`.
pub fn start_sync_scheduler(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(scheduler_loop(app));
    tracing::info!(
        tick_secs = SCHEDULER_TICK_SECS,
        "Scheduled sync scheduler armed (catch-up on start, per-service queue)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;

    fn base_time() -> SystemTime {
        UNIX_EPOCH
            .checked_add(Duration::from_secs(1_700_000_000))
            .expect("base time")
    }

    fn before(base: SystemTime, delta: Duration) -> SystemTime {
        base.checked_sub(delta).expect("timestamp before base")
    }

    fn input(
        account_id: i64,
        service: &str,
        interval: Duration,
        last_synced: Option<SystemTime>,
    ) -> AccountScheduleInput {
        AccountScheduleInput {
            account_id,
            service: service.to_string(),
            interval,
            last_synced,
        }
    }

    #[derive(Default)]
    struct FakeProvider {
        calls: Mutex<Vec<(i64, String)>>,
        active: AtomicUsize,
        max_active: AtomicUsize,
        active_by_service: Mutex<std::collections::HashMap<String, usize>>,
        max_active_by_service: Mutex<std::collections::HashMap<String, usize>>,
        fail_once: Mutex<HashSet<i64>>,
        fail_always: Mutex<HashSet<i64>>,
        fail_messages: Mutex<std::collections::HashMap<i64, String>>,
        delay: Duration,
    }

    #[allow(dead_code)] // métodos sin uso tras la purga de tests
    impl FakeProvider {
        fn with_delay(delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                delay,
                ..Self::default()
            })
        }

        fn calls(&self) -> Vec<(i64, String)> {
            self.calls.lock().expect("calls").clone()
        }

        fn fail_once(&self, account_id: i64) {
            self.fail_once.lock().expect("fail once").insert(account_id);
        }

        fn fail_always(&self, account_id: i64) {
            self.fail_always
                .lock()
                .expect("fail always")
                .insert(account_id);
        }

        fn fail_with(&self, account_id: i64, message: &str) {
            self.fail_messages
                .lock()
                .expect("fail messages")
                .insert(account_id, message.to_string());
        }

        fn max_active(&self) -> usize {
            self.max_active.load(Ordering::SeqCst)
        }

        fn max_active_for(&self, service: &str) -> usize {
            self.max_active_by_service
                .lock()
                .expect("max active by service")
                .get(service)
                .copied()
                .unwrap_or(0)
        }

        fn bump_service(&self, service: &str, delta: isize) {
            let mut active = self.active_by_service.lock().expect("active by service");
            let current = active.entry(service.to_string()).or_insert(0);
            if delta > 0 {
                *current += delta as usize;
                let mut max = self
                    .max_active_by_service
                    .lock()
                    .expect("max active by service");
                let peak = max.entry(service.to_string()).or_insert(0);
                *peak = (*peak).max(*current);
            } else {
                *current = current.saturating_sub((-delta) as usize);
            }
        }
    }

    impl SyncProvider for FakeProvider {
        fn sync_account<'a>(
            &'a self,
            account_id: i64,
            service: &'a str,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async move {
                let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(active, Ordering::SeqCst);
                self.bump_service(service, 1);
                self.calls
                    .lock()
                    .expect("calls")
                    .push((account_id, service.to_string()));

                if !self.delay.is_zero() {
                    tokio::time::sleep(self.delay).await;
                }

                let failed_now = self
                    .fail_once
                    .lock()
                    .expect("fail once")
                    .remove(&account_id);
                let always_fails = self
                    .fail_always
                    .lock()
                    .expect("fail always")
                    .contains(&account_id);
                let custom_failure = self
                    .fail_messages
                    .lock()
                    .expect("fail messages")
                    .get(&account_id)
                    .cloned();

                self.bump_service(service, -1);
                self.active.fetch_sub(1, Ordering::SeqCst);

                if failed_now || always_fails || custom_failure.is_some() {
                    Err(custom_failure
                        .unwrap_or_else(|| format!("fake failure for account {}", account_id)))
                } else {
                    Ok(())
                }
            })
        }
    }

    #[derive(Clone)]
    struct FakeNetwork {
        online: Arc<AtomicBool>,
    }

    impl FakeNetwork {
        fn new(online: bool) -> Self {
            Self {
                online: Arc::new(AtomicBool::new(online)),
            }
        }

        fn set(&self, online: bool) {
            self.online.store(online, Ordering::SeqCst);
        }
    }

    impl NetworkProbe for FakeNetwork {
        fn is_online<'a>(&'a self) -> BoxFuture<'a, Option<bool>> {
            Box::pin(async move { Some(self.online.load(Ordering::SeqCst)) })
        }
    }

    fn day() -> Duration {
        Duration::from_secs(24 * 60 * 60)
    }

    #[test]
    fn interval_duration_maps_persisted_units() {
        assert_eq!(interval_duration(15, "minutes"), Duration::from_secs(900));
        assert_eq!(interval_duration(2, "hours"), Duration::from_secs(7200));
        assert_eq!(interval_duration(1, "days"), Duration::from_secs(86400));
        // Singular y mayúsculas también se aceptan.
        assert_eq!(interval_duration(30, "Minutes"), Duration::from_secs(1800));
        // Unidad desconocida → horas; valor ≤ 0 → 1.
        assert_eq!(interval_duration(3, "weeks"), Duration::from_secs(3 * 3600));
        assert_eq!(interval_duration(0, "hours"), Duration::from_secs(3600));
    }

    #[test]
    fn last_synced_parses_sqlite_and_rfc3339() {
        let expected = UNIX_EPOCH
            .checked_add(Duration::from_secs(1_700_000_000))
            .expect("expected timestamp");
        assert_eq!(
            parse_last_synced("2023-11-14 22:13:20"),
            Some(expected),
            "SQLite CURRENT_TIMESTAMP format"
        );
        assert_eq!(
            parse_last_synced("2023-11-14T22:13:20Z"),
            Some(expected),
            "RFC 3339 format"
        );
        assert_eq!(parse_last_synced(""), None);
        assert_eq!(parse_last_synced("not a timestamp"), None);
    }

    #[tokio::test]
    async fn catch_up_fires_overdue_account_without_waiting_a_full_interval() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(25 * 60 * 60))),
        )]);

        assert_eq!(
            core.tick().await,
            1,
            "overdue account fires on the first tick"
        );
        assert_eq!(provider.calls(), vec![(1, "qobuz".to_string())]);

        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 0);
        assert_eq!(
            state.next_run,
            Some(start + day()),
            "next turn is a full interval after the successful run"
        );
    }

    #[tokio::test]
    async fn account_inside_its_interval_waits_for_the_next_turn() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(60 * 60))),
        )]);

        assert_eq!(core.tick().await, 0);
        assert!(provider.calls().is_empty());

        clock.advance(Duration::from_secs(23 * 60 * 60));
        assert_eq!(core.tick().await, 1, "fires exactly when the interval ends");
    }

    #[tokio::test]
    async fn failure_retries_with_exponential_backoff() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_once(1);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(25 * 60 * 60))),
        )]);

        assert_eq!(core.tick().await, 1);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(
            state.next_run,
            Some(start + BACKOFF_BASE),
            "first failure waits the base backoff"
        );

        // A hair before the deadline: still waiting.
        clock.advance(BACKOFF_BASE - Duration::from_secs(1));
        assert_eq!(core.tick().await, 0);
        assert_eq!(provider.calls().len(), 1);

        // At the deadline the retry runs and the success clears the backoff.
        clock.advance(Duration::from_secs(1));
        assert_eq!(core.tick().await, 1);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 0);
        assert_eq!(
            state.next_run,
            Some(start + BACKOFF_BASE + day()),
            "a successful retry returns to the normal interval"
        );
    }

    #[tokio::test]
    async fn a_provider_outage_backs_off_without_pausing_the_account() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_with(1, "HTTP 503 Service Unavailable");
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(25 * 60 * 60))),
        )]);

        assert_eq!(core.tick().await, 1);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(
            state.next_run,
            Some(start + BACKOFF_BASE),
            "un 5xx es proveedor no disponible: reintenta con backoff"
        );
        assert_eq!(
            state.last_failure,
            Some(AccountFailure::ProviderUnavailable),
            "#449: la ficha distingue proveedor no disponible de credencial inválida"
        );

        clock.advance(BACKOFF_BASE);
        assert_eq!(core.tick().await, 1, "el proveedor vuelve a intentarse");
        assert_eq!(
            core.snapshot().accounts[0].next_run,
            Some(start + BACKOFF_BASE + BACKOFF_BASE * 2),
            "el segundo 5xx duplica el backoff"
        );
    }

    #[tokio::test]
    async fn an_expired_credential_does_not_enter_a_tight_retry_loop() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_with(1, "RequiresAuth: HTTP 401 Unauthorized");
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(25 * 60 * 60))),
        )]);

        assert_eq!(core.tick().await, 1);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(
            state.next_run,
            Some(start + BACKOFF_MAX),
            "una credencial rechazada no se reintenta al ritmo de un fallo de red"
        );
        assert_eq!(
            state.last_failure,
            Some(AccountFailure::AuthExpired),
            "#449: el aviso sabe que fue la credencial, no el proveedor"
        );

        clock.advance(BACKOFF_MAX - Duration::from_secs(1));
        assert_eq!(core.tick().await, 0, "no hay reintento antes del techo");
        assert_eq!(provider.calls().len(), 1);
    }

    #[tokio::test]
    async fn persisted_last_synced_during_a_failure_does_not_erase_the_backoff() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_always(1);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));
        let overdue = before(start, Duration::from_secs(25 * 60 * 60));

        core.reconcile(&[input(1, "qobuz", day(), Some(overdue))]);
        assert_eq!(core.tick().await, 1);

        // The engine wrote `last_synced` while failing. The next reconcile
        // must keep the backoff deadline instead of jumping a full interval.
        core.reconcile(&[input(1, "qobuz", day(), Some(start))]);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 1);
        assert_eq!(state.next_run, Some(start + BACKOFF_BASE));

        clock.advance(Duration::from_secs(1));
        assert_eq!(
            core.tick().await,
            0,
            "the retry still waits for the backoff deadline"
        );
    }

    #[tokio::test]
    async fn one_failure_does_not_block_other_accounts_or_services() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_always(1);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        let overdue = Some(before(start, Duration::from_secs(25 * 60 * 60)));
        core.reconcile(&[
            input(1, "qobuz", day(), overdue),
            input(2, "qobuz", day(), overdue),
            input(3, "tidal", day(), overdue),
        ]);

        assert_eq!(core.tick().await, 3, "all due accounts are attempted");
        let snapshot = core.snapshot();
        let failed = snapshot
            .accounts
            .iter()
            .find(|account| account.account_id == 1)
            .expect("failed account");
        assert_eq!(failed.consecutive_failures, 1);
        assert_eq!(failed.next_run, Some(start + BACKOFF_BASE));

        for account_id in [2, 3] {
            let healthy = snapshot
                .accounts
                .iter()
                .find(|account| account.account_id == account_id)
                .expect("healthy account");
            assert_eq!(healthy.consecutive_failures, 0);
            assert_eq!(healthy.next_run, Some(start + day()));
        }
    }

    #[tokio::test]
    async fn offline_pauses_and_reconnection_resumes_the_same_account() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let network = FakeNetwork::new(false);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), network.clone());

        let overdue = Some(before(start, Duration::from_secs(25 * 60 * 60)));
        core.reconcile(&[input(1, "qobuz", day(), overdue)]);

        assert_eq!(core.tick().await, 0, "offline dispatch is skipped");
        assert!(provider.calls().is_empty());
        let snapshot = core.snapshot();
        assert!(snapshot.paused);
        assert_eq!(snapshot.pause_cause, Some(PauseCause::Offline));
        assert_eq!(
            snapshot.accounts[0].pause_cause,
            Some(PauseCause::Offline),
            "the cause is observable per account"
        );

        network.set(true);
        assert_eq!(core.tick().await, 1, "reconnection resumes immediately");
        assert_eq!(provider.calls().len(), 1);
        let snapshot = core.snapshot();
        assert!(!snapshot.paused);
        assert_eq!(snapshot.pause_cause, None);
    }

    #[tokio::test]
    async fn user_pause_and_the_master_toggle_stop_dispatch() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));
        let overdue = Some(before(start, Duration::from_secs(25 * 60 * 60)));
        core.reconcile(&[input(1, "qobuz", day(), overdue)]);

        core.set_user_paused(true);
        assert_eq!(core.tick().await, 0);
        assert_eq!(core.pause_cause(), Some(PauseCause::User));

        core.set_user_paused(false);
        core.set_auto_sync_enabled(false);
        assert_eq!(core.tick().await, 0);
        assert_eq!(core.pause_cause(), Some(PauseCause::AutoSyncDisabled));

        core.set_auto_sync_enabled(true);
        assert_eq!(core.tick().await, 1);
    }

    #[tokio::test]
    async fn unchecked_interval_change_recomputes_from_last_sync() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));
        let last = before(start, Duration::from_secs(25 * 60 * 60));

        core.reconcile(&[input(1, "qobuz", day(), Some(last))]);
        assert_eq!(core.tick().await, 1);

        // The profile moves to 26 h: last_synced + 26 h is in the future.
        core.reconcile(&[input(
            1,
            "qobuz",
            Duration::from_secs(26 * 60 * 60),
            Some(last),
        )]);
        assert_eq!(core.tick().await, 0);
    }

    #[test]
    fn reconcile_drops_accounts_that_no_longer_participate() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        let mut core = SchedulerCore::new(clock, provider, FakeNetwork::new(true));

        core.reconcile(&[
            input(1, "qobuz", day(), None),
            input(2, "tidal", day(), None),
        ]);
        assert_eq!(core.snapshot().accounts.len(), 2);

        core.reconcile(&[input(1, "qobuz", day(), None)]);
        let snapshot = core.snapshot();
        assert_eq!(snapshot.accounts.len(), 1);
        assert_eq!(snapshot.accounts[0].account_id, 1);
    }

    // ----- Cola de peticiones manuales (#463) -----

    #[derive(Default)]
    struct PhaseRecorder {
        phases: Mutex<Vec<(String, Option<i64>, String)>>,
    }

    impl PhaseRecorder {
        fn phases(&self) -> Vec<(String, Option<i64>, String)> {
            self.phases.lock().unwrap().clone()
        }
    }

    impl crate::commands::SyncProgressEmitter for PhaseRecorder {
        fn emit_sync_progress(&self, event: &crate::commands::SyncProgressEvent) {
            self.phases.lock().unwrap().push((
                event.service.clone(),
                event.account_id,
                event.phase.clone(),
            ));
        }
    }

    #[tokio::test]
    async fn drain_by_service_serializes_a_service_and_parallelizes_services() {
        let active_by_service: Mutex<std::collections::HashMap<String, usize>> = Mutex::default();
        let max_by_service: Mutex<std::collections::HashMap<String, usize>> = Mutex::default();
        let active = AtomicUsize::new(0);
        let max_active = AtomicUsize::new(0);

        let accounts = vec![
            (1, "qobuz".to_string()),
            (2, "deezer".to_string()),
            (3, "Qobuz".to_string()),
            (4, "tidal".to_string()),
        ];
        let results = drain_by_service(accounts, |account_id, service| {
            let active_by_service = &active_by_service;
            let max_by_service = &max_by_service;
            let active = &active;
            let max_active = &max_active;
            Box::pin(async move {
                let key = service.to_lowercase();
                {
                    let mut by_service = active_by_service.lock().unwrap();
                    let now = by_service.entry(key.clone()).or_default();
                    *now += 1;
                    let mut max = max_by_service.lock().unwrap();
                    let peak = max.entry(key.clone()).or_default();
                    *peak = (*peak).max(*now);
                }
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                max_active.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(40)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                *active_by_service.lock().unwrap().get_mut(&key).unwrap() -= 1;
                account_id * 10
            })
        })
        .await;

        let mut seen: Vec<(i64, String, i64)> = results;
        seen.sort();
        assert_eq!(
            seen,
            vec![
                (1, "qobuz".to_string(), 10),
                (2, "deezer".to_string(), 20),
                (3, "Qobuz".to_string(), 30),
                (4, "tidal".to_string(), 40),
            ],
            "cada cuenta corre una vez y conserva su servicio original"
        );
        let max = max_by_service.lock().unwrap().clone();
        assert_eq!(max.get("qobuz"), Some(&1), "qobuz/Qobuz comparten cola");
        assert!(
            max_active.load(Ordering::SeqCst) >= 2,
            "servicios distintos corren en paralelo"
        );
    }

    #[tokio::test]
    async fn manual_turn_announces_queued_when_the_service_is_busy() {
        let busy =
            crate::services::concurrency_manager::acquire_service_sync_gate("manual-turn-busy")
                .await;
        let recorder = PhaseRecorder::default();
        request_manual_turn("Manual-Turn-Busy", Some(9), Some(&recorder), async {}).await;
        assert_eq!(
            recorder.phases(),
            vec![(
                "Manual-Turn-Busy".to_string(),
                Some(9),
                "queued".to_string()
            )]
        );
        drop(busy);

        // Sin emisor no hay a quién avisar, pero la corrida sigue su curso.
        let busy =
            crate::services::concurrency_manager::acquire_service_sync_gate("manual-turn-busy")
                .await;
        let ran = request_manual_turn("manual-turn-busy", None, None::<&PhaseRecorder>, async {
            true
        })
        .await;
        assert!(ran);
        drop(busy);
    }

    #[derive(Default)]
    struct FakeTemplateProvider {
        account_calls: Mutex<Vec<(i64, String)>>,
        template_calls: Mutex<Vec<i64>>,
        active: AtomicUsize,
        max_active: AtomicUsize,
        active_by_service: Mutex<std::collections::HashMap<String, usize>>,
        max_active_by_service: Mutex<std::collections::HashMap<String, usize>>,
        fail_templates: Mutex<std::collections::HashMap<i64, String>>,
        delay: Duration,
    }

    impl FakeTemplateProvider {
        fn with_delay(delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                delay,
                ..Self::default()
            })
        }

        fn template_calls(&self) -> Vec<i64> {
            self.template_calls.lock().expect("template calls").clone()
        }

        fn fail_template(&self, template_id: i64, message: &str) {
            self.fail_templates
                .lock()
                .expect("fail templates")
                .insert(template_id, message.to_string());
        }

        fn bump(&self, service: &str, delta: isize) {
            let key = service.to_lowercase();
            let mut active = self.active_by_service.lock().expect("active");
            let current = active.entry(key.clone()).or_insert(0);
            if delta > 0 {
                *current += delta as usize;
                let mut max = self.max_active_by_service.lock().expect("max");
                let peak = max.entry(key).or_insert(0);
                *peak = (*peak).max(*current);
            } else {
                *current = current.saturating_sub((-delta) as usize);
            }
        }

        fn max_active_for(&self, service: &str) -> usize {
            self.max_active_by_service
                .lock()
                .expect("max")
                .get(&service.to_lowercase())
                .copied()
                .unwrap_or(0)
        }
    }

    impl SyncProvider for FakeTemplateProvider {
        fn sync_account<'a>(
            &'a self,
            account_id: i64,
            service: &'a str,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async move {
                self.account_calls
                    .lock()
                    .expect("account calls")
                    .push((account_id, service.to_string()));
                Ok(())
            })
        }

        fn sync_template<'a>(
            &'a self,
            template: &'a TemplateScheduleInput,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async move {
                let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(active, Ordering::SeqCst);
                self.bump(&template.source_service, 1);
                if template.destination_service.to_lowercase()
                    != template.source_service.to_lowercase()
                {
                    self.bump(&template.destination_service, 1);
                }
                self.template_calls
                    .lock()
                    .expect("template calls")
                    .push(template.template_id);

                if !self.delay.is_zero() {
                    tokio::time::sleep(self.delay).await;
                }

                let failure = self
                    .fail_templates
                    .lock()
                    .expect("fail templates")
                    .get(&template.template_id)
                    .cloned();

                self.bump(&template.source_service, -1);
                if template.destination_service.to_lowercase()
                    != template.source_service.to_lowercase()
                {
                    self.bump(&template.destination_service, -1);
                }
                self.active.fetch_sub(1, Ordering::SeqCst);

                match failure {
                    Some(msg) => Err(msg),
                    None => Ok(()),
                }
            })
        }
    }

    fn template_input(
        template_id: i64,
        source: &str,
        dest: &str,
        interval: Duration,
        last_run_at: Option<SystemTime>,
    ) -> TemplateScheduleInput {
        TemplateScheduleInput {
            template_id,
            name: format!("Template {template_id}"),
            source_service: source.to_string(),
            destination_service: dest.to_string(),
            source_account_id: Some(1),
            destination_account_id: Some(2),
            playlist_ids: Some(vec!["pl-1".to_string()]),
            interval,
            last_run_at,
        }
    }

    #[tokio::test]
    async fn scheduled_template_dispatches_once_per_interval_and_catches_up_without_burst() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeTemplateProvider::default());
        let network = FakeNetwork::new(true);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), network);

        // Overdue by 3 days (3 missed daily intervals) — catch-up must run at most once.
        let three_days_ago = Some(before(start, Duration::from_secs(72 * 60 * 60)));
        core.reconcile_templates(&[template_input(
            10,
            "spotify",
            "qobuz",
            day(),
            three_days_ago,
        )]);

        assert_eq!(core.tick().await, 1);
        assert_eq!(provider.template_calls(), vec![10]);
        let snapshot = core.snapshot();
        assert_eq!(snapshot.templates.len(), 1);
        assert_eq!(snapshot.templates[0].next_run, Some(start + day()));

        // Advancing 12h is still before next_run -> no dispatch.
        clock.advance(Duration::from_secs(12 * 60 * 60));
        assert_eq!(core.tick().await, 0);
        assert_eq!(provider.template_calls(), vec![10]);

        // Advancing another 12h reaches next_run -> dispatches again.
        clock.advance(Duration::from_secs(12 * 60 * 60));
        assert_eq!(core.tick().await, 1);
        assert_eq!(provider.template_calls(), vec![10, 10]);
    }

    #[tokio::test]
    async fn pause_offline_and_environment_rules_halt_scheduled_templates_and_resume_catches_up() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeTemplateProvider::default());
        let network = FakeNetwork::new(true);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), network.clone());

        core.reconcile_templates(&[template_input(11, "spotify", "qobuz", day(), None)]);

        // User pause stops template immediately.
        core.set_user_paused(true);
        assert_eq!(core.tick().await, 0);
        assert!(core.snapshot().templates[0].paused);
        assert_eq!(
            core.snapshot().templates[0].pause_cause,
            Some(PauseCause::User)
        );

        // Offline stops template.
        core.set_user_paused(false);
        network.set(false);
        assert_eq!(core.tick().await, 0);
        assert_eq!(
            core.snapshot().templates[0].pause_cause,
            Some(PauseCause::Offline)
        );

        // Environment pause (metered / low battery) stops template.
        network.set(true);
        core.set_environment_paused(true);
        assert_eq!(core.tick().await, 0);
        assert_eq!(
            core.snapshot().templates[0].pause_cause,
            Some(PauseCause::Environment)
        );

        // Resuming dispatches overdue template on next tick.
        core.set_environment_paused(false);
        assert_eq!(core.tick().await, 1);
        assert_eq!(provider.template_calls(), vec![11]);
    }

    #[tokio::test]
    async fn failed_template_applies_backoff_and_auth_classification_without_halting_others() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeTemplateProvider::default());
        provider.fail_template(21, "RequiresAuth: HTTP 401 token expired");
        provider.fail_template(22, "HTTP 503 service temporarily unavailable");

        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));
        core.reconcile_templates(&[
            template_input(21, "spotify", "qobuz", day(), None),
            template_input(22, "tidal", "qobuz", day(), None),
            template_input(23, "deezer", "tidal", day(), None),
        ]);

        assert_eq!(core.tick().await, 3);
        let snapshot = core.snapshot();

        let auth_failed = snapshot
            .templates
            .iter()
            .find(|t| t.template_id == 21)
            .expect("template 21");
        assert_eq!(auth_failed.consecutive_failures, 1);
        assert_eq!(auth_failed.last_failure, Some(AccountFailure::AuthExpired));
        assert_eq!(auth_failed.next_run, Some(start + BACKOFF_MAX));

        let transient_failed = snapshot
            .templates
            .iter()
            .find(|t| t.template_id == 22)
            .expect("template 22");
        assert_eq!(transient_failed.consecutive_failures, 1);
        assert_eq!(
            transient_failed.last_failure,
            Some(AccountFailure::ProviderUnavailable)
        );
        assert_eq!(transient_failed.next_run, Some(start + BACKOFF_BASE));

        let healthy = snapshot
            .templates
            .iter()
            .find(|t| t.template_id == 23)
            .expect("template 23");
        assert_eq!(healthy.consecutive_failures, 0);
        assert_eq!(healthy.last_failure, None);
        assert_eq!(healthy.next_run, Some(start + day()));

        // Second transient failure doubles the backoff.
        clock.advance(BACKOFF_BASE);
        assert_eq!(core.tick().await, 1);
        let snapshot2 = core.snapshot();
        let transient_failed2 = snapshot2
            .templates
            .iter()
            .find(|t| t.template_id == 22)
            .expect("template 22");
        assert_eq!(transient_failed2.consecutive_failures, 2);
        assert_eq!(
            transient_failed2.next_run,
            Some(start + BACKOFF_BASE + backoff_for(2))
        );
    }

    #[tokio::test]
    async fn scheduled_templates_serialize_on_shared_services_and_run_disjoint_in_parallel() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = FakeTemplateProvider::with_delay(Duration::from_millis(40));
        let mut core = SchedulerCore::new(clock, provider.clone(), FakeNetwork::new(true));

        // 31 & 32 share "qobuz" (dest vs source) -> must serialize.
        // 33 uses disjoint ("deezer" -> "apple_music") -> runs in parallel.
        core.reconcile_templates(&[
            template_input(31, "spotify", "qobuz", day(), None),
            template_input(32, "Qobuz", "tidal", day(), None),
            template_input(33, "deezer", "apple_music", day(), None),
        ]);

        assert_eq!(core.tick().await, 3);
        assert_eq!(
            provider.max_active_for("qobuz"),
            1,
            "templates sharing qobuz must never overlap"
        );
        assert!(
            provider.max_active.load(Ordering::SeqCst) >= 2,
            "disjoint service pairs run in parallel"
        );
    }
}
