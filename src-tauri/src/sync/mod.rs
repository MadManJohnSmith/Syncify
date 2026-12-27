//! Contrato de sincronización (ADR-0006, #64/#65).
//!
//! Dos seams, según la decisión de pruebas del spec:
//!
//! - **Seam 1 — job** ([`job`]): la corrida `SyncRun` con identidad, estado,
//!   progreso, cancelación e historial. Se prueba contra [`fake`]
//!   (`FakeLibrarySource`) y BD `:memory:`, sin red.
//! - **Seam 2 — adaptador** ([`source`]): la interfaz única `LibrarySource`
//!   que los proveedores implementan. Qobuz entra primero
//!   ([`qobuz_source`]); el resto de proveedores siguen por el camino antiguo
//!   hasta sus tickets.

pub mod batch;
pub mod collection;
pub mod deezer_source;
pub mod events;
#[cfg(any(test, feature = "test-helpers"))]
pub mod fake;
pub mod job;
pub mod mirror;
pub mod outcome;
pub mod playlist_send;
pub mod playlist_write;
pub mod profile;
pub mod qobuz_source;
pub mod runs;
pub mod source;
pub mod spotify_source;
pub mod tidal_source;

pub use events::SyncRunEvent;
pub use qobuz_source::QobuzLibrarySource;
pub use source::{LibrarySource, SourceErrorKind};
