//! HTTPS client for the portal (contract §2.1-2.2).
use super::PortalError;
use super::types::{HeartbeatRequest, HeartbeatResponse};
use crate::config::Config;
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const USER_AGENT: &str = "styx-agent";

pub struct PortalClient {
    http: reqwest::Client,
    server: String,
    token: String,
}

impl PortalClient {
    /// `server_cert`: PEM of the pinned portal cert. When given, only that exact leaf
    /// certificate is accepted (validity dates checked, hostname not). An empty `token`
    /// sends no `Authorization` header (pre-enrollment calls).
    pub fn new(server: &str, token: &str, server_cert: Option<&Path>) -> Result<Self, PortalError> {
        let mut b = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(10));
        if let Some(path) = server_cert {
            let pem = std::fs::read(path)?;
            let tls = super::pin::pinned_client_config(&pem).map_err(PortalError::Tls)?;
            b = b.use_preconfigured_tls(tls);
        }
        Ok(Self {
            http: b.build()?,
            server: server.trim_end_matches('/').to_string(),
            token: token.to_string(),
        })
    }

    pub fn from_config(cfg: &Config) -> Result<Self, PortalError> {
        let cert = (!cfg.server_cert.is_empty())
            .then(|| Path::new(&cfg.server_cert))
            .filter(|p| p.exists());
        Self::new(&cfg.server, &cfg.agent_token, cert)
    }

    fn url(&self, path_or_url: &str) -> String {
        if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
            path_or_url.to_string()
        } else {
            format!("{}{path_or_url}", self.server)
        }
    }

    /// The bearer token only goes to the portal itself, never to another host.
    fn authed(&self, rb: reqwest::RequestBuilder, url: &str) -> reqwest::RequestBuilder {
        if self.token.is_empty() || !url.starts_with(&self.server) {
            rb
        } else {
            rb.bearer_auth(&self.token)
        }
    }

    async fn send(
        &self,
        rb: reqwest::RequestBuilder,
        url: &str,
    ) -> Result<reqwest::Response, PortalError> {
        let r = self.authed(rb, url).send().await?;
        if r.status().is_success() {
            Ok(r)
        } else {
            Err(PortalError::Status(r.status().as_u16()))
        }
    }

    pub async fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T, PortalError> {
        let url = self.url(path);
        let r = self.send(self.http.post(&url).json(body), &url).await?;
        let text = r.text().await?;
        serde_json::from_str(&text).map_err(|e| PortalError::Decode(e.to_string()))
    }

    /// POST `body` with `headers`; the response's body is not read.
    pub async fn post_bytes(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<(), PortalError> {
        let url = self.url(path);
        let rb = self.http.post(&url).body(body);
        let rb = headers.iter().fold(rb, |rb, (k, v)| rb.header(*k, *v));
        self.send(rb, &url).await.map(|_| ())
    }

    pub async fn heartbeat(
        &self,
        req: &HeartbeatRequest,
    ) -> Result<HeartbeatResponse, PortalError> {
        self.post_json("/api/agent/heartbeat", req).await
    }

    pub async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, PortalError> {
        let url = self.url(path);
        let r = self.send(self.http.get(&url), &url).await?;
        let text = r.text().await?;
        serde_json::from_str(&text).map_err(|e| PortalError::Decode(e.to_string()))
    }

    /// `(body, content-type without parameters, etag without W/ and quotes)`.
    pub async fn get_bytes(&self, path: &str) -> Result<(Vec<u8>, String, String), PortalError> {
        let url = self.url(path);
        let r = self.send(self.http.get(&url), &url).await?;
        let header = |name: &str| {
            r.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string()
        };
        let ctype = header("content-type")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let etag = header("etag").trim_start_matches("W/").replace('"', "");
        Ok((r.bytes().await?.to_vec(), ctype, etag))
    }

    /// Stream to `dest`, aborting as soon as more than `max_bytes` arrive.
    pub async fn download(
        &self,
        path_or_url: &str,
        dest: &Path,
        max_bytes: u64,
    ) -> Result<(), PortalError> {
        let url = self.url(path_or_url);
        let r = self.send(self.http.get(&url), &url).await?;
        let mut file = tokio::fs::File::create(dest).await?;
        let mut stream = r.bytes_stream();
        let mut total = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            total += chunk.len() as u64;
            if total > max_bytes {
                drop(file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err(PortalError::TooLarge);
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }

    pub async fn deregister(&self) -> Result<(), PortalError> {
        let url = self.url("/api/agent/deregister");
        self.send(self.http.post(&url).json(&serde_json::json!({})), &url)
            .await?;
        Ok(())
    }
}
