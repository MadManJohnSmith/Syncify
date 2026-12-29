//! Cross-platform audio output device enumeration and shared-mode sink opening
//! via `rodio` + `cpal`.

use std::collections::HashSet;

use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::cpal::{default_host, Device, DeviceId};
use rodio::stream::{DeviceSinkBuilder, MixerDeviceSink};

use crate::EngineError;

/// Plain-language fallback reason when the saved output device is not present.
pub const OUTPUT_DEVICE_UNAVAILABLE_REASON: &str =
    "Saved output device is unavailable; fell back to system default.";

/// Plain-language fallback reason when opening the selected output device fails.
pub const OUTPUT_DEVICE_OPEN_FAILED_REASON: &str =
    "Could not open the selected output device. Using system default instead.";

/// Metadata for a single OS audio output device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceInfo {
    /// Stable host-scoped identifier (`cpal::DeviceId::to_string()`), or the
    /// device name if the host backend cannot produce a `DeviceId`.
    pub id: String,
    /// Human-readable device name shown in Settings.
    pub name: String,
    /// `true` when this device matches the OS default output device.
    pub is_default: bool,
}

/// Active output sink status reported by the player engine and settings probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceStatus {
    /// Device ID requested by the user (`None` = System Default).
    pub requested_id: Option<String>,
    /// Identifier of the device currently serving audio, if known.
    pub active_id: Option<String>,
    /// Human-readable name of the device currently serving audio, if known.
    pub active_name: Option<String>,
    /// `true` when audio is routed to the OS default output device.
    pub using_default: bool,
    /// Non-empty explanation when the requested device was unavailable or
    /// failed to open and playback fell back to the OS default sink.
    pub fallback_reason: Option<String>,
}

impl OutputDeviceStatus {
    /// Default status before a sink has been probed or opened.
    pub fn system_default() -> Self {
        Self {
            requested_id: None,
            active_id: None,
            active_name: None,
            using_default: true,
            fallback_reason: None,
        }
    }
}

impl Default for OutputDeviceStatus {
    fn default() -> Self {
        Self::system_default()
    }
}

fn device_name(device: &Device) -> Option<String> {
    device
        .description()
        .ok()
        .map(|desc| desc.name().trim().to_string())
        .filter(|name| !name.is_empty())
}

fn device_id_string(device: &Device) -> Option<String> {
    device
        .id()
        .ok()
        .map(|id| id.to_string())
        .filter(|id| !id.trim().is_empty())
}

fn describe_device(device: &Device) -> Option<(String, String)> {
    let name = device_name(device);
    let id = device_id_string(device);
    match (id, name) {
        (Some(id), Some(name)) => Some((id, name)),
        (Some(id), None) => Some((id.clone(), id)),
        (None, Some(name)) => Some((name.clone(), name)),
        (None, None) => None,
    }
}

fn default_device_identity() -> (Option<String>, Option<String>) {
    default_host()
        .default_output_device()
        .and_then(|dev| describe_device(&dev))
        .map(|(id, name)| (Some(id), Some(name)))
        .unwrap_or((None, None))
}

/// Enumerates all available shared-mode audio output devices on the current OS
/// host (`ALSA/PipeWire`, `WASAPI`, `CoreAudio`), marking the OS default.
pub fn list_output_devices() -> Result<Vec<OutputDeviceInfo>, EngineError> {
    let host = default_host();
    let (default_id, default_name) = host
        .default_output_device()
        .and_then(|dev| describe_device(&dev))
        .map(|(id, name)| (Some(id), Some(name)))
        .unwrap_or((None, None));

    let raw_devices = host
        .output_devices()
        .map_err(|e| EngineError::OutputUnavailable(e.to_string()))?;

    let mut seen = HashSet::new();
    let mut devices = Vec::new();
    for device in raw_devices {
        let Some((id, name)) = describe_device(&device) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let is_default = default_id.as_deref() == Some(id.as_str())
            || (default_id.is_none() && default_name.as_deref() == Some(name.as_str()));
        devices.push(OutputDeviceInfo {
            id,
            name,
            is_default,
        });
    }

    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(devices)
}

/// Pure status resolution against a device snapshot (used before lazy engine
/// startup and in deterministic unit tests).
pub fn resolve_output_device_status(
    requested_id: Option<&str>,
    devices: &[OutputDeviceInfo],
) -> OutputDeviceStatus {
    let requested = requested_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string);
    let default_dev = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first());

    let Some(req_id) = requested else {
        return OutputDeviceStatus {
            requested_id: None,
            active_id: default_dev.map(|d| d.id.clone()),
            active_name: default_dev.map(|d| d.name.clone()),
            using_default: true,
            fallback_reason: None,
        };
    };

    if let Some(matched) = devices.iter().find(|d| d.id == req_id || d.name == req_id) {
        return OutputDeviceStatus {
            requested_id: Some(req_id),
            active_id: Some(matched.id.clone()),
            active_name: Some(matched.name.clone()),
            using_default: matched.is_default,
            fallback_reason: None,
        };
    }

    OutputDeviceStatus {
        requested_id: Some(req_id),
        active_id: default_dev.map(|d| d.id.clone()),
        active_name: default_dev.map(|d| d.name.clone()),
        using_default: true,
        fallback_reason: Some(OUTPUT_DEVICE_UNAVAILABLE_REASON.to_string()),
    }
}

fn find_output_device(req_id: &str) -> Option<Device> {
    let host = default_host();
    if let Ok(parsed) = req_id.parse::<DeviceId>() {
        if let Some(device) = host.device_by_id(&parsed) {
            if device.supports_output() {
                return Some(device);
            }
        }
    }
    let devices = host.output_devices().ok()?;
    devices.into_iter().find(|dev| {
        device_id_string(dev).as_deref() == Some(req_id)
            || device_name(dev).as_deref() == Some(req_id)
    })
}

/// Opens a shared-mode `rodio` sink for `requested_id` (`None` = OS default).
/// If a requested device is missing or fails to open, falls back to the OS
/// default sink and populates `OutputDeviceStatus::fallback_reason`.
pub(crate) fn open_rodio_sink(
    requested_id: Option<&str>,
) -> Result<(MixerDeviceSink, OutputDeviceStatus), EngineError> {
    let requested = requested_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string);
    let (default_id, default_name) = default_device_identity();

    let Some(req_id) = requested else {
        let sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|e| EngineError::OutputUnavailable(e.to_string()))?;
        return Ok((
            sink,
            OutputDeviceStatus {
                requested_id: None,
                active_id: default_id,
                active_name: default_name,
                using_default: true,
                fallback_reason: None,
            },
        ));
    };

    if let Some(device) = find_output_device(&req_id) {
        let (resolved_id, resolved_name) =
            describe_device(&device).unwrap_or_else(|| (req_id.clone(), req_id.clone()));
        let is_default = default_id.as_deref() == Some(resolved_id.as_str());
        match DeviceSinkBuilder::from_device(device).and_then(|b| b.open_sink_or_fallback()) {
            Ok(sink) => {
                tracing::info!(
                    device_id = %resolved_id,
                    device_name = %resolved_name,
                    "player: opened selected audio output device"
                );
                return Ok((
                    sink,
                    OutputDeviceStatus {
                        requested_id: Some(req_id),
                        active_id: Some(resolved_id),
                        active_name: Some(resolved_name),
                        using_default: is_default,
                        fallback_reason: None,
                    },
                ));
            }
            Err(err) => {
                tracing::warn!(
                    requested_id = %req_id,
                    error = %err,
                    "player: failed to open selected audio output device; falling back to system default"
                );
                let sink = DeviceSinkBuilder::open_default_sink()
                    .map_err(|e| EngineError::OutputUnavailable(e.to_string()))?;
                return Ok((
                    sink,
                    OutputDeviceStatus {
                        requested_id: Some(req_id),
                        active_id: default_id,
                        active_name: default_name,
                        using_default: true,
                        fallback_reason: Some(OUTPUT_DEVICE_OPEN_FAILED_REASON.to_string()),
                    },
                ));
            }
        }
    }

    tracing::warn!(
        requested_id = %req_id,
        "player: saved audio output device not found; falling back to system default"
    );
    let sink = DeviceSinkBuilder::open_default_sink()
        .map_err(|e| EngineError::OutputUnavailable(e.to_string()))?;
    Ok((
        sink,
        OutputDeviceStatus {
            requested_id: Some(req_id),
            active_id: default_id,
            active_name: default_name,
            using_default: true,
            fallback_reason: Some(OUTPUT_DEVICE_UNAVAILABLE_REASON.to_string()),
        },
    ))
}
