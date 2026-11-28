//! Sondas tipadas por Fuente de letras (LY04a, #418).
//!
//! Una Fuente con credencial declara aquí su sonda: la variable de entorno que
//! sirve de respaldo y la clave de ajustes donde vive la credencial guardada.
//! La sonda hace una petición real mínima contra el endpoint ya byte-verificado
//! de cada Fuente y devuelve un [`LyricsSourceProbe`] tipado con tres desenlaces:
//!
//! ```text
//! ok                 la Fuente respondió en la forma esperada
//! missing_credential no hay credencial guardada ni variable de entorno
//! source_unavailable la Fuente no respondió o rechazó la credencial (con detalle)
//! ```
//!
//! La resolución de credencial es «guardada > entorno». El crate no conoce la
//! base de datos: la fachada lee la clave de ajustes, la descifra y la pasa como
//! `stored`; si no hay valor, la sonda cae a `std::env::var`.
//!
//! Los tests offline con servidor falso viven en `tests/lyrics_probes.rs`; el
//! sondeo contra Fuentes reales queda `#[ignore]`.

use anyhow::{anyhow, Result};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::debug;

use crate::client::LyricsClient;
use crate::failures::redact_failure_detail;

/// Desenlace de una sonda de Fuente de letras.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsSourceProbeStatus {
    /// La Fuente respondió en la forma esperada.
    Ok,
    /// La Fuente necesita credencial y no hay guardada ni en el entorno.
    MissingCredential,
    /// Fallo de red, HTTP o credencial rechazada; `detail` lo describe.
    SourceUnavailable,
}

/// Resultado tipado de sondear una Fuente de letras.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsSourceProbe {
    pub provider_id: String,
    pub status: LyricsSourceProbeStatus,
    pub detail: Option<String>,
}

impl LyricsSourceProbe {
    pub fn is_ok(&self) -> bool {
        self.status == LyricsSourceProbeStatus::Ok
    }
}

/// Contrato de una Fuente que necesita (o acepta) credencial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsSourceProbeSpec {
    /// `provider_id` del catálogo de Fuentes (`lyrics_provider_settings`).
    pub provider_id: &'static str,
    /// Variable de entorno de respaldo cuando no hay credencial guardada.
    pub env_var: &'static str,
    /// Clave de la tabla `settings` donde la fachada guarda la credencial.
    pub setting_key: &'static str,
    /// `true` si sin credencial la sonda debe devolver `missing_credential`.
    pub credential_required: bool,
}

/// Fuentes con sonda declarada. Musixmatch comparte el usertoken entre sus dos
/// variantes (`richsync` y `plain`) y la credencial es opcional: sin ella el
/// motor obtiene un token automático.
pub const LYRICS_SOURCE_PROBES: &[LyricsSourceProbeSpec] = &[
    LyricsSourceProbeSpec {
        provider_id: "spotify_color",
        env_var: "SPOTIFY_SP_DC",
        setting_key: "lyrics_source_spotify_sp_dc",
        credential_required: true,
    },
    LyricsSourceProbeSpec {
        provider_id: "musixmatch_richsync",
        env_var: "MUSIXMATCH_USER_TOKEN",
        setting_key: "lyrics_source_musixmatch_usertoken",
        credential_required: false,
    },
    LyricsSourceProbeSpec {
        provider_id: "musixmatch_plain",
        env_var: "MUSIXMATCH_USER_TOKEN",
        setting_key: "lyrics_source_musixmatch_usertoken",
        credential_required: false,
    },
];

/// Spec de sonda para un `provider_id`, si la Fuente declara una.
pub fn lyrics_source_probe_spec(provider_id: &str) -> Option<&'static LyricsSourceProbeSpec> {
    LYRICS_SOURCE_PROBES
        .iter()
        .find(|spec| spec.provider_id == provider_id)
}

/// Resolución de credencial de la sonda: la guardada si existe; si no, la
/// variable de entorno de la Fuente. Un valor vacío o solo espacios no cuenta.
pub fn resolve_probe_credential(
    spec: &LyricsSourceProbeSpec,
    stored: Option<&str>,
) -> Option<String> {
    if let Some(value) = normalize_credential(stored) {
        return Some(value);
    }
    std::env::var(spec.env_var)
        .ok()
        .and_then(|value| normalize_credential(Some(&value)))
}

fn normalize_credential(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Endpoints de las sondas. Se inyectan para que los tests usen un servidor
/// falso local sin tocar red; en producción valen los `Default`.
#[derive(Debug, Clone)]
pub struct LyricsProbeEndpoints {
    pub spotify_access_token: String,
    pub musixmatch_token: String,
    pub musixmatch_search: String,
}

impl Default for LyricsProbeEndpoints {
    fn default() -> Self {
        Self {
            spotify_access_token:
                "https://open.spotify.com/get_access_token?reason=transport&productType=web_player"
                    .to_string(),
            musixmatch_token:
                "https://apic-desktop.musixmatch.com/ws/1.1/token.get?app_id=web-desktop-app-v1.0"
                    .to_string(),
            musixmatch_search: "https://apic-desktop.musixmatch.com/ws/1.1/track.search"
                .to_string(),
        }
    }
}

impl LyricsClient {
    /// Resuelve la credencial (guardada > entorno) y sondea la Fuente.
    ///
    /// Devuelve error solo si el `provider_id` no declara sonda; los fallos de
    /// la Fuente son un resultado tipado, no un error de transporte del comando.
    pub async fn probe_source(
        &self,
        provider_id: &str,
        stored: Option<&str>,
    ) -> Result<LyricsSourceProbe> {
        let spec = lyrics_source_probe_spec(provider_id)
            .ok_or_else(|| anyhow!("no lyrics source probe declared for '{}'", provider_id))?;
        let credential = resolve_probe_credential(spec, stored);
        self.probe_source_with_credential(provider_id, credential.as_deref(), &Default::default())
            .await
    }

    /// Variante inyectable de la sonda: credencial ya resuelta y endpoints
    /// alternativos. Los tests offline la usan con un servidor falso.
    pub async fn probe_source_with_credential(
        &self,
        provider_id: &str,
        credential: Option<&str>,
        endpoints: &LyricsProbeEndpoints,
    ) -> Result<LyricsSourceProbe> {
        let spec = lyrics_source_probe_spec(provider_id)
            .ok_or_else(|| anyhow!("no lyrics source probe declared for '{}'", provider_id))?;
        if credential.is_none() && spec.credential_required {
            return Ok(missing_credential(spec));
        }
        let result = match spec.provider_id {
            "spotify_color" => self.probe_spotify(spec, credential, endpoints).await,
            "musixmatch_richsync" | "musixmatch_plain" => {
                self.probe_musixmatch(spec, credential, endpoints).await
            }
            _ => {
                return Err(anyhow!(
                    "no lyrics source probe implemented for '{}'",
                    provider_id
                ))
            }
        };
        Ok(result)
    }

    async fn probe_spotify(
        &self,
        spec: &LyricsSourceProbeSpec,
        credential: Option<&str>,
        endpoints: &LyricsProbeEndpoints,
    ) -> LyricsSourceProbe {
        let Some(sp_dc) = credential else {
            return missing_credential(spec);
        };

        let response = self
            .client
            .get(&endpoints.spotify_access_token)
            .header("Cookie", format!("sp_dc={}", sp_dc))
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36",
            )
            .header("Referer", "https://open.spotify.com/")
            .send()
            .await;

        let response = match response {
            Ok(response) => response,
            Err(error) => {
                return source_unavailable(spec, format!("transport error: {}", error));
            }
        };
        if !response.status().is_success() {
            return source_unavailable(spec, format!("HTTP {}", status_code(response.status())));
        }
        match response.json::<Value>().await {
            Ok(json)
                if json
                    .get("accessToken")
                    .and_then(Value::as_str)
                    .is_some_and(|token| !token.trim().is_empty()) =>
            {
                ok(spec)
            }
            Ok(_) => source_unavailable(
                spec,
                "credential rejected: response has no accessToken".to_string(),
            ),
            Err(error) => source_unavailable(spec, format!("invalid JSON: {}", error)),
        }
    }

    async fn probe_musixmatch(
        &self,
        spec: &LyricsSourceProbeSpec,
        credential: Option<&str>,
        endpoints: &LyricsProbeEndpoints,
    ) -> LyricsSourceProbe {
        match credential {
            Some(usertoken) => {
                let url = with_query(
                    &endpoints.musixmatch_search,
                    &format!(
                        "app_id=web-desktop-app-v1.0&usertoken={}&q_artist=Coldplay&q_track=Yellow&page_size=1",
                        urlencoding::encode(usertoken)
                    ),
                );
                let response = self
                    .client
                    .get(&url)
                    .header(
                        "User-Agent",
                        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                    )
                    .send()
                    .await;
                match response {
                    Ok(response) if !response.status().is_success() => {
                        source_unavailable(spec, format!("HTTP {}", status_code(response.status())))
                    }
                    Ok(response) => self.check_musixmatch_search_payload(spec, response).await,
                    Err(error) => source_unavailable(spec, format!("transport error: {}", error)),
                }
            }
            // El usertoken es opcional: sin credencial la sonda valida el camino
            // automático que usa el motor (`token.get`).
            None => {
                let response = self
                    .client
                    .get(&endpoints.musixmatch_token)
                    .header(
                        "User-Agent",
                        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                    )
                    .send()
                    .await;
                match response {
                    Ok(response) if !response.status().is_success() => {
                        source_unavailable(spec, format!("HTTP {}", status_code(response.status())))
                    }
                    Ok(response) => self.check_musixmatch_token_payload(spec, response).await,
                    Err(error) => source_unavailable(spec, format!("transport error: {}", error)),
                }
            }
        }
    }

    async fn check_musixmatch_search_payload(
        &self,
        spec: &LyricsSourceProbeSpec,
        response: reqwest::Response,
    ) -> LyricsSourceProbe {
        match response.json::<Value>().await {
            Ok(json) => {
                let status = json["message"]["header"]["status_code"]
                    .as_i64()
                    .unwrap_or(0);
                if status == 200 {
                    ok(spec)
                } else {
                    source_unavailable(spec, format!("Musixmatch status_code {}", status))
                }
            }
            Err(error) => source_unavailable(spec, format!("invalid JSON: {}", error)),
        }
    }

    async fn check_musixmatch_token_payload(
        &self,
        spec: &LyricsSourceProbeSpec,
        response: reqwest::Response,
    ) -> LyricsSourceProbe {
        match response.json::<Value>().await {
            Ok(json) => {
                let status = json["message"]["header"]["status_code"]
                    .as_i64()
                    .unwrap_or(0);
                let token_present = json["message"]["body"]["user_token"]
                    .as_str()
                    .is_some_and(|token| !token.trim().is_empty());
                if status == 200 && token_present {
                    debug!(
                        "[LyricsProbe] {} responds with an automatic usertoken",
                        spec.provider_id
                    );
                    ok(spec)
                } else if status != 200 {
                    source_unavailable(spec, format!("Musixmatch status_code {}", status))
                } else {
                    source_unavailable(spec, "Musixmatch response has no user_token".to_string())
                }
            }
            Err(error) => source_unavailable(spec, format!("invalid JSON: {}", error)),
        }
    }
}

fn ok(spec: &LyricsSourceProbeSpec) -> LyricsSourceProbe {
    LyricsSourceProbe {
        provider_id: spec.provider_id.to_string(),
        status: LyricsSourceProbeStatus::Ok,
        detail: None,
    }
}

fn missing_credential(spec: &LyricsSourceProbeSpec) -> LyricsSourceProbe {
    LyricsSourceProbe {
        provider_id: spec.provider_id.to_string(),
        status: LyricsSourceProbeStatus::MissingCredential,
        detail: Some(format!(
            "missing credential: save it in settings ('{}') or set {}",
            spec.setting_key, spec.env_var
        )),
    }
}

fn source_unavailable(spec: &LyricsSourceProbeSpec, detail: String) -> LyricsSourceProbe {
    LyricsSourceProbe {
        provider_id: spec.provider_id.to_string(),
        status: LyricsSourceProbeStatus::SourceUnavailable,
        // Un error de transporte puede arrastrar la URL con `usertoken`: el
        // detalle se muestra en la UI y nunca debe contener la credencial.
        detail: Some(redact_failure_detail(&format!(
            "source unavailable: {}",
            detail
        ))),
    }
}

fn status_code(status: StatusCode) -> u16 {
    status.as_u16()
}

fn with_query(endpoint: &str, query: &str) -> String {
    let separator = if endpoint.contains('?') { '&' } else { '?' };
    format!("{}{}{}", endpoint, separator, query)
}
