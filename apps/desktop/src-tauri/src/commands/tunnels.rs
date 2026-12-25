//! Port-forward tunnels: start/stop a tunnel or one forward, list the live ones.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use super::client_ids::{client_chosen_id, id_in_use};
use super::device_access::{find_device, ssh_target_of};
use super::host_keys::TauriPrompter;
use crate::device::{Connection, Device, Forward};
use crate::error::AppError;
use crate::state::AppState;
use crate::tunnel::{ForwardStatus, TunnelInfo, TunnelParams, TunnelSink, TunnelStatus};

const TUNNEL_STATUS_EVENT: &str = "tunnel_status";
const TUNNEL_LATENCY_EVENT: &str = "tunnel_latency";

/// Wire payload of the `tunnel_status` event, `camelCase`. `forwards` carries
/// per-forward bind state on a `listening` status and is empty otherwise.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TunnelStatusPayload {
    tunnel_id: String,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    /// The `AppError` code of an `error` status (absent otherwise), so the
    /// frontend can tell a drop worth reconnecting from a final failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
    forwards: Vec<ForwardStatus>,
}

/// Wire payload of the `tunnel_latency` event, `camelCase`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TunnelLatencyPayload {
    tunnel_id: String,
    latency_ms: u64,
}

impl TunnelLatencyPayload {
    fn new(tunnel_id: String, latency: Duration) -> Self {
        let latency_ms = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX);
        Self {
            tunnel_id,
            latency_ms,
        }
    }
}

/// Production [`TunnelSink`]: emits `tunnel_status` and `tunnel_latency` events. Carries only the
/// tunnel id and non-secret payloads — never a credential.
struct TauriTunnelSink {
    app: AppHandle,
    tunnel_id: String,
}

impl TauriTunnelSink {
    fn emit_status(
        &self,
        status: TunnelStatus,
        message: Option<String>,
        code: Option<&'static str>,
        forwards: Vec<ForwardStatus>,
    ) {
        let _ = self.app.emit(
            TUNNEL_STATUS_EVENT,
            TunnelStatusPayload {
                tunnel_id: self.tunnel_id.clone(),
                status: status.as_str(),
                message,
                code,
                forwards,
            },
        );
    }
}

impl TunnelSink for TauriTunnelSink {
    fn on_status(
        &self,
        status: TunnelStatus,
        message: Option<String>,
        forwards: Vec<ForwardStatus>,
    ) {
        self.emit_status(status, message, None, forwards);
    }

    fn on_latency(&self, latency: Duration) {
        let payload = TunnelLatencyPayload::new(self.tunnel_id.clone(), latency);
        let _ = self.app.emit(TUNNEL_LATENCY_EVENT, payload);
    }

    fn on_error(&self, err: &AppError) {
        self.emit_status(
            TunnelStatus::Error,
            Some(err.to_string()),
            Some(err.code()),
            Vec::new(),
        );
    }
}

/// The forwards of a device, or an error if the device is not SSH (no
/// tunnels) or has no forwards configured (nothing to bind).
fn tunnel_forwards_of(device: &Device) -> Result<&[Forward], AppError> {
    // Stores load without validating, so a hand-edited devices.json (e.g. a
    // forward bound to 0.0.0.0) is caught here with a clear message.
    device.validate()?;
    match &device.connection {
        Connection::Ssh { forwards, .. } => {
            if forwards.is_empty() {
                return Err(AppError::Validation(
                    "this device has no port forwards configured".to_string(),
                ));
            }
            Ok(forwards)
        }
        _ => Err(AppError::Validation(
            "only SSH devices support tunnels".to_string(),
        )),
    }
}

/// The device's forwards named in `ids` (in the device's order); an error when
/// none of them exists (e.g. deleted from the device meanwhile).
fn selected_forwards(forwards: &[Forward], ids: &[String]) -> Result<Vec<Forward>, AppError> {
    let selected: Vec<Forward> = forwards
        .iter()
        .filter(|f| ids.contains(&f.id))
        .cloned()
        .collect();
    if selected.is_empty() {
        return Err(AppError::Validation(
            "the requested port forward no longer exists on this device".to_string(),
        ));
    }
    Ok(selected)
}

/// Start a tunnel for a device: open one SSH connection and bind a local
/// listener for each of the device's forwards listed in `forward_ids` (SPEC
/// tunnels §3). Returns the new `tunnelId`; the tunnel is driven on a
/// background task reporting over `tunnel_status`.
#[tauri::command]
pub async fn start_tunnel(
    app: AppHandle,
    state: State<'_, AppState>,
    tunnel_id: String,
    device_id: String,
    forward_ids: Vec<String>,
) -> Result<String, AppError> {
    let tunnel_id = client_chosen_id(tunnel_id, |id| id_in_use(&state, id))?;
    let device = find_device(&state, &device_id)?;
    let forwards = selected_forwards(tunnel_forwards_of(&device)?, &forward_ids)?;
    let target = ssh_target_of(&state, &device).await?;
    state.tunnel_manager.spawn_tunnel(
        tunnel_id.clone(),
        TunnelParams {
            device_id,
            target,
            forwards,
        },
        tunnel_sink(&app, &tunnel_id),
        Arc::new(TauriPrompter { app }),
    );
    Ok(tunnel_id)
}

fn tunnel_sink(app: &AppHandle, tunnel_id: &str) -> Arc<dyn TunnelSink> {
    Arc::new(TauriTunnelSink {
        app: app.clone(),
        tunnel_id: tunnel_id.to_string(),
    })
}

/// Stop a tunnel by id (SPEC tunnels §3), releasing its bound local listeners.
/// Idempotent: an unknown/already-stopped tunnel is a no-op.
#[tauri::command]
pub async fn stop_tunnel(state: State<'_, AppState>, tunnel_id: String) -> Result<(), AppError> {
    state.tunnel_manager.stop_tunnel(&tunnel_id).await;
    Ok(())
}

/// Bind one more of the device's forwards on a live tunnel's SSH connection;
/// the result arrives as a new `listening` `tunnel_status`.
#[tauri::command]
pub async fn start_tunnel_forward(
    state: State<'_, AppState>,
    tunnel_id: String,
    forward_id: String,
) -> Result<(), AppError> {
    let not_running = || AppError::Validation("this tunnel is no longer running".to_string());
    let device_id = state
        .tunnel_manager
        .device_of(&tunnel_id)
        .ok_or_else(not_running)?;
    let device = find_device(&state, &device_id)?;
    let forward = selected_forwards(tunnel_forwards_of(&device)?, &[forward_id])?.remove(0);
    if !state.tunnel_manager.add_forward(&tunnel_id, forward).await {
        return Err(not_running());
    }
    Ok(())
}

/// Release one forward of a live tunnel; releasing its last bound forward ends
/// the tunnel. Idempotent: an unknown tunnel or forward is a no-op.
#[tauri::command]
pub async fn stop_tunnel_forward(
    state: State<'_, AppState>,
    tunnel_id: String,
    forward_id: String,
) -> Result<(), AppError> {
    state
        .tunnel_manager
        .remove_forward(&tunnel_id, forward_id)
        .await;
    Ok(())
}

/// List the live tunnels (SPEC tunnels §3) so a freshly-mounted UI can show
/// what is already running; live per-forward detail arrives via `tunnel_status`.
#[tauri::command]
pub fn list_tunnels(state: State<'_, AppState>) -> Result<Vec<TunnelInfo>, AppError> {
    Ok(state.tunnel_manager.list())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::test_support::*;

    #[test]
    fn tunnel_latency_payload_is_whole_milliseconds_rounded_down() {
        let payload = |micros| {
            let latency = Duration::from_micros(micros);
            let id = "t1".to_string();
            serde_json::to_value(TunnelLatencyPayload::new(id, latency)).unwrap()
        };
        let expected = serde_json::json!({ "tunnelId": "t1", "latencyMs": 0 });
        assert_eq!(payload(900), expected);
        assert_eq!(payload(23_900)["latencyMs"], 23);
    }

    #[test]
    fn tunnel_status_payload_carries_the_error_code_only_when_set() {
        let payload = |code| TunnelStatusPayload {
            tunnel_id: "t1".to_string(),
            status: "error",
            message: Some("authentication failed".to_string()),
            code,
            forwards: Vec::new(),
        };
        let with_code = serde_json::to_value(payload(Some("SshAuth"))).unwrap();
        assert_eq!(with_code["code"], "SshAuth");
        assert_eq!(with_code["tunnelId"], "t1");
        let without = serde_json::to_value(payload(None)).unwrap();
        assert!(without.get("code").is_none());
    }

    #[test]
    fn tunnel_forwards_of_a_valid_device_are_found() {
        assert!(tunnel_forwards_of(&device_with_forward("127.0.0.1")).is_ok());
    }

    #[test]
    fn tunnel_forwards_revalidate_a_device_edited_on_disk() {
        // devices.json is loaded without validation, so a hand-edited
        // non-loopback forward must be refused when the tunnel starts.
        let device = device_with_forward("0.0.0.0");
        let err = tunnel_forwards_of(&device).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
    }

    #[test]
    fn selected_forwards_keeps_only_the_requested_existing_ones() {
        let device = device_with_forward("127.0.0.1");
        let forwards = tunnel_forwards_of(&device).unwrap();
        let ids = ["gone".to_string(), "f1".to_string()];
        let selected = selected_forwards(forwards, &ids).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, "f1");
        let err = selected_forwards(forwards, &["gone".to_string()]).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
    }
}
