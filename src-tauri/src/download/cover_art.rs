//! Static cover-art retrieval shared by the download adapters.
//!
//! Callers keep ownership of their staging paths. This module only returns
//! immutable bytes; it never writes into a track's staging directory.

use futures_util::{FutureExt, StreamExt};
use reqwest::Client;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use syncify_core_domain::url_guard::{validate_url_syntax, OutboundUrlPolicy};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::download::http_client::validate_outbound_url;

const DEFAULT_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_CACHE_ENTRIES: usize = 64;
const MAX_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IN_FLIGHT: usize = 64;
const MAX_COVER_BYTES: usize = 16 * 1024 * 1024;

/// A cover payload and whether retrieval reused an earlier result.
#[derive(Debug, Clone)]
pub struct CoverFetch {
    pub bytes: Arc<[u8]>,
    pub cache_hit: bool,
}

/// The access and edition axes that identify one static cover resource.
///
/// `None` from [`CoverIdentity::new`] means the resource is ambiguous and must
/// not enter the shared cache.
#[derive(Debug, Clone, Eq, Hash, PartialEq)]
pub struct CoverIdentity {
    provider: String,
    account_id: i64,
    edition_id: String,
}

impl CoverIdentity {
    pub fn new(provider: &str, account_id: i64, edition_id: &str) -> Option<Self> {
        let provider = provider.trim();
        let edition_id = edition_id.trim();
        if provider.is_empty() || account_id <= 0 || edition_id.is_empty() {
            return None;
        }
        Some(Self {
            provider: provider.to_ascii_lowercase(),
            account_id,
            edition_id: edition_id.to_string(),
        })
    }
}

#[derive(Debug, Clone, Eq, Hash, PartialEq)]
struct CoverKey {
    url: String,
    identity: CoverIdentity,
}

impl CoverKey {
    fn new(
        url: &str,
        identity: CoverIdentity,
        policy: OutboundUrlPolicy,
    ) -> Result<Self, CoverError> {
        let validated = validate_url_syntax(url, policy)
            .map_err(|err| CoverError::InvalidUrl(err.to_string()))?;
        let mut parsed = validated.url().clone();
        // Fragments are client-side and never reach the server. Query strings
        // stay intact because they may select a size or carry access scope.
        parsed.set_fragment(None);
        Ok(Self {
            url: parsed.to_string(),
            identity,
        })
    }
}

/// Best-effort cover retrieval failure. Audio delivery does not depend on it.
#[derive(Debug, Clone)]
pub enum CoverError {
    InvalidUrl(String),
    Request(String),
    Http(reqwest::StatusCode),
    Empty,
    Body(String),
    Cancelled,
    TooLarge { limit: usize },
    FlightClosed,
}

impl std::fmt::Display for CoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl(error) => write!(f, "cover URL rejected: {error}"),
            Self::Request(error) => write!(f, "cover request failed: {error}"),
            Self::Http(status) => write!(f, "cover HTTP status {status}"),
            Self::Empty => f.write_str("cover payload was empty"),
            Self::Body(error) => write!(f, "cover body failed: {error}"),
            Self::Cancelled => f.write_str("cover request cancelled"),
            Self::TooLarge { limit } => write!(f, "cover payload exceeds {limit} bytes"),
            Self::FlightClosed => f.write_str("cover retrieval ended without a result"),
        }
    }
}

impl std::error::Error for CoverError {}

async fn wait_for_cancellation(token: Option<&CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

async fn download_cover(
    client: &Client,
    url: &str,
    max_bytes: usize,
    cancel_token: Option<&CancellationToken>,
    policy: OutboundUrlPolicy,
) -> Result<Arc<[u8]>, CoverError> {
    if let Err(err) = validate_outbound_url(url, policy).await {
        tracing::warn!(
            url = %redact_url_queries(url),
            error = %err,
            "[cover] Rejected unsafe cover URL"
        );
        return Err(CoverError::InvalidUrl(err.to_string()));
    }

    let response = tokio::select! {
        biased;
        _ = wait_for_cancellation(cancel_token) => return Err(CoverError::Cancelled),
        response = client.get(url).send() => {
            response.map_err(|error| CoverError::Request(error.to_string()))?
        }
    };
    if !response.status().is_success() {
        return Err(CoverError::Http(response.status()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(CoverError::TooLarge { limit: max_bytes });
    }

    let capacity = response
        .content_length()
        .and_then(|length| usize::try_from(length).ok())
        .unwrap_or(0)
        .min(max_bytes);
    let mut bytes = Vec::with_capacity(capacity);
    let mut stream = response.bytes_stream();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = wait_for_cancellation(cancel_token) => return Err(CoverError::Cancelled),
            chunk = stream.next() => {
                let Some(chunk) = chunk else {
                    break;
                };
                chunk.map_err(|error| CoverError::Body(error.to_string()))?
            }
        };
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoverError::TooLarge { limit: max_bytes });
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(CoverError::Empty);
    }
    Ok(Arc::from(bytes))
}

/// Fetch one cover without caching. This is also the safe path for ambiguous
/// resource identity and for callers whose cancellation must abort the request.
pub async fn fetch_cover_uncached(
    client: &Client,
    url: &str,
    cancel_token: Option<&CancellationToken>,
) -> Result<Arc<[u8]>, CoverError> {
    download_cover(
        client,
        url,
        MAX_COVER_BYTES,
        cancel_token,
        OutboundUrlPolicy::strict(),
    )
    .await
}

struct CacheConfig {
    ttl: Duration,
    max_entries: usize,
    max_bytes: usize,
    max_cover_bytes: usize,
    url_policy: OutboundUrlPolicy,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            ttl: DEFAULT_TTL,
            max_entries: MAX_CACHE_ENTRIES,
            max_bytes: MAX_CACHE_BYTES,
            max_cover_bytes: MAX_COVER_BYTES,
            url_policy: OutboundUrlPolicy::strict(),
        }
    }
}

struct ReadyCover {
    value: CoverFetch,
    inserted_at: Instant,
}

struct CacheState {
    ready: HashMap<CoverKey, ReadyCover>,
    lru: VecDeque<CoverKey>,
    in_flight: HashMap<CoverKey, watch::Receiver<Option<Result<CoverFetch, CoverError>>>>,
    bytes: usize,
}

impl CacheState {
    fn new() -> Self {
        Self {
            ready: HashMap::new(),
            lru: VecDeque::new(),
            in_flight: HashMap::new(),
            bytes: 0,
        }
    }

    fn touch(&mut self, key: &CoverKey) {
        if let Some(position) = self.lru.iter().position(|candidate| candidate == key) {
            self.lru.remove(position);
        }
        self.lru.push_back(key.clone());
    }

    fn purge_expired(&mut self, now: Instant, ttl: Duration) {
        self.ready
            .retain(|_, entry| now.saturating_duration_since(entry.inserted_at) < ttl);
        self.lru.retain(|key| self.ready.contains_key(key));
        self.bytes = self
            .ready
            .values()
            .map(|entry| entry.value.bytes.len())
            .sum();
    }

    fn remove_ready(&mut self, key: &CoverKey) {
        if let Some(entry) = self.ready.remove(key) {
            self.bytes -= entry.value.bytes.len();
        }
        self.lru.retain(|candidate| candidate != key);
    }

    fn insert_ready(&mut self, key: CoverKey, value: CoverFetch, config: &CacheConfig) {
        let size = value.bytes.len();
        if config.max_entries == 0 || config.max_bytes == 0 || size > config.max_bytes {
            return;
        }
        self.remove_ready(&key);
        while !self.ready.is_empty()
            && (self.ready.len() >= config.max_entries
                || self.bytes.saturating_add(size) > config.max_bytes)
        {
            let Some(oldest) = self.lru.pop_front() else {
                self.ready.clear();
                self.bytes = 0;
                break;
            };
            self.remove_ready(&oldest);
        }
        self.bytes += size;
        self.lru.push_back(key.clone());
        self.ready.insert(
            key,
            ReadyCover {
                value,
                inserted_at: Instant::now(),
            },
        );
    }
}

struct CacheInner {
    config: CacheConfig,
    state: Mutex<CacheState>,
    request_slots: Arc<Semaphore>,
}

/// Bounded, process-local cache for immutable static cover bytes.
#[derive(Clone)]
pub struct CoverCache {
    inner: Arc<CacheInner>,
}

impl CoverCache {
    pub fn new() -> Self {
        Self::with_policy(OutboundUrlPolicy::strict())
    }

    /// Construct a `CoverCache` with an explicit SSRF URL policy. Production
    /// callers must use [`CoverCache::new`] (strict); tests running against
    /// local mock servers may pass [`OutboundUrlPolicy::allow_loopback_for_test`].
    pub fn with_policy(url_policy: OutboundUrlPolicy) -> Self {
        Self {
            inner: Arc::new(CacheInner {
                config: CacheConfig {
                    url_policy,
                    ..CacheConfig::default()
                },
                state: Mutex::new(CacheState::new()),
                request_slots: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
            }),
        }
    }

    /// Fetch a cover, sharing one in-flight request and then reusing its bytes
    /// until TTL/eviction. A missing identity bypasses the cache but still
    /// enforces URL validation and shares the global request budget. Invalid
    /// URLs are rejected immediately without falling back to an uncached fetch.
    pub async fn fetch(
        &self,
        client: &Client,
        url: &str,
        identity: Option<&CoverIdentity>,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<CoverFetch, CoverError> {
        if cancel_token.is_some_and(CancellationToken::is_cancelled) {
            return Err(CoverError::Cancelled);
        }
        let Some(identity) = identity else {
            return self.fetch_uncached_limited(client, url, cancel_token).await;
        };
        let key = CoverKey::new(url, identity.clone(), self.inner.config.url_policy)?;

        match self.start(key, client.clone(), cancel_token).await? {
            Start::Hit(value) => Ok(value),
            Start::Flight {
                receiver,
                cache_hit,
            } => {
                let result = wait_for_flight(receiver, cancel_token).await;
                result.map(|mut value| {
                    value.cache_hit = cache_hit;
                    value
                })
            }
        }
    }

    async fn fetch_uncached_limited(
        &self,
        client: &Client,
        url: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<CoverFetch, CoverError> {
        let _permit = self.acquire_request_slot(cancel_token).await?;
        download_cover(
            client,
            url,
            self.inner.config.max_cover_bytes,
            cancel_token,
            self.inner.config.url_policy,
        )
        .await
        .map(|bytes| CoverFetch {
            bytes,
            cache_hit: false,
        })
    }

    async fn acquire_request_slot(
        &self,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<OwnedSemaphorePermit, CoverError> {
        tokio::select! {
            biased;
            _ = wait_for_cancellation(cancel_token) => Err(CoverError::Cancelled),
            permit = self.inner.request_slots.clone().acquire_owned() => {
                permit.map_err(|_| CoverError::FlightClosed)
            }
        }
    }

    fn lookup_locked(state: &mut CacheState, key: &CoverKey, ttl: Duration) -> Option<Start> {
        state.purge_expired(Instant::now(), ttl);
        if let Some(entry) = state.ready.get(key) {
            let bytes = entry.value.bytes.clone();
            state.touch(key);
            return Some(Start::Hit(CoverFetch {
                bytes,
                cache_hit: true,
            }));
        }
        state.in_flight.get(key).map(|receiver| Start::Flight {
            receiver: receiver.clone(),
            cache_hit: true,
        })
    }

    fn lookup(&self, key: &CoverKey) -> Option<Start> {
        let mut state = self.inner.state.lock().expect("cover cache mutex poisoned");
        Self::lookup_locked(&mut state, key, self.inner.config.ttl)
    }

    async fn start(
        &self,
        key: CoverKey,
        client: Client,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<Start, CoverError> {
        if let Some(start) = self.lookup(&key) {
            return Ok(start);
        }
        let permit = self.acquire_request_slot(cancel_token).await?;
        let (receiver, sender) = {
            let mut state = self.inner.state.lock().expect("cover cache mutex poisoned");
            // Recheck and insert under the same lock. Separate lookup/insert
            // steps let two first callers overwrite each other's receiver.
            if let Some(start) = Self::lookup_locked(&mut state, &key, self.inner.config.ttl) {
                return Ok(start);
            }
            let (sender, receiver) = watch::channel(None);
            state.in_flight.insert(key.clone(), receiver.clone());
            (receiver, sender)
        };

        let cache = self.clone();
        tokio::spawn(async move {
            cache.complete_flight(key, client, sender, permit).await;
        });
        Ok(Start::Flight {
            receiver,
            cache_hit: false,
        })
    }

    async fn complete_flight(
        &self,
        key: CoverKey,
        client: Client,
        sender: watch::Sender<Option<Result<CoverFetch, CoverError>>>,
        _permit: OwnedSemaphorePermit,
    ) {
        // #660 (F14): un pánico no puede dejar el vuelo registrado para siempre;
        // las siguientes peticiones de esta portada se unirían a él y fallarían.
        let result = std::panic::AssertUnwindSafe(download_cover(
            &client,
            &key.url,
            self.inner.config.max_cover_bytes,
            None,
            self.inner.config.url_policy,
        ))
        .catch_unwind()
        .await
        .unwrap_or(Err(CoverError::FlightClosed))
        .map(|bytes| CoverFetch {
            bytes,
            cache_hit: false,
        });

        {
            let mut state = self.inner.state.lock().expect("cover cache mutex poisoned");
            state.in_flight.remove(&key);
            if let Ok(value) = &result {
                state.insert_ready(key, value.clone(), &self.inner.config);
            }
        }
        let _ = sender.send(Some(result));
    }
}

impl Default for CoverCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl CoverCache {
    fn with_limits(
        ttl: Duration,
        max_entries: usize,
        max_bytes: usize,
        max_cover_bytes: usize,
        max_in_flight: usize,
    ) -> Self {
        Self {
            inner: Arc::new(CacheInner {
                config: CacheConfig {
                    ttl,
                    max_entries,
                    max_bytes,
                    max_cover_bytes,
                    url_policy: OutboundUrlPolicy::allow_loopback_for_test(),
                },
                state: Mutex::new(CacheState::new()),
                request_slots: Arc::new(Semaphore::new(max_in_flight)),
            }),
        }
    }
}

enum Start {
    Hit(CoverFetch),
    Flight {
        receiver: watch::Receiver<Option<Result<CoverFetch, CoverError>>>,
        cache_hit: bool,
    },
}

async fn wait_for_flight(
    mut receiver: watch::Receiver<Option<Result<CoverFetch, CoverError>>>,
    cancel_token: Option<&CancellationToken>,
) -> Result<CoverFetch, CoverError> {
    loop {
        if let Some(result) = receiver.borrow_and_update().clone() {
            return result;
        }
        tokio::select! {
            biased;
            _ = wait_for_cancellation(cancel_token) => return Err(CoverError::Cancelled),
            changed = receiver.changed() => {
                if changed.is_err() && receiver.borrow().is_none() {
                    return Err(CoverError::FlightClosed);
                }
            }
        }
    }
}

static TEST_ALLOW_LOOPBACK_COVERS: AtomicUsize = AtomicUsize::new(0);

/// RAII guard for local-mock tests exercising production cover-fetching
/// entrypoints (`fetch_cover` / `fetch_first_cover`) against loopback
/// (`http://127.0.0.1`). Dropping the guard restores strict SSRF validation.
pub struct LoopbackCoverGuard {
    _private: (),
}

impl Drop for LoopbackCoverGuard {
    fn drop(&mut self) {
        TEST_ALLOW_LOOPBACK_COVERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Explicitly opts the shared cover cache into `OutboundUrlPolicy::allow_loopback_for_test()`
/// for the lifetime of the returned guard. Never call this in production code.
pub fn allow_loopback_covers_for_test() -> LoopbackCoverGuard {
    TEST_ALLOW_LOOPBACK_COVERS.fetch_add(1, Ordering::AcqRel);
    LoopbackCoverGuard { _private: () }
}

fn shared_cache() -> &'static CoverCache {
    static STRICT_CACHE: OnceLock<CoverCache> = OnceLock::new();
    static LOOPBACK_CACHE: OnceLock<CoverCache> = OnceLock::new();
    if TEST_ALLOW_LOOPBACK_COVERS.load(Ordering::Acquire) > 0 {
        LOOPBACK_CACHE
            .get_or_init(|| CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test()))
    } else {
        STRICT_CACHE.get_or_init(CoverCache::new)
    }
}

/// Variantes de una portada de Qobuz, de mayor a menor resolución (#849).
///
/// La API de Qobuz entrega `image.large` como `<id>_600.jpg`; el CDN sirve el
/// mismo recurso como `<id>_max.jpg` y `<id>_org.jpg` (el original subido).
/// Se prueba primero `_max` (acotada), luego `_org`, y la URL original queda
/// siempre al final como último recurso. Una URL que no es de Qobuz, no es
/// `_<ancho>.jpg` o ya es `_max`/`_org` se devuelve sin tocar.
pub fn qobuz_cover_url_candidates(url: &str) -> Vec<String> {
    let original = url.trim();
    let fallback = vec![original.to_string()];
    let Ok(parsed) = reqwest::Url::parse(original) else {
        return fallback;
    };
    let host_ok = parsed.host_str().is_some_and(|host| {
        let host = host.to_ascii_lowercase();
        host == "qobuz.com" || host.ends_with(".qobuz.com")
    });
    if !host_ok || !matches!(parsed.scheme(), "http" | "https") {
        return fallback;
    }
    let path = parsed.path();
    let Some((dir, file)) = path.rsplit_once('/') else {
        return fallback;
    };
    let Some(stem) = file.strip_suffix(".jpg") else {
        return fallback;
    };
    let Some((id, width)) = stem.rsplit_once('_') else {
        return fallback;
    };
    if id.is_empty() || width.is_empty() || !width.bytes().all(|b| b.is_ascii_digit()) {
        return fallback;
    }
    let mut candidates = Vec::with_capacity(3);
    for variant in ["max", "org"] {
        let mut upgraded = parsed.clone();
        upgraded.set_path(&format!("{dir}/{id}_{variant}.jpg"));
        candidates.push(upgraded.to_string());
    }
    candidates.push(original.to_string());
    candidates
}

/// #862: quita query y fragmento de toda URL `http(s)` embebida en `text`
/// (mensajes de reqwest, URLs sueltas). Las URLs firmadas del CDN llevan el
/// token en la query; no deben llegar a logs ni a `error_message`.
pub fn redact_url_queries(text: &str) -> String {
    syncify_core_domain::url_guard::redact_url_queries(text)
}

/// Resultado de un intento de portada que no produjo bytes válidos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverAttempt {
    /// URL ya redactada (sin query ni fragmento).
    pub url: String,
    pub status: Option<u16>,
    /// Tamaño recibido cuando el servidor respondió con un cuerpo.
    pub bytes: Option<usize>,
    pub error: String,
}

/// Qué devolvió recorrer una lista de candidatas: la primera portada válida
/// (si la hay) y el motivo de cada candidata descartada antes de ella.
#[derive(Debug)]
pub struct CoverSearch {
    pub cover: Option<CoverFetch>,
    pub attempts: Vec<CoverAttempt>,
}

/// #862: prueba las candidatas en orden hasta que una devuelve bytes válidos.
/// Cada fallo se registra con URL redactada, estado HTTP y tamaño. Solo la
/// cancelación es un `Err`: una portada ausente no debe tumbar la entrega.
pub async fn fetch_first_cover(
    client: &Client,
    candidates: &[String],
    identity: Option<&CoverIdentity>,
    cancel_token: Option<&CancellationToken>,
) -> Result<CoverSearch, CoverError> {
    fetch_first_cover_with_cache(shared_cache(), client, candidates, identity, cancel_token).await
}

async fn fetch_first_cover_with_cache(
    cache: &CoverCache,
    client: &Client,
    candidates: &[String],
    identity: Option<&CoverIdentity>,
    cancel_token: Option<&CancellationToken>,
) -> Result<CoverSearch, CoverError> {
    let mut attempts = Vec::new();
    for candidate in candidates {
        match cache.fetch(client, candidate, identity, cancel_token).await {
            Ok(cover) => {
                return Ok(CoverSearch {
                    cover: Some(cover),
                    attempts,
                })
            }
            Err(CoverError::Cancelled) => return Err(CoverError::Cancelled),
            Err(error) => {
                let attempt = CoverAttempt {
                    url: redact_url_queries(candidate),
                    status: match &error {
                        CoverError::Http(status) => Some(status.as_u16()),
                        _ => None,
                    },
                    bytes: matches!(error, CoverError::Empty).then_some(0),
                    error: redact_url_queries(&error.to_string()),
                };
                tracing::warn!(
                    url = %attempt.url,
                    status = ?attempt.status,
                    bytes = ?attempt.bytes,
                    error = %attempt.error,
                    "[cover] Candidate failed"
                );
                attempts.push(attempt);
            }
        }
    }
    Ok(CoverSearch {
        cover: None,
        attempts,
    })
}

/// Production cover seam. Supply an identity only when account and edition are
/// both known; otherwise retrieval deliberately remains uncached.
pub async fn fetch_cover(
    client: &Client,
    url: &str,
    identity: Option<&CoverIdentity>,
    cancel_token: Option<&CancellationToken>,
) -> Result<CoverFetch, CoverError> {
    shared_cache()
        .fetch(client, url, identity, cancel_token)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;
    use tokio::task::JoinSet;

    const COVER: &[u8] = b"synthetic-cover";

    #[test]
    fn qobuz_cover_candidates_rewrite_600_to_max_org_then_original() {
        let large = "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_600.jpg";
        assert_eq!(
            qobuz_cover_url_candidates(large),
            vec![
                "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_max.jpg".to_string(),
                "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_org.jpg".to_string(),
                large.to_string(),
            ]
        );
    }

    #[test]
    fn qobuz_cover_candidates_rewrite_other_widths_and_keep_query() {
        let thumb = "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_230.jpg?v=2";
        let candidates = qobuz_cover_url_candidates(thumb);
        assert_eq!(candidates.len(), 3);
        assert_eq!(
            candidates[0],
            "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_max.jpg?v=2"
        );
        assert_eq!(candidates[2], thumb);
    }

    #[test]
    fn qobuz_cover_candidates_leave_foreign_and_already_large_urls_untouched() {
        for url in [
            "https://resources.tidal.com/images/a/b/c/d/e/1280x1280.jpg",
            "https://evil.example/qobuz.com/covers/x_600.jpg",
            "https://notqobuz.com/covers/x_600.jpg",
            "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_max.jpg",
            "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_org.jpg",
            "https://static.qobuz.com/images/covers/ab/cd/cover.jpg",
            "https://static.qobuz.com/images/covers/ab/cd/_600.jpg",
            "not-a-url",
        ] {
            assert_eq!(
                qobuz_cover_url_candidates(url),
                vec![url.to_string()],
                "{url}"
            );
        }
    }

    #[derive(Clone)]
    struct ResponsePlan {
        delay: Duration,
        responses: Arc<Mutex<VecDeque<(u16, &'static [u8])>>>,
    }

    impl ResponsePlan {
        fn new(delay: Duration, responses: Vec<(u16, &'static [u8])>) -> Self {
            Self {
                delay,
                responses: Arc::new(Mutex::new(responses.into())),
            }
        }
    }

    struct CoverServer {
        base: String,
        requests: Arc<AtomicUsize>,
        started: Arc<Notify>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for CoverServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    async fn start_server_with(
        max_connections: usize,
        delay: Duration,
        responses: Vec<(u16, &'static [u8])>,
    ) -> CoverServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let requests = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let plan = ResponsePlan::new(delay, responses);
        let counter = requests.clone();
        let request_started = started.clone();
        let task = tokio::spawn(async move {
            for _ in 0..max_connections {
                let Ok(Ok((mut socket, _))) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
                else {
                    break;
                };
                let counter = counter.clone();
                let request_started = request_started.clone();
                let plan = plan.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 2048];
                    if socket.read(&mut request).await.is_err() {
                        return;
                    }
                    counter.fetch_add(1, Ordering::SeqCst);
                    request_started.notify_one();
                    let (status, body) = plan
                        .responses
                        .lock()
                        .expect("response plan mutex poisoned")
                        .pop_front()
                        .unwrap_or((200, COVER));
                    tokio::time::sleep(plan.delay).await;
                    let reason = if status == 200 {
                        "OK"
                    } else {
                        "Service Unavailable"
                    };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    if socket.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = socket.write_all(body).await;
                });
            }
        });
        CoverServer {
            base,
            requests,
            started,
            task,
        }
    }

    async fn start_server(max_connections: usize) -> CoverServer {
        start_server_with(max_connections, Duration::from_millis(30), Vec::new()).await
    }

    #[test]
    fn redact_url_queries_strips_query_and_fragment_in_text() {
        assert_eq!(
            redact_url_queries(
                "error sending request for url (https://stream.example.test/file/abc?token=s3cret&exp=1#frag): timed out"
            ),
            "error sending request for url (https://stream.example.test/file/abc): timed out"
        );
        assert_eq!(
            redact_url_queries("https://img.example.test/a_600.jpg"),
            "https://img.example.test/a_600.jpg"
        );
        assert_eq!(redact_url_queries("sin url ?x=1"), "sin url ?x=1");
    }

    /// #862: una candidata que falla no corta la búsqueda; cada fallo queda
    /// con URL redactada, estado y tamaño, y la primera válida gana.
    #[tokio::test]
    async fn fetch_first_cover_records_failures_and_falls_through() {
        let server = start_server_with(
            3,
            Duration::ZERO,
            vec![(404, b""), (200, b""), (200, COVER)],
        )
        .await;
        let candidates = vec![
            format!("{}/a_max.jpg?sig=secret", server.base),
            format!("{}/a_org.jpg", server.base),
            format!("{}/a_600.jpg", server.base),
        ];
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let search = fetch_first_cover_with_cache(&cache, &Client::new(), &candidates, None, None)
            .await
            .expect("sin cancelación no hay error");
        let cover = search.cover.expect("la tercera candidata sirve");
        assert_eq!(cover.bytes.as_ref(), COVER);
        assert_eq!(search.attempts.len(), 2);
        assert_eq!(search.attempts[0].status, Some(404));
        assert_eq!(search.attempts[0].url, format!("{}/a_max.jpg", server.base));
        assert!(!search.attempts[0].url.contains("secret"));
        assert_eq!(search.attempts[1].status, None);
        assert_eq!(search.attempts[1].bytes, Some(0));
        assert_eq!(server.requests.load(Ordering::SeqCst), 3);
    }

    /// Si ninguna candidata sirve, no hay error: la portada simplemente falta
    /// y los intentos explican por qué.
    #[tokio::test]
    async fn fetch_first_cover_reports_every_attempt_when_none_serves() {
        let server = start_server_with(2, Duration::ZERO, vec![(503, b""), (404, b"")]).await;
        let candidates = vec![
            format!("{}/a_max.jpg", server.base),
            format!("{}/a_600.jpg", server.base),
        ];
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let search = fetch_first_cover_with_cache(&cache, &Client::new(), &candidates, None, None)
            .await
            .unwrap();
        assert!(search.cover.is_none());
        let statuses: Vec<_> = search.attempts.iter().map(|a| a.status).collect();
        assert_eq!(statuses, vec![Some(503), Some(404)]);
    }

    #[tokio::test]
    async fn different_access_contexts_editions_and_urls_never_share() {
        let server = start_server(5).await;
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let client = Client::new();
        let account_seven = CoverIdentity::new("test", 7, "album-1").unwrap();
        let account_eight = CoverIdentity::new("test", 8, "album-1").unwrap();
        let other_edition = CoverIdentity::new("test", 7, "album-2").unwrap();
        let other_provider = CoverIdentity::new("other", 7, "album-1").unwrap();
        let first_url = format!("{}/first.png", server.base);
        let second_url = format!("{}/second.png", server.base);
        let cases = [
            (first_url.clone(), account_seven.clone()),
            (first_url.clone(), account_eight),
            (first_url.clone(), other_edition),
            (first_url, other_provider),
            (second_url, account_seven),
        ];
        let mut tasks = JoinSet::new();
        for (url, identity) in cases {
            let cache = cache.clone();
            let client = client.clone();
            tasks.spawn(async move { cache.fetch(&client, &url, Some(&identity), None).await });
        }
        while let Some(result) = tasks.join_next().await {
            let cover = result.unwrap().unwrap();
            assert_eq!(cover.bytes.as_ref(), COVER);
            assert!(!cover.cache_hit);
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 5);
    }

    #[tokio::test]
    async fn invalid_userinfo_url_is_rejected_without_uncached_fallback() {
        let server = start_server(2).await;
        let url = server.base.replacen("http://", "http://user:password@", 1);
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let client = Client::new();
        let identity = CoverIdentity::new("test", 7, "album-1").unwrap();
        for _ in 0..2 {
            let err = cache
                .fetch(&client, &url, Some(&identity), None)
                .await
                .expect_err("userinfo URL must be rejected without uncached fallback");
            assert!(matches!(err, CoverError::InvalidUrl(_)), "got: {err}");
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn canonical_url_ignores_fragment_and_reuses_immutable_bytes() {
        let server = start_server(1).await;
        let url = format!("{}/album.png", server.base);
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let client = Client::new();
        let identity = CoverIdentity::new("test", 7, "album-1").unwrap();
        let first = cache
            .fetch(&client, &format!("{url}#first"), Some(&identity), None)
            .await
            .unwrap();
        let second = cache
            .fetch(&client, &format!("{url}#second"), Some(&identity), None)
            .await
            .unwrap();
        assert!(!first.cache_hit);
        assert!(second.cache_hit);
        assert!(Arc::ptr_eq(&first.bytes, &second.bytes));
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn fetch_errors_are_not_cached() {
        enum Second {
            Cover,
            CoverNotCached,
            TooLarge,
        }
        struct Case {
            name: &'static str,
            responses: Vec<(u16, &'static [u8])>,
            max_cover_bytes: Option<usize>,
            first_error: fn(&CoverError) -> bool,
            second: Second,
        }
        let cases = [
            Case {
                name: "HTTP 503 no se cachea",
                responses: vec![(503, b""), (200, COVER)],
                max_cover_bytes: None,
                first_error: |e| matches!(e, CoverError::Http(status) if status.as_u16() == 503),
                second: Second::CoverNotCached,
            },
            Case {
                name: "payload vacío no se cachea",
                responses: vec![(200, b""), (200, COVER)],
                max_cover_bytes: None,
                first_error: |e| matches!(e, CoverError::Empty),
                second: Second::Cover,
            },
            Case {
                name: "payload demasiado grande se rechaza y no se cachea",
                responses: vec![(200, COVER), (200, COVER)],
                max_cover_bytes: Some(COVER.len().saturating_sub(1)),
                first_error: |e| matches!(e, CoverError::TooLarge { .. }),
                second: Second::TooLarge,
            },
        ];

        for case in cases {
            let server = start_server_with(2, Duration::ZERO, case.responses).await;
            let url = format!("{}/album.png", server.base);
            let cache = match case.max_cover_bytes {
                Some(max) => {
                    CoverCache::with_limits(Duration::from_secs(60), 4, 1024, max, MAX_IN_FLIGHT)
                }
                None => CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test()),
            };
            let client = Client::new();
            let identity = CoverIdentity::new("test", 7, "album-1").unwrap();

            let first = cache.fetch(&client, &url, Some(&identity), None).await;
            assert!(
                first.as_ref().err().is_some_and(|e| (case.first_error)(e)),
                "{}: primer intento inesperado",
                case.name
            );

            match &case.second {
                Second::Cover | Second::CoverNotCached => {
                    let second = cache
                        .fetch(&client, &url, Some(&identity), None)
                        .await
                        .unwrap();
                    assert_eq!(second.bytes.as_ref(), COVER, "{}", case.name);
                    if matches!(case.second, Second::CoverNotCached) {
                        assert!(!second.cache_hit, "{}", case.name);
                    }
                }
                Second::TooLarge => {
                    assert!(
                        matches!(
                            cache.fetch(&client, &url, Some(&identity), None).await,
                            Err(CoverError::TooLarge { .. })
                        ),
                        "{}",
                        case.name
                    );
                }
            }
            assert_eq!(server.requests.load(Ordering::SeqCst), 2, "{}", case.name);
        }
    }

    #[tokio::test]
    async fn cancelling_one_waiter_does_not_cancel_shared_flight() {
        let server = start_server(1).await;
        let url = format!("{}/album.png", server.base);
        let cache = CoverCache::with_policy(OutboundUrlPolicy::allow_loopback_for_test());
        let client = Client::new();
        let identity = CoverIdentity::new("test", 7, "album-1").unwrap();
        let token = CancellationToken::new();
        let request_started = server.started.notified();
        let leader_cache = cache.clone();
        let leader_client = client.clone();
        let leader_url = url.clone();
        let leader_identity = identity.clone();
        let leader_token = token.clone();
        let leader = tokio::spawn(async move {
            leader_cache
                .fetch(
                    &leader_client,
                    &leader_url,
                    Some(&leader_identity),
                    Some(&leader_token),
                )
                .await
        });
        request_started.await;

        let waiter_cache = cache.clone();
        let waiter = tokio::spawn(async move {
            waiter_cache
                .fetch(&client, &url, Some(&identity), None)
                .await
        });
        token.cancel();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), leader)
                .await
                .unwrap()
                .unwrap(),
            Err(CoverError::Cancelled)
        ));
        let cover = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(cover.bytes.as_ref(), COVER);
        assert!(cover.cache_hit);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn cache_byte_budget_evicts_older_covers() {
        let server = start_server_with(3, Duration::ZERO, Vec::new()).await;
        let first_url = format!("{}/first.png", server.base);
        let second_url = format!("{}/second.png", server.base);
        let cache = CoverCache::with_limits(
            Duration::from_secs(60),
            4,
            COVER.len(),
            COVER.len(),
            MAX_IN_FLIGHT,
        );
        let client = Client::new();
        let identity = CoverIdentity::new("test", 7, "album-1").unwrap();

        cache
            .fetch(&client, &first_url, Some(&identity), None)
            .await
            .unwrap();
        cache
            .fetch(&client, &second_url, Some(&identity), None)
            .await
            .unwrap();
        let refetched = cache
            .fetch(&client, &first_url, Some(&identity), None)
            .await
            .unwrap();
        assert!(!refetched.cache_hit);
        assert_eq!(server.requests.load(Ordering::SeqCst), 3);
    }
}
