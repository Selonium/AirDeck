use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

pub const HELPER_SOCKET_PATH: &str = "/run/airdeck/helper.sock";

#[derive(Debug, Error)]
pub enum SplitIpcError {
    #[error("Split-tunnel helper service is not running ({0})")]
    Unavailable(String),
    #[error("Helper returned error: {0}")]
    HelperError(String),
    #[error("Protocol error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    #[default]
    Exclude,
    Include,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BypassRule {
    pub app_id: String,
    pub display_name: String,
    pub exec_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum HelperRequest {
    Status,
    SetBypass {
        app_id: String,
        display_name: String,
        exec_names: Vec<String>,
        enabled: bool,
    },
    SetKillSwitch {
        enabled: bool,
    },
    SetSplitMode {
        mode: SplitMode,
    },
    SetVpnEndpoints {
        ips: Vec<String>,
    },
    RefreshNow,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HelperStatus {
    pub routing_active: bool,
    pub wan_interface: Option<String>,
    pub bypassed_pids: usize,
    #[serde(default)]
    pub kill_switch: bool,
    #[serde(default)]
    pub split_mode: SplitMode,
    pub rules: Vec<BypassRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HelperResponse {
    Ok { data: HelperStatus },
    Error { message: String },
}

pub async fn send_request(req: &HelperRequest) -> Result<HelperStatus, SplitIpcError> {
    let mut stream = UnixStream::connect(HELPER_SOCKET_PATH)
        .await
        .map_err(|e| SplitIpcError::Unavailable(e.to_string()))?;

    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| SplitIpcError::Unavailable(e.to_string()))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .map_err(|e| SplitIpcError::Unavailable(e.to_string()))?;

    match serde_json::from_str::<HelperResponse>(&line)? {
        HelperResponse::Ok { data } => Ok(data),
        HelperResponse::Error { message } => Err(SplitIpcError::HelperError(message)),
    }
}
