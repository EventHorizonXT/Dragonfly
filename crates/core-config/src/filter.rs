//! Built-in spam/gambling/test keyword filtering and user site-rule application.

use std::collections::HashMap;

use core_model::{AppError, SiteConfig, SiteRule};
use regex::Regex;

/// Default keyword pattern filtering obvious gambling/spam/test sites.
pub const DEFAULT_SPAM_KEYWORDS_PATTERN: &str = r"(?i)(澳门新葡京|新葡京|葡京|威尼斯人|太阳城|博彩|赌博|彩票|棋牌|时时彩|六合彩|ag真人|永利皇宫|金沙娱乐|测试源|test_site|demo_site)";

/// Controls how sites are filtered when parsing a subscription repository.
#[derive(Debug, Clone)]
pub struct ConfigFilterOptions {
    /// Enable built-in gambling/spam/test keyword regex filter (on by default).
    pub enable_builtin_filter: bool,
    /// Additional user-supplied regex patterns to block.
    pub extra_block_patterns: Vec<String>,
    /// Regex patterns that explicitly whitelist matching sites.
    pub allow_patterns: Vec<String>,
}

impl Default for ConfigFilterOptions {
    fn default() -> Self {
        Self {
            enable_builtin_filter: true,
            extra_block_patterns: Vec::new(),
            allow_patterns: Vec::new(),
        }
    }
}

/// Compiled site filter ready to evaluate against `SiteConfig` items.
pub struct SiteFilter {
    block_regexes: Vec<Regex>,
    allow_regexes: Vec<Regex>,
}

impl SiteFilter {
    pub fn compile(options: &ConfigFilterOptions) -> Result<Self, AppError> {
        let mut block_regexes = Vec::new();
        if options.enable_builtin_filter {
            let builtin = Regex::new(DEFAULT_SPAM_KEYWORDS_PATTERN).map_err(|e| {
                AppError::ConfigParse(format!("Invalid built-in filter regex: {e}"))
            })?;
            block_regexes.push(builtin);
        }

        for pattern in &options.extra_block_patterns {
            let re = Regex::new(pattern).map_err(|e| {
                AppError::ConfigParse(format!("Invalid block regex '{pattern}': {e}"))
            })?;
            block_regexes.push(re);
        }

        let mut allow_regexes = Vec::new();
        for pattern in &options.allow_patterns {
            let re = Regex::new(pattern).map_err(|e| {
                AppError::ConfigParse(format!("Invalid allow regex '{pattern}': {e}"))
            })?;
            allow_regexes.push(re);
        }

        Ok(Self {
            block_regexes,
            allow_regexes,
        })
    }

    /// Returns `true` if the site should be kept.
    pub fn should_keep(&self, site: &SiteConfig) -> bool {
        if self
            .allow_regexes
            .iter()
            .any(|re| re.is_match(&site.name) || re.is_match(&site.key))
        {
            return true;
        }
        !self
            .block_regexes
            .iter()
            .any(|re| re.is_match(&site.name) || re.is_match(&site.key))
    }

    /// Filters a list of sites in place while preserving original relative order.
    pub fn filter_sites(&self, sites: Vec<SiteConfig>) -> Vec<SiteConfig> {
        sites
            .into_iter()
            .filter(|site| self.should_keep(site))
            .collect()
    }
}

/// Applies persisted `SiteRule`s (hiding + custom weight overrides) and stably
/// sorts sites by `weight` descending.
pub fn apply_site_rules(sites: Vec<SiteConfig>, rules: &[SiteRule]) -> Vec<SiteConfig> {
    let rule_map: HashMap<&str, &SiteRule> = rules
        .iter()
        .map(|rule| (rule.site_key.as_str(), rule))
        .collect();

    let mut result: Vec<SiteConfig> = sites
        .into_iter()
        .filter_map(|mut site| {
            if let Some(rule) = rule_map.get(site.key.as_str()) {
                if rule.is_hidden {
                    return None;
                }
                site.weight = rule.custom_weight;
            }
            Some(site)
        })
        .collect();

    // Stable sort keeps original subscription ordering when weights are equal.
    result.sort_by_key(|site| std::cmp::Reverse(site.weight));
    result
}
