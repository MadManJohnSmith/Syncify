//! Taxonomía de cierre de una sincronización (ADR-0006, decisiones 5, 17, 20
//! y 21, issue #79).
//!
//! Dos preguntas que antes se contestaban con predicados distintos en cada
//! sitio:
//!
//! - **¿Cómo terminó la ejecución?** [`RunVerdict`]: un hueco registrado
//!   (página que persiste el fallo tras el reintento) deja la corrida parcial;
//!   solo falla la que no importó nada. Un aviso de capacidad o una entidad no
//!   disponible en el proveedor no es un hueco.
//! - **¿Hay que avisar?** [`SyncAlert`]: fallo, parcial o reautenticación
//!   avisan; un sync correcto no interrumpe.

use crate::commands::notifications::NotificationKind;
use crate::commands::types::ServiceSyncResult;

/// Prefijo del contrato de credencial rechazada: el orquestador marca la
/// cuenta para reautenticar y termina esa cuenta con este error.
pub const REQUIRES_AUTH_PREFIX: &str = "RequiresAuth:";

/// Veredicto de ejecución de una corrida por cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunVerdict {
    /// Sin huecos ni avisos.
    Success,
    /// Sin huecos; con avisos (capacidad ausente, álbum no disponible…).
    SuccessWithWarnings,
    /// Con huecos registrados y algo importado: lo importado se conserva.
    Partial,
    /// Con huecos y nada importado.
    Failed,
}

impl RunVerdict {
    pub fn classify(gaps: usize, has_warnings: bool, imported_anything: bool) -> Self {
        match (gaps, imported_anything) {
            (0, _) if has_warnings => RunVerdict::SuccessWithWarnings,
            (0, _) => RunVerdict::Success,
            (_, true) => RunVerdict::Partial,
            (_, false) => RunVerdict::Failed,
        }
    }

    /// Literal de `ServiceSyncResult::sync_outcome` (contrato con la UI).
    pub fn sync_outcome(self) -> &'static str {
        match self {
            RunVerdict::Success => "success",
            RunVerdict::SuccessWithWarnings => "success_with_warnings",
            RunVerdict::Partial => "partial_failure",
            RunVerdict::Failed => "failed",
        }
    }

    /// Estado de la fila `sync_runs` (eje de ejecución de la decisión 5).
    pub fn run_status(self) -> &'static str {
        match self {
            RunVerdict::Success | RunVerdict::SuccessWithWarnings => "completed",
            RunVerdict::Partial => "partial",
            RunVerdict::Failed => "failed",
        }
    }

    /// Estado del snapshot de contadores de la cuenta: un hueco nunca
    /// certifica una colección completa.
    pub fn snapshot_state(self) -> &'static str {
        match self {
            RunVerdict::Success | RunVerdict::SuccessWithWarnings => "complete",
            RunVerdict::Partial => "partial",
            RunVerdict::Failed => "error",
        }
    }
}

/// Motivo de aviso de una cuenta (decisión 21). `None` en el llamador es un
/// sync correcto: no se notifica.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncAlert {
    Partial,
    Failed,
    Reauth,
}

impl SyncAlert {
    pub fn for_result(result: &Result<ServiceSyncResult, String>) -> Option<Self> {
        match result {
            Err(error) if error.starts_with(REQUIRES_AUTH_PREFIX) => Some(SyncAlert::Reauth),
            Err(_) => Some(SyncAlert::Failed),
            Ok(sync) if !sync.success => Some(SyncAlert::Failed),
            Ok(sync) => match sync.sync_outcome.as_deref() {
                Some("partial_failure") => Some(SyncAlert::Partial),
                Some("failed") => Some(SyncAlert::Failed),
                _ => None,
            },
        }
    }
}

/// Resultado de una cuenta dentro de una sincronización de varias cuentas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSyncReport {
    pub service: String,
    pub alert: Option<SyncAlert>,
    pub detail: String,
}

impl AccountSyncReport {
    pub fn from_result(service: &str, result: &Result<ServiceSyncResult, String>) -> Self {
        let detail = match result {
            Ok(sync) => sync.message.clone(),
            Err(error) => error.clone(),
        };
        Self {
            service: service.to_string(),
            alert: SyncAlert::for_result(result),
            detail,
        }
    }
}

/// Aviso agregado de una sincronización de varias cuentas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncAlertSummary {
    pub kind: NotificationKind,
    pub title: String,
    pub message: String,
}

/// Aviso de la sincronización o `None` si todas las cuentas terminaron bien.
/// El título sigue al motivo más grave; el mensaje nombra cada cuenta que
/// avisa y cuántas terminaron bien.
pub fn summarize_alerts(reports: &[AccountSyncReport]) -> Option<SyncAlertSummary> {
    let worst = reports.iter().filter_map(|r| r.alert).max()?;
    let ok = reports.iter().filter(|r| r.alert.is_none()).count();
    let (kind, title) = match worst {
        SyncAlert::Reauth => (NotificationKind::Error, "Reconnect required"),
        SyncAlert::Failed => (NotificationKind::Error, "Sync failed"),
        SyncAlert::Partial => (NotificationKind::Warning, "Sync incomplete"),
    };
    let flagged: Vec<String> = reports
        .iter()
        .filter_map(|r| {
            let label = match r.alert? {
                SyncAlert::Reauth => "reconnect required",
                SyncAlert::Failed => "failed",
                SyncAlert::Partial => "partial",
            };
            Some(format!("{} ({}): {}", r.service, label, r.detail))
        })
        .collect();
    let mut message = flagged.join("; ");
    if ok > 0 {
        message = format!("{} account(s) synchronized; {}", ok, message);
    }
    Some(SyncAlertSummary {
        kind,
        title: title.to_string(),
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(success: bool, outcome: &str) -> ServiceSyncResult {
        ServiceSyncResult {
            service: "qobuz".into(),
            success,
            message: format!("outcome {}", outcome),
            sync_outcome: Some(outcome.into()),
            ..Default::default()
        }
    }

    #[test]
    fn un_hueco_con_algo_importado_es_parcial_y_sin_nada_es_fallo() {
        assert_eq!(RunVerdict::classify(0, false, true), RunVerdict::Success);
        assert_eq!(RunVerdict::classify(0, false, false), RunVerdict::Success);
        assert_eq!(
            RunVerdict::classify(0, true, true),
            RunVerdict::SuccessWithWarnings
        );
        assert_eq!(RunVerdict::classify(2, true, true), RunVerdict::Partial);
        assert_eq!(RunVerdict::classify(1, false, false), RunVerdict::Failed);
    }

    #[test]
    fn los_tres_ejes_del_veredicto_no_se_contradicen() {
        let cases = [
            (RunVerdict::Success, "success", "completed", "complete"),
            (
                RunVerdict::SuccessWithWarnings,
                "success_with_warnings",
                "completed",
                "complete",
            ),
            (RunVerdict::Partial, "partial_failure", "partial", "partial"),
            (RunVerdict::Failed, "failed", "failed", "error"),
        ];
        for (verdict, outcome, run, snapshot) in cases {
            assert_eq!(verdict.sync_outcome(), outcome);
            assert_eq!(verdict.run_status(), run);
            assert_eq!(verdict.snapshot_state(), snapshot);
        }
    }

    #[test]
    fn solo_avisan_fallo_parcial_y_reautenticacion() {
        assert_eq!(SyncAlert::for_result(&Ok(result(true, "success"))), None);
        assert_eq!(
            SyncAlert::for_result(&Ok(result(true, "success_with_warnings"))),
            None
        );
        assert_eq!(
            SyncAlert::for_result(&Ok(result(true, "partial_failure"))),
            Some(SyncAlert::Partial)
        );
        assert_eq!(
            SyncAlert::for_result(&Ok(result(false, "failed"))),
            Some(SyncAlert::Failed)
        );
        assert_eq!(
            SyncAlert::for_result(&Err("network down".into())),
            Some(SyncAlert::Failed)
        );
        assert_eq!(
            SyncAlert::for_result(&Err(
                "RequiresAuth: Qobuz session rejected (401) while fetching favorites".into()
            )),
            Some(SyncAlert::Reauth)
        );
    }

    #[test]
    fn un_sync_correcto_no_notifica() {
        let reports = vec![
            AccountSyncReport::from_result("qobuz", &Ok(result(true, "success"))),
            AccountSyncReport::from_result("tidal", &Ok(result(true, "success_with_warnings"))),
        ];
        assert_eq!(summarize_alerts(&reports), None);
        assert_eq!(summarize_alerts(&[]), None);
    }

    #[test]
    fn el_aviso_sigue_al_motivo_mas_grave_y_nombra_cada_cuenta() {
        let reports = vec![
            AccountSyncReport::from_result("qobuz", &Ok(result(true, "success"))),
            AccountSyncReport::from_result("tidal", &Ok(result(true, "partial_failure"))),
            AccountSyncReport::from_result(
                "spotify",
                &Err("RequiresAuth: Spotify authentication failed: 401".into()),
            ),
        ];
        let summary = summarize_alerts(&reports).expect("hay avisos");
        assert_eq!(summary.kind, NotificationKind::Error);
        assert_eq!(summary.title, "Reconnect required");
        assert!(summary.message.starts_with("1 account(s) synchronized; "));
        assert!(summary
            .message
            .contains("tidal (partial): outcome partial_failure"));
        assert!(summary.message.contains("spotify (reconnect required): "));
        assert!(!summary.message.contains("qobuz"));
    }

    #[test]
    fn solo_parciales_es_un_aviso_no_un_error() {
        let reports = vec![AccountSyncReport::from_result(
            "deezer",
            &Ok(result(true, "partial_failure")),
        )];
        let summary = summarize_alerts(&reports).expect("parcial avisa");
        assert_eq!(summary.kind, NotificationKind::Warning);
        assert_eq!(summary.title, "Sync incomplete");
        assert_eq!(summary.message, "deezer (partial): outcome partial_failure");
    }
}
