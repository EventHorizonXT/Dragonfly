//! Asynchronous HTTP fetcher for single-repo and multi-repo subscriptions.

use std::time::Duration;

use core_model::{AppError, RepoConfig, RepoIndexEntry};
use reqwest::header::{CONTENT_TYPE, USER_AGENT};
use tracing::{debug, warn};

use crate::filter::ConfigFilterOptions;
use crate::parser::{parse_subscription_bytes, ParsedPayload, ParsedSubscription};

const DEFAULT_USER_AGENT: &str = "OmniBox/0.1 (TVBox-Compatible)";

/// Fetches and parses remote TVBox / CatVod subscriptions asynchronously.
#[derive(Clone)]
pub struct ConfigFetcher {
    client: reqwest::Client,
    local_client: reqwest::Client,
}

impl ConfigFetcher {
    /// Creates a new `ConfigFetcher` with the specified request timeout.
    pub fn new(timeout: Duration) -> Result<Self, AppError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|e| AppError::Network(format!("Failed to initialize HTTP client: {e}")))?;
        let local_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(timeout)
            .user_agent(DEFAULT_USER_AGENT)
            .build()
            .map_err(|e| {
                AppError::Network(format!("Failed to initialize local HTTP client: {e}"))
            })?;
        Ok(Self {
            client,
            local_client,
        })
    }

    /// Creates a `ConfigFetcher` using a custom `reqwest::Client`.
    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            local_client: client.clone(),
            client,
        }
    }

    fn client_for(&self, url: &str) -> &reqwest::Client {
        if is_loopback_url(url) {
            &self.local_client
        } else {
            &self.client
        }
    }

    /// Fetches a subscription URL and parses it into either a single repository
    /// or a multi-repo index.
    pub async fn fetch_subscription(
        &self,
        url: &str,
        repo_name: Option<&str>,
        filter_options: &ConfigFilterOptions,
    ) -> Result<ParsedPayload, AppError> {
        debug!(target: "core_config", url = %url, "Fetching subscription config");

        let resp = self
            .client_for(url)
            .get(url)
            .header(USER_AGENT, DEFAULT_USER_AGENT)
            .send()
            .await
            .map_err(|e| {
                warn!(target: "core_config", url = %url, error = %e, "Failed to fetch subscription");
                AppError::Network(format!("Request to {url} failed: {e}"))
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AppError::Network(format!(
                "Subscription HTTP error {status} for {url}"
            )));
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        let bytes = resp.bytes().await.map_err(|e| {
            AppError::Network(format!("Failed to read subscription body from {url}: {e}"))
        })?;

        parse_subscription_bytes(
            &bytes,
            content_type.as_deref(),
            url,
            repo_name,
            filter_options,
        )
    }

    /// Fetches a concrete sub-repository selected from a multi-repo index.
    pub async fn fetch_sub_repo(
        &self,
        entry: &RepoIndexEntry,
        filter_options: &ConfigFilterOptions,
    ) -> Result<(String, RepoConfig), AppError> {
        let parsed = self
            .fetch_subscription(&entry.url, Some(&entry.name), filter_options)
            .await?;

        match parsed.subscription {
            ParsedSubscription::SingleRepo(repo) => Ok((parsed.decoded_json, repo)),
            ParsedSubscription::MultiRepo { .. } => Err(AppError::ConfigParse(format!(
                "Sub-repository '{}' ({}) resolved to a nested multi-repo index",
                entry.name, entry.url
            ))),
        }
    }
}

fn is_loopback_url(raw: &str) -> bool {
    url::Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1")
}
