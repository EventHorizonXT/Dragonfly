//! Concurrent aggregate search scheduler with per-site timeout circuit breaker
//! and streaming `tokio::sync::mpsc` delivery.

use std::sync::Arc;
use std::time::{Duration, Instant};

use core_model::{SearchEvent, SiteConfig};
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;
use tracing::{debug, warn};

use crate::SpiderEngine;

/// Configuration for `AggregateSearcher`.
#[derive(Debug, Clone)]
pub struct AggregateSearchConfig {
    /// Per-site execution timeout before circuit-breaking that site (spec default: 5s).
    pub site_timeout: Duration,
    /// Maximum number of concurrent in-flight site search requests.
    pub max_concurrency: usize,
    /// Bounded `mpsc` buffer capacity for streaming events.
    pub channel_buffer: usize,
}

impl Default for AggregateSearchConfig {
    fn default() -> Self {
        Self {
            site_timeout: Duration::from_secs(5),
            max_concurrency: 16,
            channel_buffer: 64,
        }
    }
}

/// Pair of site metadata and its bound `SpiderEngine` implementation.
#[derive(Clone)]
pub struct SearchTarget {
    pub site: SiteConfig,
    pub engine: Arc<dyn SpiderEngine>,
}

/// Dispatches a search keyword across all searchable sites concurrently,
/// streaming incremental results via `mpsc` and isolating slow/failing sites.
#[derive(Clone)]
pub struct AggregateSearcher {
    targets: Vec<SearchTarget>,
    config: AggregateSearchConfig,
}

impl AggregateSearcher {
    pub fn new(targets: Vec<SearchTarget>, config: AggregateSearchConfig) -> Self {
        Self { targets, config }
    }

    /// Starts an asynchronous aggregate search and returns an `mpsc::Receiver<SearchEvent>`.
    ///
    /// - Only sites with `site.searchable == true` are queried.
    /// - Fast sites stream results immediately without waiting for slower sites.
    /// - Any site exceeding `config.site_timeout` is aborted and reported via `SearchEvent::SiteTimeout`.
    /// - A final `SearchEvent::Completed` summary event is sent once all tasks settle.
    pub fn search_stream(
        &self,
        keyword: impl Into<String>,
        page: u32,
    ) -> mpsc::Receiver<SearchEvent> {
        let keyword = keyword.into();
        let buffer = self.config.channel_buffer.max(1);
        let (tx, rx) = mpsc::channel(buffer);

        let mut searchable: Vec<SearchTarget> = self
            .targets
            .iter()
            .filter(|t| t.site.searchable)
            .cloned()
            .collect();
        searchable.sort_by_key(|a| std::cmp::Reverse(a.site.weight));

        let timeout = self.config.site_timeout;
        let concurrency = self.config.max_concurrency.max(1);

        tokio::spawn(async move {
            let total_sites = searchable.len();
            if total_sites == 0 {
                let _ = tx
                    .send(SearchEvent::Completed {
                        total_sites: 0,
                        succeeded_sites: 0,
                        timed_out_sites: 0,
                        failed_sites: 0,
                    })
                    .await;
                return;
            }

            let semaphore = Arc::new(Semaphore::new(concurrency));
            let keyword = Arc::new(keyword);
            let mut join_set = JoinSet::new();

            for target in searchable {
                let sem = Arc::clone(&semaphore);
                let kw = Arc::clone(&keyword);
                let tx_clone = tx.clone();

                join_set.spawn(async move {
                    let Ok(_permit) = sem.acquire_owned().await else {
                        return SiteOutcome::Failed;
                    };

                    let site_key = target.site.key.clone();
                    let site_name = target.site.name.clone();
                    let started = Instant::now();

                    let event_and_outcome = match tokio::time::timeout(
                        timeout,
                        target.engine.search(&kw, page),
                    )
                    .await
                    {
                        Ok(Ok(items)) => {
                            let elapsed_ms = started.elapsed().as_millis() as u64;
                            debug!(
                                target: "core_spider",
                                site = %site_key,
                                count = items.len(),
                                elapsed_ms,
                                "Aggregate search site succeeded"
                            );
                            (
                                SearchEvent::SiteResults {
                                    site_key,
                                    site_name,
                                    items,
                                    elapsed_ms,
                                },
                                SiteOutcome::Succeeded,
                            )
                        }
                        Ok(Err(err)) => {
                            warn!(
                                target: "core_spider",
                                site = %site_key,
                                error = %err,
                                "Aggregate search site failed"
                            );
                            (
                                SearchEvent::SiteError {
                                    site_key,
                                    site_name,
                                    error: err.to_string(),
                                },
                                SiteOutcome::Failed,
                            )
                        }
                        Err(_) => {
                            let timeout_ms = timeout.as_millis() as u64;
                            warn!(
                                target: "core_spider",
                                site = %site_key,
                                timeout_ms,
                                "Aggregate search site timed out (circuit broken)"
                            );
                            (
                                SearchEvent::SiteTimeout {
                                    site_key,
                                    site_name,
                                    timeout_ms,
                                },
                                SiteOutcome::TimedOut,
                            )
                        }
                    };

                    let _ = tx_clone.send(event_and_outcome.0).await;
                    event_and_outcome.1
                });
            }

            let mut succeeded_sites = 0usize;
            let mut timed_out_sites = 0usize;
            let mut failed_sites = 0usize;

            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok(SiteOutcome::Succeeded) => succeeded_sites += 1,
                    Ok(SiteOutcome::TimedOut) => timed_out_sites += 1,
                    Ok(SiteOutcome::Failed) | Err(_) => failed_sites += 1,
                }
            }

            let _ = tx
                .send(SearchEvent::Completed {
                    total_sites,
                    succeeded_sites,
                    timed_out_sites,
                    failed_sites,
                })
                .await;
        });

        rx
    }
}

enum SiteOutcome {
    Succeeded,
    TimedOut,
    Failed,
}
