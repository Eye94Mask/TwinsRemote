use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::env;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IceServer {
    #[serde(rename = "urls")]
    pub urls: Vec<String>,

    #[serde(rename = "username", default)]
    pub username: Option<String>,

    #[serde(rename = "credential", default)]
    pub credential: Option<String>
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IceConfig {
    #[serde(rename = "iceServers")]
    pub ice_servers: Vec<IceServer>,

    #[serde(rename = "ttlSeconds", default)]
    pub ttl_seconds: Option<u64>
}

#[derive(Debug, Serialize)]
struct WebRtcConfigRequest<'a> {
    #[serde(rename = "sessionId")]
    session_id: &'a str
}

impl IceConfig {
    pub async fn fetch_from_server(session_id: &str, host_token: &str) -> Result<Self> {
        let base_url = env::var("SIGNAL_BASE_URL")
            .map_err(|e| anyhow!("SIGNAL_BASE_URL is not set: {:?}", e))?;
        validate_signal_base_url(&base_url)?;
        let base_url = base_url.trim_end_matches('/');

        if host_token.is_empty() {
            return Err(anyhow!("Host Token is empty"));
        }

        let url = format!("{}/webrtc-config", base_url);

        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .build()
            .map_err(|e| anyhow!("failed to build reqwest client: {:?}", e))?;

        let req_body = WebRtcConfigRequest { session_id };

        let resp = client
            .post(&url)
            .bearer_auth(host_token)
            .json(&req_body)
            .send()
            .await
            .map_err(|e| anyhow!("failed to fetch webrtc-config: {:?}", e))?;

        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| anyhow!("failed to read webrtc-config response body: {:?}", e))?;

        if !status.is_success() {
            return Err(anyhow!(
                "webrtc-config failed: status={} body={}",
                status,
                body
            ));
        }

        let cfg: IceConfig = serde_json::from_str(&body)
            .map_err(|e| anyhow!("invalid webrtc-config json: {:?}, body={}", e, body))?;

        if cfg.ice_servers.is_empty() {
            return Err(anyhow!("webrtc-config returned empty iceServers"));
        }

        Ok(cfg)
    }
}

// Validates the signaling base URL before sending participant credentials
// HTTPS is accepted for remote endpoints. Plain HTTP is accepted only for a
// exact local signaling endpoint (http://127.0.0.1:8080), where traffic does
// not leave the local machine. Other cleartext HTTP destinations are rejected.
pub fn validate_signal_base_url(base_url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(base_url)
        .map_err(|e| anyhow!("SIGNAL_BASE_URL is invalid: {e}"))?;

    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(anyhow!("SIGNAL_BASE_URL must not contain credentials, query, or fragment"));
    }

    if parsed.scheme() == "https" {
        return Ok(());
    }

    let is_expected_local_endpoint = parsed.scheme() == "http"
        && parsed.host_str() == Some("127.0.0.1")
        && parsed.port_or_known_default() == Some(8080)
        && parsed.path() == "/";

    if is_expected_local_endpoint {
        return Ok(());
    }

    Err(anyhow!("SIGNAL_BASE_URL must use HTTPS, except for http://127.0.0.1:8080"))
}