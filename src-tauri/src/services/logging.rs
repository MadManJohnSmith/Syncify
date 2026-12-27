//! Native System Logging Service (S170 & S170A)
//!
//! Provides:
//! 1. Development mode detection (`cfg!(debug_assertions)` or `SYNCIFY_ENV=development`).
//! 2. Rotating file logging active by default in development (`syncify-dev.log`).
//! 3. 50 MB size-based file rotation and 30-day retention cleanup.
//! 4. In-memory thread-safe circular log buffer.
//! 5. Secret and credential sanitization (tokens, passwords, signed URLs).
//! 6. Tracing Subscriber integration and Tauri IPC status reporting.

use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use tauri::Emitter;
use tracing::field::{Field, Visit};
use tracing::Level;

pub const DEFAULT_BUFFER_CAPACITY: usize = 2000;
pub const MAX_LOG_FILE_SIZE_BYTES: u64 = 50 * 1024 * 1024; // 50 MB
pub const LOG_RETENTION_DAYS: i64 = 30; // 30 days

/// Structured log entry for system audit and UI inspection
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemLogEntry {
    pub id: String,
    pub timestamp: String,
    pub level: String, // "info", "warn", "error", "debug", "trace", "success"
    pub target: String,
    pub module: String, // "Qobuz", "Tidal", "Spotify", "Worker", "Enrichment", "Database", "Filesystem", "System", etc.
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<serde_json::Value>,
}

/// Status report DTO for UI & diagnostics
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoggingStatusDto {
    pub is_development: bool,
    pub file_logging_active: bool,
    pub active_log_file_path: Option<String>,
    pub log_dir: String,
    pub log_level: String,
    pub buffer_count: usize,
    pub retention_days: i64,
    pub max_file_size_mb: u64,
}

/// Global circular log buffer
pub struct LogBuffer {
    capacity: usize,
    entries: RwLock<VecDeque<SystemLogEntry>>,
    app_handle: RwLock<Option<tauri::AppHandle>>,
    counter: std::sync::atomic::AtomicU64,
}

impl LogBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: RwLock::new(VecDeque::with_capacity(capacity.min(500))),
            app_handle: RwLock::new(None),
            counter: std::sync::atomic::AtomicU64::new(1),
        }
    }

    /// Set Tauri AppHandle for real-time log event emission
    pub fn set_app_handle(&self, handle: tauri::AppHandle) {
        if let Ok(mut h) = self.app_handle.write() {
            *h = Some(handle);
        }
    }

    /// Add a new structured log entry into the ring buffer
    pub fn push(&self, mut entry: SystemLogEntry) {
        // Sanitize message and structured fields before emitting or persisting
        entry.message = sanitize_log_message(&entry.message);
        entry.fields = entry.fields.map(sanitize_log_value);

        // Assign incremental monotonic ID if missing
        if entry.id.is_empty() {
            let next_id = self
                .counter
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            entry.id = format!("log-{}", next_id);
        }

        // Emit live event to Tauri frontend if connected
        if let Ok(guard) = self.app_handle.read() {
            if let Some(ref handle) = *guard {
                let _ = handle.emit("syncify:log_event", &entry);
            }
        }

        // Store into ring buffer
        if let Ok(mut lock) = self.entries.write() {
            if lock.len() >= self.capacity {
                lock.pop_front();
            }
            lock.push_back(entry);
        }
    }

    /// Record a manual log entry directly
    #[allow(dead_code)] // Cubierta por `tests/dev_file_logging_test.rs`, `tests/file_confinement_security_test.rs`.
    pub fn log(&self, level: &str, target: &str, module: &str, message: &str) {
        let entry = SystemLogEntry {
            id: String::new(),
            timestamp: Utc::now().to_rfc3339(),
            level: level.to_lowercase(),
            target: target.to_string(),
            module: if module.is_empty() {
                normalize_target_module(target)
            } else {
                module.to_string()
            },
            message: message.to_string(),
            fields: None,
        };
        self.push(entry);
    }

    /// Query logs with optional limit and filters
    pub fn get_logs(
        &self,
        limit: Option<usize>,
        level_filter: Option<&str>,
        module_filter: Option<&str>,
        search: Option<&str>,
    ) -> Vec<SystemLogEntry> {
        let max_limit = limit.unwrap_or(500).min(self.capacity);
        let guard = match self.entries.read() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };

        let level_norm = level_filter.map(|l| l.trim().to_lowercase());
        let module_norm = module_filter.map(|m| m.trim().to_lowercase());
        let search_norm = search.map(|s| s.trim().to_lowercase());

        guard
            .iter()
            .rev() // Newest first
            .filter(|entry| {
                // Filter by level
                if let Some(ref lvl) = level_norm {
                    if lvl != "all" && !entry.level.eq_ignore_ascii_case(lvl) {
                        return false;
                    }
                }

                // Filter by module/provider
                if let Some(ref mod_filter) = module_norm {
                    if mod_filter != "all" {
                        let entry_mod = entry.module.to_lowercase();
                        let entry_target = entry.target.to_lowercase();
                        if !entry_mod.contains(mod_filter) && !entry_target.contains(mod_filter) {
                            return false;
                        }
                    }
                }

                // Search query
                if let Some(ref q) = search_norm {
                    if !q.is_empty() {
                        let matches_msg = entry.message.to_lowercase().contains(q);
                        let matches_mod = entry.module.to_lowercase().contains(q);
                        let matches_target = entry.target.to_lowercase().contains(q);
                        if !matches_msg && !matches_mod && !matches_target {
                            return false;
                        }
                    }
                }

                true
            })
            .take(max_limit)
            .cloned()
            .collect()
    }

    /// Clear all logs in the buffer
    pub fn clear(&self) {
        if let Ok(mut lock) = self.entries.write() {
            lock.clear();
        }
    }

    /// Export logs as plain text dump
    pub fn export_text(&self) -> String {
        let logs = self.get_logs(Some(self.capacity), None, None, None);
        let mut out = String::with_capacity(logs.len() * 128);
        out.push_str(&format!(
            "# Syncify System Log Export - Generated {}\n",
            Utc::now().to_rfc3339()
        ));
        out.push_str("# --------------------------------------------------\n");

        for l in logs.into_iter().rev() {
            out.push_str(&format!(
                "[{}] [{}] [{}] [{}] {}\n",
                l.timestamp,
                l.level.to_uppercase(),
                l.module,
                l.target,
                l.message
            ));
        }

        out
    }

    /// Total count of logs currently in buffer
    pub fn count(&self) -> usize {
        self.entries.read().map(|g| g.len()).unwrap_or(0)
    }
}

/// Thread-safe rotating file writer supporting 50 MB limits and 30-day retention
pub struct RotatingFileWriter {
    pub log_dir: PathBuf,
    pub active_filename: String,
    pub active_path: PathBuf,
    pub max_file_size: u64,
    pub retention_days: i64,
    file: std::sync::Mutex<Option<std::fs::File>>,
    is_active: std::sync::atomic::AtomicBool,
    last_cleanup: std::sync::Mutex<chrono::DateTime<Utc>>,
}

impl RotatingFileWriter {
    pub fn new(log_dir: PathBuf, active_filename: String) -> Self {
        let active_path = log_dir.join(&active_filename);
        let writer = Self {
            log_dir,
            active_filename,
            active_path,
            max_file_size: MAX_LOG_FILE_SIZE_BYTES,
            retention_days: LOG_RETENTION_DAYS,
            file: std::sync::Mutex::new(None),
            is_active: std::sync::atomic::AtomicBool::new(false),
            last_cleanup: std::sync::Mutex::new(chrono::DateTime::<Utc>::MIN_UTC),
        };
        writer.init_or_open();
        writer
    }

    pub fn is_active(&self) -> bool {
        self.is_active.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn active_path(&self) -> &Path {
        &self.active_path
    }

    fn init_or_open(&self) {
        if let Err(e) = std::fs::create_dir_all(&self.log_dir) {
            eprintln!(
                "[WARN] [Syncify Logging] Failed to create log directory {:?}: {}",
                self.log_dir, e
            );
            self.is_active
                .store(false, std::sync::atomic::Ordering::Relaxed);
            return;
        }

        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.active_path)
        {
            Ok(f) => {
                if let Ok(mut guard) = self.file.lock() {
                    *guard = Some(f);
                }
                self.is_active
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                self.cleanup_old_logs();
            }
            Err(e) => {
                eprintln!(
                    "[WARN] [Syncify Logging] Failed to open active log file {:?}: {}",
                    self.active_path, e
                );
                self.is_active
                    .store(false, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    pub fn write_line(&self, line: &str) {
        if !self.is_active() {
            return;
        }

        let mut guard = match self.file.lock() {
            Ok(g) => g,
            Err(_) => return,
        };

        // Check if rotation needed
        let current_size = std::fs::metadata(&self.active_path)
            .map(|m| m.len())
            .unwrap_or(0);
        let line_len = line.len() as u64 + 1; // including newline

        if current_size + line_len >= self.max_file_size {
            // Rotate current file
            drop(guard);
            self.rotate_current_file();
            guard = match self.file.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
        }

        if let Some(ref mut f) = *guard {
            use std::io::Write;
            if let Err(e) = writeln!(f, "{}", line) {
                eprintln!("[WARN] [Syncify Logging] Write to logfile failed: {}", e);
            } else {
                let _ = f.flush();
            }
        }
    }

    pub fn rotate_current_file(&self) {
        let mut guard = match self.file.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        // Close active file
        *guard = None;

        let timestamp = Utc::now().format("%Y%m%dT%H%M%S").to_string();
        let stem = Path::new(&self.active_filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("syncify");
        let ext = Path::new(&self.active_filename)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("log");
        let rotated_filename = format!("{}.{}.{}", stem, timestamp, ext);
        let rotated_path = self.log_dir.join(rotated_filename);

        if self.active_path.exists() {
            let _ = std::fs::rename(&self.active_path, &rotated_path);
        }

        // Open new active file
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.active_path)
        {
            Ok(f) => {
                *guard = Some(f);
                self.is_active
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Err(e) => {
                eprintln!(
                    "[WARN] [Syncify Logging] Failed to open new logfile after rotation: {}",
                    e
                );
                self.is_active
                    .store(false, std::sync::atomic::Ordering::Relaxed);
            }
        }

        drop(guard);
        self.cleanup_old_logs();
    }

    pub fn cleanup_old_logs(&self) {
        let now = Utc::now();
        if let Ok(mut last_cleanup) = self.last_cleanup.lock() {
            if now.signed_duration_since(*last_cleanup).num_hours() < 1
                && *last_cleanup != chrono::DateTime::<Utc>::MIN_UTC
            {
                return;
            }
            *last_cleanup = now;
        }

        let cutoff = now - chrono::Duration::days(self.retention_days);
        let entries = match std::fs::read_dir(&self.log_dir) {
            Ok(e) => e,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                // NEVER delete the active log file
                if path == self.active_path {
                    continue;
                }
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("log") {
                        if let Ok(metadata) = std::fs::metadata(&path) {
                            if let Ok(modified) = metadata.modified() {
                                let modified_dt: chrono::DateTime<Utc> = modified.into();
                                if modified_dt < cutoff {
                                    let _ = std::fs::remove_file(&path);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Detects development mode via debug assertions or SYNCIFY_ENV
pub fn is_development_mode() -> bool {
    if cfg!(debug_assertions) {
        return true;
    }
    match std::env::var("SYNCIFY_ENV") {
        Ok(val) => {
            let lower = val.trim().to_lowercase();
            lower == "development" || lower == "dev"
        }
        Err(_) => false,
    }
}

/// Resolves OS-native app log directory
pub fn resolve_app_log_dir() -> PathBuf {
    if let Ok(custom_dir) = std::env::var("SYNCIFY_LOG_DIR") {
        if !custom_dir.trim().is_empty() {
            return PathBuf::from(custom_dir);
        }
    }

    if let Some(base_data_dir) = dirs::data_local_dir().or_else(dirs::data_dir) {
        return base_data_dir.join("com.syncify.app").join("logs");
    }

    if let Some(home) = dirs::home_dir() {
        return home.join(".syncify").join("logs");
    }

    std::env::temp_dir().join("syncify_logs")
}

/// Parses level string into tracing::Level
pub fn parse_level_from_str(s: &str) -> Option<Level> {
    match s.trim().to_lowercase().as_str() {
        "error" => Some(Level::ERROR),
        "warn" | "warning" => Some(Level::WARN),
        "info" => Some(Level::INFO),
        "debug" => Some(Level::DEBUG),
        "trace" => Some(Level::TRACE),
        _ => None,
    }
}

/// Effective configuration model
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveLogConfig {
    pub is_development: bool,
    pub log_to_file: bool,
    pub log_level: Level,
    pub log_dir: PathBuf,
    pub active_log_path: PathBuf,
}

/// Resolves effective configuration obeying precedence rules
pub fn resolve_effective_log_config(
    persisted_log_to_file: Option<bool>,
    persisted_log_level: Option<&str>,
) -> EffectiveLogConfig {
    let is_dev = is_development_mode();

    // In development mode: log_to_file = true by default.
    // In production mode: respect persisted setting (default false).
    let log_to_file = if is_dev {
        true
    } else {
        persisted_log_to_file.unwrap_or(false)
    };

    // The stored level applies in development too; verbose diagnostics are opt-in.
    let log_level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|value| parse_level_from_str(&value))
        .or_else(|| persisted_log_level.and_then(parse_level_from_str))
        .unwrap_or(Level::INFO);

    let log_dir = resolve_app_log_dir();
    let filename = if is_dev {
        "syncify-dev.log"
    } else {
        "syncify.log"
    };
    let active_log_path = log_dir.join(filename);

    EffectiveLogConfig {
        is_development: is_dev,
        log_to_file,
        log_level,
        log_dir,
        active_log_path,
    }
}

static GLOBAL_EFFECTIVE_CONFIG: RwLock<Option<EffectiveLogConfig>> = RwLock::new(None);
static GLOBAL_FILE_WRITER: RwLock<Option<Arc<RotatingFileWriter>>> = RwLock::new(None);

pub fn get_effective_log_config() -> EffectiveLogConfig {
    if let Ok(guard) = GLOBAL_EFFECTIVE_CONFIG.read() {
        if let Some(ref c) = *guard {
            return c.clone();
        }
    }
    resolve_effective_log_config(None, None)
}

pub fn get_global_file_writer() -> Option<Arc<RotatingFileWriter>> {
    GLOBAL_FILE_WRITER.read().ok().and_then(|g| g.clone())
}

/// Tracing Subscriber Layer that pipes tracing events into `LogBuffer`
pub struct LogBufferLayer {
    buffer: Arc<LogBuffer>,
}

impl LogBufferLayer {
    pub fn new(buffer: Arc<LogBuffer>) -> Self {
        Self { buffer }
    }
}

impl<S> tracing_subscriber::Layer<S> for LogBufferLayer
where
    S: tracing::Subscriber,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let metadata = event.metadata();
        let target = metadata.target();
        let level = match *metadata.level() {
            Level::ERROR => "error",
            Level::WARN => "warn",
            Level::INFO => "info",
            Level::DEBUG => "debug",
            Level::TRACE => "trace",
        };

        let mut visitor = FieldVisitor::new();
        event.record(&mut visitor);

        let message = visitor.message.unwrap_or_default();
        if message.is_empty() {
            return;
        }

        let module = normalize_target_module(target);
        let fields = if visitor.extra_fields.is_empty() {
            None
        } else {
            Some(serde_json::Value::Object(visitor.extra_fields))
        };

        let entry = SystemLogEntry {
            id: String::new(),
            timestamp: Utc::now().to_rfc3339(),
            level: level.to_string(),
            target: target.to_string(),
            module,
            message,
            fields,
        };

        self.buffer.push(entry);
    }
}

/// Tracing Subscriber Layer that writes formatted, sanitized events to the active log file
pub struct FileLogLayer {
    writer: Arc<RotatingFileWriter>,
}

impl FileLogLayer {
    pub fn new(writer: Arc<RotatingFileWriter>) -> Self {
        Self { writer }
    }
}

impl<S> tracing_subscriber::Layer<S> for FileLogLayer
where
    S: tracing::Subscriber,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if !self.writer.is_active() {
            return;
        }

        let metadata = event.metadata();
        let target = metadata.target();
        let level = match *metadata.level() {
            Level::ERROR => "ERROR",
            Level::WARN => "WARN",
            Level::INFO => "INFO",
            Level::DEBUG => "DEBUG",
            Level::TRACE => "TRACE",
        };

        let mut visitor = FieldVisitor::new();
        event.record(&mut visitor);

        let message = visitor.message.unwrap_or_default();
        if message.is_empty() {
            return;
        }

        let sanitized_msg = sanitize_log_message(&message);
        let module = normalize_target_module(target);
        let timestamp = Utc::now().to_rfc3339();

        let formatted_line = if visitor.extra_fields.is_empty() {
            format!(
                "[{}] [{}] [{}] [{}] {}",
                timestamp, level, module, target, sanitized_msg
            )
        } else {
            let fields_json = serde_json::Value::Object(visitor.extra_fields).to_string();
            let sanitized_fields = sanitize_log_message(&fields_json);
            format!(
                "[{}] [{}] [{}] [{}] {} {}",
                timestamp, level, module, target, sanitized_msg, sanitized_fields
            )
        };

        self.writer.write_line(&formatted_line);
    }
}

/// Global singleton log buffer accessor
pub fn get_global_log_buffer() -> &'static Arc<LogBuffer> {
    static BUFFER: OnceLock<Arc<LogBuffer>> = OnceLock::new();
    BUFFER.get_or_init(|| Arc::new(LogBuffer::new(DEFAULT_BUFFER_CAPACITY)))
}

/// Query current system logging status for IPC and UI
pub fn get_logging_status() -> LoggingStatusDto {
    let config = get_effective_log_config();
    let is_dev = config.is_development;
    let file_writer = get_global_file_writer();
    let file_active = file_writer.as_ref().map(|w| w.is_active()).unwrap_or(false);

    let active_path_opt = if is_dev && file_active {
        file_writer
            .as_ref()
            .map(|w| w.active_path().to_string_lossy().to_string())
    } else {
        None
    };

    LoggingStatusDto {
        is_development: is_dev,
        file_logging_active: file_active,
        active_log_file_path: active_path_opt,
        log_dir: config.log_dir.to_string_lossy().to_string(),
        log_level: config.log_level.to_string(),
        buffer_count: get_global_log_buffer().count(),
        retention_days: LOG_RETENTION_DAYS,
        max_file_size_mb: MAX_LOG_FILE_SIZE_BYTES / (1024 * 1024),
    }
}

/// Keep dependency internals quiet unless explicitly selected for diagnosis.
///
/// The `syncify` directive matches every workspace crate by target prefix
/// (`syncify_tauri_lib`, `syncify_tidal_downloader`, `syncify_player`, …).
/// With only `syncify_tauri` the crates stayed at WARN: the Tidal downloader's
/// per-endpoint INFO lines (which tier answered, with which codec) never
/// reached the log, so an AAC download left no trace of why (#493).
pub fn effective_target_filter(level: Level) -> tracing_subscriber::EnvFilter {
    let default = format!("warn,syncify={level}");
    let fallback = default.clone();
    let requested = std::env::var("RUST_LOG").unwrap_or_default();
    let directives = if requested.trim().is_empty() {
        default
    } else if let Some(simple_level) = parse_level_from_str(&requested) {
        format!("warn,syncify={simple_level}")
    } else {
        format!("{default},{requested}")
    };
    tracing_subscriber::EnvFilter::try_new(directives)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(fallback))
}

/// Envuelve un destino de consola y sanea cada escritura (una por evento).
#[derive(Clone)]
struct SanitizingMakeWriter<M>(M);

impl<M> SanitizingMakeWriter<M> {
    fn new(inner: M) -> Self {
        Self(inner)
    }
}

impl<'a, M: tracing_subscriber::fmt::MakeWriter<'a>> tracing_subscriber::fmt::MakeWriter<'a>
    for SanitizingMakeWriter<M>
{
    type Writer = SanitizingWriter<M::Writer>;
    fn make_writer(&'a self) -> Self::Writer {
        SanitizingWriter {
            inner: self.0.make_writer(),
            pending: Vec::new(),
        }
    }
}

/// Acumula el evento formateado y lo escribe saneado al soltarse. Si no hay
/// nada que redactar conserva los colores; si lo hay, sale sin escapes ANSI,
/// que podrían partir `clave=valor` y esquivar el saneado.
struct SanitizingWriter<W: std::io::Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: std::io::Write> std::io::Write for SanitizingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if self.pending.is_empty() {
            return self.inner.flush();
        }
        static ANSI: OnceLock<Regex> = OnceLock::new();
        let ansi = ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
        let raw = String::from_utf8_lossy(&self.pending);
        let plain = ansi.replace_all(&raw, "");
        let sanitized = sanitize_log_message(&plain);
        if sanitized == plain {
            self.inner.write_all(&self.pending)?;
        } else {
            self.inner.write_all(sanitized.as_bytes())?;
        }
        self.pending.clear();
        self.inner.flush()
    }
}

impl<W: std::io::Write> Drop for SanitizingWriter<W> {
    fn drop(&mut self) {
        if let Err(error) = std::io::Write::flush(self) {
            eprintln!("console log write failed: {error}");
        }
    }
}

/// Capa de consola. En release `log_to_file` es false y esta es la única
/// salida persistente (journal, terminal): sanea como las demás (#669).
fn console_fmt_layer<S, W>(make_writer: W) -> impl tracing_subscriber::Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + 'static,
{
    tracing_subscriber::fmt::layer().with_writer(SanitizingMakeWriter::new(make_writer))
}

/// Initialize tracing subscriber with unified console, in-memory ring buffer, and rotating file logging
pub fn init_logging_system(
    persisted_to_file: Option<bool>,
    persisted_level: Option<&str>,
) -> EffectiveLogConfig {
    static INIT_ONCE: std::sync::Once = std::sync::Once::new();
    let config = resolve_effective_log_config(persisted_to_file, persisted_level);

    INIT_ONCE.call_once(|| {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        use tracing_subscriber::Layer;

        if let Ok(mut cfg_guard) = GLOBAL_EFFECTIVE_CONFIG.write() {
            *cfg_guard = Some(config.clone());
        }

        let log_buffer = get_global_log_buffer();
        let buffer_layer = LogBufferLayer::new(log_buffer.clone());

        let filter = effective_target_filter(config.log_level);

        let registry = tracing_subscriber::registry()
            .with(console_fmt_layer(std::io::stdout).with_filter(filter.clone()))
            .with(buffer_layer.with_filter(filter.clone()));

        if config.log_to_file {
            let filename = if config.is_development {
                "syncify-dev.log"
            } else {
                "syncify.log"
            };
            let writer = Arc::new(RotatingFileWriter::new(
                config.log_dir.clone(),
                filename.to_string(),
            ));
            if let Ok(mut w_guard) = GLOBAL_FILE_WRITER.write() {
                *w_guard = Some(writer.clone());
            }
            let file_layer = FileLogLayer::new(writer).with_filter(filter);
            let _ = registry.with(file_layer).try_init();
        } else {
            let _ = registry.try_init();
        }

        // Con el subscriber ya en pie, un panic en cualquier hilo debe dejar
        // rastro en el log de la app y no solo en el stderr (#848).
        install_panic_hook();
    });

    config
}

/// Texto de un payload de panic (`&str` o `String`; cualquier otro tipo no
/// lleva mensaje recuperable).
pub fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "<payload sin mensaje>".to_string()
    }
}

/// Línea de log de un panic: hilo, ubicación, mensaje y backtrace.
pub fn format_panic_report(
    thread: &str,
    location: Option<&str>,
    message: &str,
    backtrace: &str,
) -> String {
    format!(
        "thread '{}' panicked at {}: {}\nbacktrace:\n{}",
        thread,
        location.unwrap_or("<ubicación desconocida>"),
        message,
        backtrace
    )
}

/// Instala (una sola vez por proceso) un panic hook que escribe el panic con
/// `tracing::error!` y un backtrace capturado, y encadena el hook anterior
/// para conservar la salida por stderr.
pub fn install_panic_hook() {
    static HOOK_ONCE: std::sync::Once = std::sync::Once::new();
    HOOK_ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let current = std::thread::current();
            let thread = current.name().unwrap_or("<sin nombre>");
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            let message = panic_payload_message(info.payload());
            let backtrace = std::backtrace::Backtrace::force_capture().to_string();
            tracing::error!(
                target: "panic",
                "{}",
                format_panic_report(thread, location.as_deref(), &message, &backtrace)
            );
            previous(info);
        }));
    });
}

/// Redacts sensitive auth credentials and headers while preserving valid JSON structure.
///
/// Shared between `commands::auth::redact_auth_payload` and `sanitize_log_message` so every
/// auth/error/log sink applies the same `OnceLock`-compiled redaction rules.
pub fn redact_sensitive_payload(raw: &str) -> String {
    static SHARED_REDACTION_RULES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let rules = SHARED_REDACTION_RULES.get_or_init(|| {
        let key =
            r"[\w-]*(?:token|secret|password|cookie)[\w-]*|session_id|sp_dc|sp_key|arl|api_key";
        vec![
            // Double-quoted JSON fields (including escaped quotes inside values)
            (
                Regex::new(&format!(r#"(?i)"({key})"\s*:\s*"(?:[^"\\]|\\.)+""#)).unwrap(),
                r#""${1}": "[REDACTED]""#,
            ),
            // Escaped JSON strings embedded in error messages/logs (\"key\": \"value\")
            (
                Regex::new(&format!(
                    r#"(?i)\\"({key})\\"\s*:\s*\\"(?:[^"\\]|\\\\|\\[^"\\])+\\""#
                ))
                .unwrap(),
                r#"\"${1}\": \"[REDACTED]\""#,
            ),
            // Single-quoted Python dicts
            (
                Regex::new(&format!(r#"(?i)'({key})'\s*:\s*'(?:[^'\\]|\\.)+'"#)).unwrap(),
                "'${1}': '[REDACTED]'",
            ),
            // Double-quoted key=value assignments (e.g. tracing fields)
            (
                Regex::new(&format!(r#"(?i)\b({key})\s*=\s*"(?:[^"\\]|\\.)+""#)).unwrap(),
                r#"${1}="[REDACTED]""#,
            ),
            // Single-quoted key=value assignments
            (
                Regex::new(&format!(r#"(?i)\b({key})\s*=\s*'(?:[^'\\]|\\.)+'"#)).unwrap(),
                "${1}='[REDACTED]'",
            ),
            // Unquoted key=value assignments and URL query parameters
            (
                Regex::new(&format!(r#"(?i)\b({key})\s*=\s*[^&\s"',;\[]+"#)).unwrap(),
                "${1}=[REDACTED]",
            ),
            // Unquoted colon-delimited key: value pairs (e.g. HTTP headers or plain logs like
            // `X-User-Auth-Token: <token>`, `access_token: <val>`, `password: <val>`, `api_key: <val>`).
            // Excludes quotes, backslashes, and `[` so JSON/Python dicts and already-redacted values stay valid.
            (
                Regex::new(&format!(
                    r#"(?i)\b({key})\s*:\s*(?:(?:OAuth|Bearer)\s+)?[^&\s"',;\[\]{{}}\\]+"#
                ))
                .unwrap(),
                "${1}: [REDACTED]",
            ),
            // Bearer and OAuth authorization headers/tokens
            (
                Regex::new(r"(?i)\b(OAuth|Bearer)\s+[A-Za-z0-9._~+/=-]{12,}").unwrap(),
                "${1} [REDACTED]",
            ),
            // Basic authorization headers
            (
                Regex::new(r"(?i)\b(Authorization\s*:\s*Basic)\s+[A-Za-z0-9+/=]{8,}").unwrap(),
                "${1} [REDACTED]",
            ),
            // Plain-text Cookie and Set-Cookie headers (handles quoted and unquoted values
            // while keeping valid JSON `"Cookie": "..."` intact since no quote precedes `:`).
            (
                Regex::new(r#"(?i)\b((?:set-)?cookie)\s*:\s*"(?:[^"\\]|\\.)+""#).unwrap(),
                r#"${1}: "[REDACTED]""#,
            ),
            (
                Regex::new(r#"(?i)\b((?:set-)?cookie)\s*:\s*'(?:[^'\\]|\\.)+'"#).unwrap(),
                "${1}: '[REDACTED]'",
            ),
            (
                Regex::new(r#"(?i)\b((?:set-)?cookie)\s*:\s*[^"'\r\n]+"#).unwrap(),
                "${1}: [REDACTED]",
            ),
        ]
    });

    rules
        .iter()
        .fold(raw.to_string(), |text, (re, replacement)| {
            re.replace_all(&text, *replacement).into_owned()
        })
}

/// Sanitizes sensitive secrets such as Bearer tokens, JSON credentials, cookies, and passwords
pub fn sanitize_log_message(msg: &str) -> String {
    static LOG_EXTRA_RULES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let extra_rules = LOG_EXTRA_RULES.get_or_init(|| {
        vec![
            // Credentials JSON blocks
            (
                Regex::new(r#"(?i)credentials_json\s*=\s*["'][^"']+["']"#).unwrap(),
                "credentials_json=[REDACTED]",
            ),
            // Signed URL query parameters (Signature, Expires, Key-Pair-Id, code)
            (
                Regex::new(r"(?i)\b(Signature|Expires|Key-Pair-Id|code)=[A-Za-z0-9_\-\.%+=]+")
                    .unwrap(),
                "${1}=[REDACTED]",
            ),
        ]
    });

    let base = redact_sensitive_payload(msg);
    extra_rules.iter().fold(base, |text, (re, replacement)| {
        re.replace_all(&text, *replacement).into_owned()
    })
}

/// Returns true when a structured log field key names a credential, token, or session cookie.
fn is_sensitive_log_key(key: &str) -> bool {
    static SENSITIVE_KEY_REGEX: OnceLock<Regex> = OnceLock::new();
    let re = SENSITIVE_KEY_REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:auth[_-]?token|user[_-]?auth[_-]?token|access[_-]?token|refresh[_-]?token|token|api[_-]?key|client[_-]?secret|password|secret|app[_-]?secret|user[_-]?token|sp[_-]?dc|sp[_-]?key|arl|session[_-]?token|session[_-]?id|cookie|set[_-]?cookie|authorization|credentials[_-]?json)$",
        )
        .unwrap()
    });
    re.is_match(key.trim())
}

/// Recursively sanitizes structured JSON log fields: sensitive object keys are redacted
/// directly and all remaining string values are sanitized with `sanitize_log_message`.
pub fn sanitize_log_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(sanitize_log_message(&s)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sanitize_log_value).collect())
        }
        serde_json::Value::Object(map) => {
            let sanitized = map
                .into_iter()
                .map(|(k, v)| {
                    if is_sensitive_log_key(&k) {
                        (k, serde_json::Value::String("[REDACTED]".to_string()))
                    } else {
                        (k, sanitize_log_value(v))
                    }
                })
                .collect();
            serde_json::Value::Object(sanitized)
        }
        other => other,
    }
}

/// Normalizes target/module paths to clean high-level categories
pub fn normalize_target_module(target: &str) -> String {
    let lower = target.to_lowercase();
    if lower.contains("qobuz") {
        "Qobuz".to_string()
    } else if lower.contains("tidal") {
        "Tidal".to_string()
    } else if lower.contains("spotify") {
        "Spotify".to_string()
    } else if lower.contains("deezer") {
        "Deezer".to_string()
    } else if lower.contains("apple") {
        "Apple Music".to_string()
    } else if lower.contains("soundcloud") {
        "SoundCloud".to_string()
    } else if lower.contains("musicbrainz") {
        "MusicBrainz".to_string()
    } else if lower.contains("lastfm") {
        "Last.fm".to_string()
    } else if lower.contains("worker") {
        "Worker".to_string()
    } else if lower.contains("downloader") || lower.contains("download") {
        "Downloads".to_string()
    } else if lower.contains("enrichment") || lower.contains("metadata") {
        "Enrichment".to_string()
    } else if lower.contains("db") || lower.contains("sqlx") || lower.contains("database") {
        "Database".to_string()
    } else if lower.contains("crypto") || lower.contains("keychain") || lower.contains("auth") {
        "Security".to_string()
    } else if lower.contains("scanner")
        || lower.contains("organize")
        || lower.contains("filesystem")
    {
        "Filesystem".to_string()
    } else if lower.contains("lyrics") {
        "Lyrics".to_string()
    } else {
        "System".to_string()
    }
}

/// Visitor for tracing fields
struct FieldVisitor {
    message: Option<String>,
    extra_fields: serde_json::Map<String, serde_json::Value>,
}

impl FieldVisitor {
    fn new() -> Self {
        Self {
            message: None,
            extra_fields: serde_json::Map::new(),
        }
    }
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let name = field.name();
        let val_str = format!("{:?}", value);
        if name == "message" {
            self.message = Some(val_str);
        } else {
            self.extra_fields
                .insert(name.to_string(), serde_json::Value::String(val_str));
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        let name = field.name();
        if name == "message" {
            self.message = Some(value.to_string());
        } else {
            self.extra_fields.insert(
                name.to_string(),
                serde_json::Value::String(value.to_string()),
            );
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        let name = field.name();
        self.extra_fields
            .insert(name.to_string(), serde_json::json!(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        let name = field.name();
        self.extra_fields
            .insert(name.to_string(), serde_json::json!(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        let name = field.name();
        self.extra_fields
            .insert(name.to_string(), serde_json::json!(value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Destino de prueba para la capa de consola: acumula lo escrito.
    #[derive(Clone, Default)]
    struct CapturedConsole(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedConsole {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedConsole {
        type Writer = CapturedConsole;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// #669: la consola (única salida en release) no debe llevar secretos.
    #[test]
    fn la_capa_de_consola_sanea_secretos() {
        use tracing_subscriber::layer::SubscriberExt;

        let captured = CapturedConsole::default();
        let subscriber = tracing_subscriber::registry().with(console_fmt_layer(captured.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("Bridge stderr: access_token=console_secret_123456");
            tracing::warn!(arl = "field_secret_abcdef123456", "deezer login");
            tracing::warn!(r#"auth payload {{"user_auth_token": "json_secret_987654321"}}"#);
        });
        let out = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
        assert!(
            out.contains("Bridge stderr"),
            "la línea llega a consola: {out}"
        );
        for secret in [
            "console_secret_123456",
            "field_secret_abcdef123456",
            "json_secret_987654321",
        ] {
            assert!(!out.contains(secret), "secreto en consola: {out}");
        }
    }

    /// Los campos con color ANSI parten `arl=valor` con escapes: se sanea
    /// sobre el texto sin escapes.
    #[test]
    fn la_capa_de_consola_sanea_campos_coloreados() {
        use tracing_subscriber::fmt::MakeWriter;
        let captured = CapturedConsole::default();
        let console = SanitizingMakeWriter::new(captured.clone());
        std::io::Write::write_all(
            &mut console.make_writer(),
            b"\x1b[3marl\x1b[0m\x1b[2m=\x1b[0mansi_secret_abcdef123456 done\n",
        )
        .unwrap();
        let out = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
        assert!(!out.contains("ansi_secret_abcdef123456"), "{out}");
        assert!(out.contains("done"), "{out}");
    }

    #[test]
    fn test_secret_sanitizer() {
        let raw = "Auth failed for user with Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 and access_token=secret_123456789";
        let sanitized = sanitize_log_message(raw);
        assert!(!sanitized.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"));
        assert!(!sanitized.contains("secret_123456789"));
        assert!(sanitized.contains("[REDACTED]"));

        let signed_url = "https://audio.tidal.com/stream?Signature=abc123xyz789&Expires=1789000000&Key-Pair-Id=K12345";
        let sanitized_url = sanitize_log_message(signed_url);
        assert!(!sanitized_url.contains("abc123xyz789"));
        assert!(!sanitized_url.contains("1789000000"));
        assert!(!sanitized_url.contains("K12345"));
        assert!(sanitized_url.contains("[REDACTED]"));

        // Session cookies & Cookie headers (TASK-100 / SEC-016)
        let cookie_log = "Request sent with Cookie: sp_dc=AQBAEPG...; sp_key=12345678; other=val";
        let sanitized_cookie = sanitize_log_message(cookie_log);
        assert!(!sanitized_cookie.contains("AQBAEPG"));
        assert!(!sanitized_cookie.contains("12345678"));
        assert!(sanitized_cookie.contains("[REDACTED]"));

        let arl_log = "Deezer user token: arl=1234567890abcdef1234567890abcdef";
        let sanitized_arl = sanitize_log_message(arl_log);
        assert!(!sanitized_arl.contains("1234567890abcdef1234567890abcdef"));
        assert!(sanitized_arl.contains("[REDACTED]"));

        let sp_dc_log = "Spotify session cookie: sp_dc=AQB_secret_session_token_value";
        let sanitized_sp_dc = sanitize_log_message(sp_dc_log);
        assert!(!sanitized_sp_dc.contains("AQB_secret_session_token_value"));
        assert!(sanitized_sp_dc.contains("[REDACTED]"));
    }

    #[test]
    fn test_log_buffer_layer_sanitizes_sensitive_keys_and_signed_urls() {
        use tracing_subscriber::layer::SubscriberExt;

        let buffer = Arc::new(LogBuffer::new(32));
        let subscriber =
            tracing_subscriber::registry().with(LogBufferLayer::new(Arc::clone(&buffer)));

        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                arl = "dummy_secret_value_123456",
                segment_idx = 4_u64,
                attempt = 2_i64,
                retryable = true,
                "deezer session check"
            );
            tracing::warn!(
                error = "error sending request for url (https://audio.tidal.com/stream?Signature=dummy_sig&Expires=1789000000&Key-Pair-Id=K12345)",
                segment_idx = 7_u64,
                http_status = 503_u64,
                "tidal dash segment retry"
            );
        });

        let logs = buffer.get_logs(Some(10), None, None, None);
        assert_eq!(logs.len(), 2);

        let tidal_entry = logs
            .iter()
            .find(|e| e.message.contains("tidal dash segment retry"))
            .expect("tidal log entry should exist");
        let tidal_fields = tidal_entry
            .fields
            .as_ref()
            .and_then(|v| v.as_object())
            .expect("tidal fields should be an object");
        let error_str = tidal_fields
            .get("error")
            .and_then(|v| v.as_str())
            .expect("error field should be a string");
        assert!(!error_str.contains("dummy_sig"), "{error_str}");
        assert!(!error_str.contains("1789000000"), "{error_str}");
        assert!(!error_str.contains("K12345"), "{error_str}");
        assert!(error_str.contains("[REDACTED]"), "{error_str}");
        assert_eq!(tidal_fields.get("segment_idx"), Some(&serde_json::json!(7)));
        assert_eq!(
            tidal_fields.get("http_status"),
            Some(&serde_json::json!(503))
        );

        let deezer_entry = logs
            .iter()
            .find(|e| e.message.contains("deezer session check"))
            .expect("deezer log entry should exist");
        let deezer_fields = deezer_entry
            .fields
            .as_ref()
            .and_then(|v| v.as_object())
            .expect("deezer fields should be an object");
        assert_eq!(
            deezer_fields.get("arl"),
            Some(&serde_json::json!("[REDACTED]"))
        );
        assert_eq!(
            deezer_fields.get("segment_idx"),
            Some(&serde_json::json!(4))
        );
        assert_eq!(deezer_fields.get("attempt"), Some(&serde_json::json!(2)));
        assert_eq!(
            deezer_fields.get("retryable"),
            Some(&serde_json::json!(true))
        );
    }

    #[test]
    fn test_log_buffer_push_sanitizes_nested_json_fields_and_preserves_types() {
        let buffer = LogBuffer::new(16);
        buffer.push(SystemLogEntry {
            id: String::new(),
            timestamp: Utc::now().to_rfc3339(),
            level: "warn".to_string(),
            target: "syncify_tidal_downloader".to_string(),
            module: "Tidal".to_string(),
            message: "retry with Bearer secret_bearer_token_123456".to_string(),
            fields: Some(serde_json::json!({
                "sp_dc": "sp_dc_secret_value",
                "sp_key": "sp_key_secret_value",
                "Set-Cookie": "sid=top_secret_cookie",
                "Authorization": "Basic dXNlcjpwYXNzd29yZDEyMw==",
                "credentials_json": "{\"secret\":\"abc\"}",
                "track_id": 42,
                "isrc": "USRC17607839",
                "elapsed_ms": 1250,
                "nested": {
                    "password": "my_password_123",
                    "url": "https://audio.tidal.com/stream?Signature=sig_nested&Expires=1790000000&Key-Pair-Id=KNESTED",
                    "headers": [
                        "Authorization: Basic dXNlcjpwYXNzd29yZDEyMw==",
                        "Bearer nested_bearer_token_abcdef"
                    ]
                }
            })),
        });

        let logs = buffer.get_logs(Some(5), None, None, None);
        assert_eq!(logs.len(), 1);
        let entry = &logs[0];
        assert!(!entry.message.contains("secret_bearer_token_123456"));

        let fields = entry.fields.as_ref().unwrap();
        let serialized = fields.to_string();
        for secret in [
            "sp_dc_secret_value",
            "sp_key_secret_value",
            "top_secret_cookie",
            "dXNlcjpwYXNzd29yZDEyMw==",
            "my_password_123",
            "sig_nested",
            "1790000000",
            "KNESTED",
            "nested_bearer_token_abcdef",
        ] {
            assert!(
                !serialized.contains(secret),
                "secret leaked in fields: {serialized}"
            );
        }

        assert_eq!(fields["sp_dc"], serde_json::json!("[REDACTED]"));
        assert_eq!(fields["sp_key"], serde_json::json!("[REDACTED]"));
        assert_eq!(fields["Set-Cookie"], serde_json::json!("[REDACTED]"));
        assert_eq!(fields["Authorization"], serde_json::json!("[REDACTED]"));
        assert_eq!(fields["credentials_json"], serde_json::json!("[REDACTED]"));
        assert_eq!(
            fields["nested"]["password"],
            serde_json::json!("[REDACTED]")
        );
        assert_eq!(fields["track_id"], serde_json::json!(42));
        assert_eq!(fields["isrc"], serde_json::json!("USRC17607839"));
        assert_eq!(fields["elapsed_ms"], serde_json::json!(1250));
    }
    #[test]
    fn el_mensaje_de_un_panic_se_extrae_de_str_y_string() {
        let from_str = std::panic::catch_unwind(|| panic!("RefCell already borrowed"))
            .expect_err("debe panickear");
        assert_eq!(
            panic_payload_message(from_str.as_ref()),
            "RefCell already borrowed"
        );
        let from_string =
            std::panic::catch_unwind(|| panic!("fallo {}", 7)).expect_err("debe panickear");
        assert_eq!(panic_payload_message(from_string.as_ref()), "fallo 7");
        assert!(panic_payload_message(&42_u8).contains("sin mensaje"));
    }

    #[test]
    fn el_informe_de_panic_lleva_hilo_ubicacion_mensaje_y_backtrace() {
        let report = format_panic_report("main", Some("tray.rs:455:19"), "boom", "frame 0");
        assert!(report.contains("thread 'main'"), "{report}");
        assert!(report.contains("tray.rs:455:19"), "{report}");
        assert!(report.contains("boom"), "{report}");
        assert!(report.contains("frame 0"), "{report}");
        assert!(format_panic_report("t", None, "m", "b").contains("desconocida"));
    }

    /// #848: un panic en otro hilo termina en el log (con backtrace) y
    /// instalar el hook dos veces no lo duplica.
    #[test]
    fn el_panic_hook_escribe_el_panic_en_el_log() {
        use tracing_subscriber::layer::SubscriberExt;

        install_panic_hook();
        install_panic_hook();

        let captured = CapturedConsole::default();
        let subscriber = tracing_subscriber::registry().with(console_fmt_layer(captured.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let _ = std::panic::catch_unwind(|| panic!("RefCell already borrowed"));
        });
        let out = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
        assert!(out.contains("RefCell already borrowed"), "{out}");
        assert!(out.contains("backtrace"), "{out}");
        assert_eq!(
            out.matches("panicked at").count(),
            1,
            "un panic = una entrada: {out}"
        );
    }
}
