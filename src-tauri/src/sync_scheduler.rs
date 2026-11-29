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

/// Seam that runs one account sync. The production implementation delegates to
/// the canonical engine; tests inject a fake and never touch the network.
pub trait SyncProvider: Send + Sync {
    fn sync_account<'a>(
        &'a self,
        account_id: i64,
        service: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;
}

impl<T: SyncProvider + ?Sized> SyncProvider for std::sync::Arc<T> {
    fn sync_account<'a>(
        &'a self,
        account_id: i64,
        service: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        (**self).sync_account(account_id, service)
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

/// Observable scheduler state. Empty until the scheduler starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerSnapshot {
    pub auto_sync_enabled: bool,
    pub paused: bool,
    pub pause_cause: Option<PauseCause>,
    pub accounts: Vec<AccountScheduleState>,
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

    /// One scheduler turn. Probes connectivity, dispatches every due account
    /// grouped by service (serial inside a group, parallel between groups) and
    /// records the result per account. Returns how many accounts were attempted.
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

        if due.is_empty() {
            return 0;
        }

        // Un servicio se drena en serie; los servicios corren en paralelo. El
        // motor canónico toma además `acquire_service_sync_gate`, así que esto
        // se compone con las peticiones manuales (#463).
        let provider = &self.provider;
        let results = drain_by_service(due, |account_id, service| {
            Box::pin(async move { provider.sync_account(account_id, &service).await })
        })
        .await;

        let finished_at = self.clock.now();
        let mut attempted = 0usize;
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
                    let (backoff, action) = match failure.disposition(state.consecutive_failures) {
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

/// Scheduler loop: re-reads the toggle and profiles on every tick, publishes
/// the observable state and fires due accounts. The first tick is immediate,
/// which is the startup catch-up.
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

        match load_scheduled_accounts(&db).await {
            Ok(accounts) => {
                core.reconcile(&accounts);
                // Publica el próximo turno y la pausa antes de despachar: un
                // catch-up largo no debe dejar la superficie sin estado.
                publish_snapshot(core.snapshot());
                let attempted = core.tick().await;
                if attempted > 0 {
                    tracing::info!(
                        accounts = attempted,
                        "Scheduled sync cycle dispatched (catch-up included)"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("Scheduler could not load accounts: {}", error);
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
    fn backoff_doubles_and_caps() {
        assert_eq!(backoff_for(0), Duration::ZERO);
        assert_eq!(backoff_for(1), BACKOFF_BASE);
        assert_eq!(backoff_for(2), BACKOFF_BASE * 2);
        assert_eq!(backoff_for(3), BACKOFF_BASE * 4);
        assert_eq!(backoff_for(99), BACKOFF_MAX);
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
    async fn repeated_failures_double_the_backoff() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = Arc::new(FakeProvider::default());
        provider.fail_always(1);
        let mut core = SchedulerCore::new(clock.clone(), provider.clone(), FakeNetwork::new(true));

        core.reconcile(&[input(
            1,
            "qobuz",
            day(),
            Some(before(start, Duration::from_secs(25 * 60 * 60))),
        )]);

        assert_eq!(core.tick().await, 1);
        clock.advance(BACKOFF_BASE);
        assert_eq!(core.tick().await, 1);
        let state = &core.snapshot().accounts[0];
        assert_eq!(state.consecutive_failures, 2);
        assert_eq!(
            state.next_run,
            Some(start + BACKOFF_BASE + BACKOFF_BASE * 2)
        );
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
    async fn same_service_runs_serially() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = FakeProvider::with_delay(Duration::from_millis(10));
        let mut core = SchedulerCore::new(clock, provider.clone(), FakeNetwork::new(true));
        let overdue = Some(before(start, Duration::from_secs(25 * 60 * 60)));
        core.reconcile(&[
            input(1, "serial-service", day(), overdue),
            input(2, "serial-service", day(), overdue),
        ]);

        assert_eq!(core.tick().await, 2);
        assert_eq!(provider.max_active_for("serial-service"), 1);
        assert_eq!(provider.max_active(), 1);
    }

    #[tokio::test]
    async fn distinct_services_run_in_parallel() {
        let start = base_time();
        let clock = ManualClock::new(start);
        let provider = FakeProvider::with_delay(Duration::from_millis(10));
        let mut core = SchedulerCore::new(clock, provider.clone(), FakeNetwork::new(true));
        let overdue = Some(before(start, Duration::from_secs(25 * 60 * 60)));
        core.reconcile(&[
            input(1, "parallel-service-a", day(), overdue),
            input(2, "parallel-service-b", day(), overdue),
        ]);

        assert_eq!(core.tick().await, 2);
        assert_eq!(
            provider.max_active(),
            2,
            "two services must overlap instead of queueing on each other"
        );
        assert_eq!(provider.max_active_for("parallel-service-a"), 1);
        assert_eq!(provider.max_active_for("parallel-service-b"), 1);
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

    #[test]
    fn manual_pause_surface_round_trips() {
        resume_auto_sync();
        assert!(!is_auto_sync_paused());
        pause_auto_sync();
        assert!(is_auto_sync_paused());
        resume_auto_sync();
        assert!(!is_auto_sync_paused());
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

    /// Simula el motor canónico: toma la puerta por servicio y la retiene.
    async fn gated_engine_run(service: &str, hold: Duration, order: &Mutex<Vec<String>>) {
        let _gate = crate::services::concurrency_manager::acquire_service_sync_gate(service).await;
        order.lock().unwrap().push(format!("start:{service}"));
        tokio::time::sleep(hold).await;
        order.lock().unwrap().push(format!("end:{service}"));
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
    async fn manual_turn_runs_at_once_when_the_service_is_idle() {
        let recorder = PhaseRecorder::default();
        let value =
            request_manual_turn("manual-turn-idle", Some(7), Some(&recorder), async { 42 }).await;
        assert_eq!(value, 42);
        assert!(recorder.phases().is_empty(), "sin cola no hay aviso");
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

    #[tokio::test]
    async fn concurrent_manual_request_of_the_same_service_waits_its_turn() {
        let order: Arc<Mutex<Vec<String>>> = Arc::default();
        let first_recorder = Arc::new(PhaseRecorder::default());
        let second_recorder = Arc::new(PhaseRecorder::default());

        let first = {
            let order = Arc::clone(&order);
            let recorder = Arc::clone(&first_recorder);
            tokio::spawn(async move {
                request_manual_turn(
                    "manual-queue-qobuz",
                    Some(1),
                    Some(&*recorder),
                    gated_engine_run("manual-queue-qobuz", Duration::from_millis(200), &order),
                )
                .await
            })
        };
        // El primero ya tiene la puerta antes de que llegue el segundo.
        tokio::time::sleep(Duration::from_millis(50)).await;

        let second = {
            let order = Arc::clone(&order);
            let recorder = Arc::clone(&second_recorder);
            tokio::spawn(async move {
                request_manual_turn(
                    "manual-queue-qobuz",
                    Some(2),
                    Some(&*recorder),
                    gated_engine_run("manual-queue-qobuz", Duration::from_millis(10), &order),
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!second.is_finished(), "la segunda petición sigue en cola");

        first.await.unwrap();
        second.await.unwrap();

        assert!(first_recorder.phases().is_empty());
        assert_eq!(
            second_recorder.phases(),
            vec![(
                "manual-queue-qobuz".to_string(),
                Some(2),
                "queued".to_string()
            )],
            "la petición concurrente del mismo servicio se anuncia en cola"
        );
        assert_eq!(
            order.lock().unwrap().clone(),
            vec![
                "start:manual-queue-qobuz".to_string(),
                "end:manual-queue-qobuz".to_string(),
                "start:manual-queue-qobuz".to_string(),
                "end:manual-queue-qobuz".to_string(),
            ],
            "la segunda corrida no se solapa con la primera"
        );
    }

    #[tokio::test]
    async fn manual_request_of_another_service_runs_in_parallel() {
        let order: Arc<Mutex<Vec<String>>> = Arc::default();
        let recorder = Arc::new(PhaseRecorder::default());

        let long_run = {
            let order = Arc::clone(&order);
            tokio::spawn(async move {
                request_manual_turn(
                    "manual-parallel-qobuz",
                    Some(1),
                    None::<&PhaseRecorder>,
                    gated_engine_run("manual-parallel-qobuz", Duration::from_millis(300), &order),
                )
                .await
            })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;

        tokio::time::timeout(
            Duration::from_millis(200),
            request_manual_turn(
                "manual-parallel-deezer",
                Some(2),
                Some(&*recorder),
                gated_engine_run("manual-parallel-deezer", Duration::from_millis(10), &order),
            ),
        )
        .await
        .expect("otro servicio no espera la corrida en curso");
        assert!(recorder.phases().is_empty(), "otro servicio no se encola");
        assert!(!long_run.is_finished(), "la corrida larga sigue en curso");
        long_run.await.unwrap();
    }
}
