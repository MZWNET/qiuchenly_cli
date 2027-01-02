//! Built-in, local, and cloud-synced Hayaku uninstall rule documents.

pub(crate) mod source;

use std::path::PathBuf;
use std::{fs, io};

use qiuchenly_core::config;
use qiuchenly_store::client::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use self::source::SourceRule;
use crate::error::{Result, UninstallError};

const RULES_FILE: &str = "uninstall-rules.json";
const MAX_SUBSCRIPTIONS: usize = 50;

// Mirrors desktop 1.4.11 uninstall-rules/hayaku.json; server collections may override it with
// either compiled rules or version/rules source DSL documents.
const DEFAULT_RULES: &str = include_str!("hayaku.json");

/// Summary of the active uninstall rules document.
#[derive(Debug, Clone)]
pub struct RulesSummary {
    /// Origin label recorded for the active rules document (for example, `"builtin"`, `"server"`,
    /// or `"local"`).
    pub source_label: String,
    /// Document version string from `version`.
    pub version: String,
    /// Number of compiled Hayaku path rules in the document.
    pub compiled_count: usize,
    /// Number of source DSL rules in the document.
    pub source_count: usize,
    /// Number of global skip paths declared under `protection.skipPaths`.
    pub skip_path_count: usize,
    /// Number of vendor official uninstaller declarations.
    pub official_uninstaller_count: usize,
    /// Preview entries drawn from the front of the document's rule list.
    pub preview: Vec<RuleSummaryEntry>,
    /// Total number of rules in the document.
    pub total_rules: usize,
}

/// Compact preview entry for a compiled or source DSL rule.
#[derive(Debug, Clone)]
pub enum RuleSummaryEntry {
    /// Compiled Hayaku directory-walk rule.
    Compiled {
        /// Root path scanned by the rule.
        path: String,
        /// Maximum traversal depth for the rule.
        deep: i64,
        /// Number of filters attached to the rule.
        filter_count: usize,
    },
    /// Source DSL rule.
    Source {
        /// Rule category string (such as `"cache"` or `"protect"`).
        kind: &'static str,
        /// Human-readable rule title.
        title: String,
        /// Optional official uninstaller name declared by the rule.
        uninstaller: Option<String>,
        /// Number of item entries inside the rule.
        item_count: usize,
    },
}

/// Outcome returned by [`sync`].
#[derive(Debug, Clone)]
pub enum RulesSyncOutcome {
    /// Composed rules were validated and written to `path`.
    Saved {
        /// Destination path where `uninstall-rules.json` was written.
        path: PathBuf,
        /// Version string of the saved document.
        version: String,
    },
    /// No subscribed rule collections exist on the server; local rules were kept.
    NoSubscribedRuleset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RuleDoc {
    #[serde(
        default,
        rename = "schemaVersion",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) schema_version: Option<i64>,
    pub(crate) version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) origin: Option<String>,
    #[serde(default)]
    pub(crate) rules: Vec<RuleEntry>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(crate) domains: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Protection::is_empty")]
    pub(crate) protection: Protection,
    #[serde(
        default,
        rename = "officialUninstallers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) official_uninstallers: Vec<OfficialUninstaller>,
}

// Compiled and source DSL rules share the `rules` array and are distinguished by field shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum RuleEntry {
    Compiled(Rule),
    Source(Box<SourceRule>),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct Protection {
    #[serde(default, rename = "skipPaths")]
    pub(crate) skip_paths: Vec<String>,
    #[serde(default, rename = "dataProtectedBundles")]
    pub(crate) data_protected_bundles: Vec<String>,
    #[serde(default, rename = "commonWords")]
    pub(crate) common_words: Vec<String>,
    #[serde(default, rename = "skipExtensions")]
    pub(crate) skip_extensions: Vec<Value>,
}

impl Protection {
    const fn is_empty(&self) -> bool {
        self.skip_paths.is_empty()
            && self.data_protected_bundles.is_empty()
            && self.common_words.is_empty()
            && self.skip_extensions.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OfficialUninstaller {
    pub(crate) vendor: String,
    #[serde(default, rename = "bundlePrefixes")]
    pub(crate) bundle_prefixes: Vec<String>,
    #[serde(default, rename = "nameFragments")]
    pub(crate) name_fragments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Rule {
    pub(crate) path: String,
    #[serde(default = "default_rule_deep")]
    pub(crate) deep: i64,
    #[serde(default)]
    pub(crate) filters: Vec<Filter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Filter {
    #[serde(default = "default_filter_deep")]
    pub(crate) deep: i64,
    #[serde(default)]
    pub(crate) r#type: Option<String>,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default, rename = "namePrefix")]
    pub(crate) name_prefix: Option<String>,
    #[serde(default, rename = "nameSuffix")]
    pub(crate) name_suffix: Option<String>,
    #[serde(default)]
    pub(crate) group: Option<String>,
    #[serde(default)]
    pub(crate) domain: Option<String>,
    #[serde(default)]
    pub(crate) separate: Option<bool>,
    #[serde(default, rename = "goDeeper")]
    pub(crate) go_deeper: Option<bool>,
    #[serde(default, rename = "isSystem")]
    pub(crate) is_system: Option<bool>,
    #[serde(default, rename = "hideInRemains")]
    pub(crate) hide_in_remains: Option<bool>,
}

const fn default_rule_deep() -> i64 {
    1
}

const fn default_filter_deep() -> i64 {
    -1
}

fn rules_path() -> Result<PathBuf> {
    Ok(config::config_dir()?.join(RULES_FILE))
}

pub(crate) fn load_rules() -> Result<RuleDoc> {
    let path = rules_path()?;
    let doc: RuleDoc = match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|source| UninstallError::ParseRulesFile { path, source })?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut doc: RuleDoc = serde_json::from_str(DEFAULT_RULES)?;
            doc.origin = Some("builtin".to_owned());
            doc
        }
        Err(error) => {
            return Err(UninstallError::io(
                format!("读取 {} 失败", path.display()),
                error,
            ));
        }
    };
    doc.validate()?;
    Ok(doc)
}

impl RuleDoc {
    pub(crate) fn validate(&self) -> Result<()> {
        for entry in &self.rules {
            if let RuleEntry::Source(rule) = entry {
                rule.validate().map_err(|err| {
                    err.with_rule_context(format!("规则「{}」未通过校验", rule.title))
                })?;
            }
        }
        Ok(())
    }
}

pub(crate) fn expand_path(path: &str) -> PathBuf {
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        return home.join(rest);
    }
    PathBuf::from(path)
}

fn save_document(mut value: Value, origin: &str) -> Result<PathBuf> {
    let path = rules_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            UninstallError::io(format!("创建 {} 失败", parent.display()), error)
        })?;
    }
    if let Some(obj) = value.as_object_mut() {
        obj.insert("origin".to_owned(), serde_json::json!(origin));
    }
    fs::write(&path, serde_json::to_string_pretty(&value)?)
        .map_err(|error| UninstallError::io(format!("写入 {} 失败", path.display()), error))?;
    Ok(path)
}

fn summarize_doc(doc: &RuleDoc, preview_limit: usize) -> RulesSummary {
    let compiled_count = doc
        .rules
        .iter()
        .filter(|rule| matches!(rule, RuleEntry::Compiled(_)))
        .count();
    let source_count = doc.rules.len() - compiled_count;
    let preview = doc
        .rules
        .iter()
        .take(preview_limit)
        .map(|rule| match rule {
            RuleEntry::Compiled(rule) => RuleSummaryEntry::Compiled {
                path: rule.path.clone(),
                deep: rule.deep,
                filter_count: rule.filters.len(),
            },
            RuleEntry::Source(rule) => RuleSummaryEntry::Source {
                kind: rule.kind_str(),
                title: rule.title.clone(),
                uninstaller: rule
                    .uninstaller
                    .as_ref()
                    .map(|uninstaller| uninstaller.name.clone()),
                item_count: rule.items.len(),
            },
        })
        .collect();
    RulesSummary {
        source_label: doc.origin.clone().unwrap_or_else(|| "local".to_owned()),
        version: doc.version.clone(),
        compiled_count,
        source_count,
        skip_path_count: doc.protection.skip_paths.len(),
        official_uninstaller_count: doc.official_uninstallers.len(),
        preview,
        total_rules: doc.rules.len(),
    }
}

/// Fetches subscribed rule collections from the store and saves the composed document locally.
///
/// # Errors
///
/// Returns an error if authentication fails, the subscription count exceeds 50, the store request
/// fails, the composed document cannot be parsed or validated, or writing the local file fails.
pub async fn sync() -> Result<RulesSyncOutcome> {
    let client = Client::authenticated()?;
    let subs = client.uninstall_rule_subscriptions().await?;
    if subs.is_empty() {
        return Ok(RulesSyncOutcome::NoSubscribedRuleset);
    }
    if subs.len() > MAX_SUBSCRIPTIONS {
        return Err(UninstallError::TooManySubscriptions { count: subs.len() });
    }
    let ids: Vec<String> = subs
        .iter()
        .filter_map(|sub| sub.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let document = client.compose_uninstall_rules(&ids).await?;
    let value: Value = serde_json::from_str(&document)
        .map_err(|source| UninstallError::ParseComposedRules { source })?;
    let doc = RuleDoc::deserialize(&value)
        .map_err(|source| UninstallError::ParseComposedRules { source })?;
    doc.validate()
        .map_err(|err| err.with_rule_context("合成的规则文档未通过校验"))?;
    let path = save_document(value, "server")?;
    Ok(RulesSyncOutcome::Saved {
        path,
        version: doc.version,
    })
}

/// Inspects the active uninstall rules document and returns a summary with up to `preview_limit`
/// entries.
///
/// # Errors
///
/// Returns an error if loading or validating the active rules fails.
pub fn inspect(preview_limit: usize) -> Result<RulesSummary> {
    let doc = load_rules()?;
    Ok(summarize_doc(&doc, preview_limit))
}

/// Overwrites the local uninstall rules file with the built-in Hayaku rules document.
///
/// # Errors
///
/// Returns an error if the built-in document fails to parse or serialize, or if writing the local
/// file fails.
pub fn reset() -> Result<()> {
    let doc: RuleDoc = serde_json::from_str(DEFAULT_RULES)?;
    save_document(serde_json::to_value(&doc)?, "builtin")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_deep_defaults_to_rule_one_filter_minus_one() {
        let doc: RuleDoc = serde_json::from_str(
            r#"{
                "schemaVersion": 1,
                "version": "test",
                "rules": [
                    {
                        "path": "/Applications",
                        "filters": [
                            { "nameSuffix": ".app" }
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        let RuleEntry::Compiled(rule) = &doc.rules[0] else {
            panic!("应解析为编译规则");
        };
        assert_eq!(rule.deep, 1);
        assert_eq!(rule.filters[0].deep, -1);
    }

    #[test]
    fn official_uninstaller_reason_is_optional() {
        let doc: RuleDoc = serde_json::from_str(
            r#"{
                "schemaVersion": 1,
                "version": "test",
                "officialUninstallers": [
                    {
                        "vendor": "ESET",
                        "bundlePrefixes": ["com.eset."]
                    }
                ]
            }"#,
        )
        .unwrap();
        assert!(doc.official_uninstallers[0].reason.is_none());
    }

    #[test]
    fn source_only_document_parses_and_round_trips() {
        let doc: RuleDoc = serde_json::from_str(
            r#"{
                "version": "2026.11.16",
                "rules": [
                    {
                        "type": "cache",
                        "title": "Tool 缓存",
                        "app": { "bundleId": "com.example.Tool" },
                        "items": [
                            { "path": "~/Library/Caches/{bundleId}", "what": "缓存目录" }
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(doc.schema_version, None);
        assert_eq!(doc.rules.len(), 1);
        assert!(matches!(doc.rules[0], RuleEntry::Source(_)));
        doc.validate().unwrap();
        let out = serde_json::to_value(&doc).unwrap();
        let obj = out.as_object().unwrap();
        assert!(!obj.contains_key("schemaVersion"));
        assert!(!obj.contains_key("domains"));
        assert!(!obj.contains_key("protection"));
        assert!(!obj.contains_key("officialUninstallers"));
        let reparsed: RuleDoc = serde_json::from_value(out).unwrap();
        assert!(matches!(reparsed.rules[0], RuleEntry::Source(_)));
    }

    #[test]
    fn builtin_hayaku_rules_still_parse() {
        let doc: RuleDoc = serde_json::from_str(DEFAULT_RULES).unwrap();
        assert_eq!(doc.schema_version, Some(1));
        assert!(!doc.rules.is_empty());
        assert!(
            doc.rules
                .iter()
                .all(|rule| matches!(rule, RuleEntry::Compiled(_)))
        );
        doc.validate().unwrap();
        let out = serde_json::to_value(&doc).unwrap();
        assert_eq!(out["schemaVersion"], 1);
    }

    #[test]
    fn expand_path_keeps_tilde_prefix_without_slash_literal() {
        assert_eq!(expand_path("~foo"), PathBuf::from("~foo"));
    }

    #[test]
    fn summarizes_compiled_and_source_rules_with_limit() {
        let doc: RuleDoc = serde_json::from_str(
            r#"{
                "version": "2026.11.16",
                "origin": "server",
                "protection": { "skipPaths": ["/System"] },
                "officialUninstallers": [{ "vendor": "Vendor", "bundlePrefixes": ["com.v."] }],
                "rules": [
                    { "path": "~/Library/Caches", "deep": 2, "filters": [{ "name": "a" }] },
                    {
                        "type": "app",
                        "title": "Tool",
                        "app": { "bundleId": "com.example.Tool" },
                        "uninstaller": { "name": "Tool Uninstaller", "what": "run first" },
                        "items": [{ "path": "/Applications/Tool.app", "what": "bundle" }]
                    }
                ]
            }"#,
        )
        .unwrap();
        let summary = summarize_doc(&doc, 1);
        assert_eq!(summary.source_label, "server");
        assert_eq!(summary.version, "2026.11.16");
        assert_eq!(summary.compiled_count, 1);
        assert_eq!(summary.source_count, 1);
        assert_eq!(summary.skip_path_count, 1);
        assert_eq!(summary.official_uninstaller_count, 1);
        assert_eq!(summary.total_rules, 2);
        assert_eq!(summary.preview.len(), 1);
        assert!(matches!(
            &summary.preview[0],
            RuleSummaryEntry::Compiled {
                path,
                deep: 2,
                filter_count: 1
            } if path == "~/Library/Caches"
        ));

        let full = summarize_doc(&doc, 5);
        assert_eq!(full.preview.len(), 2);
        assert!(matches!(
            &full.preview[1],
            RuleSummaryEntry::Source {
                kind: "app",
                title,
                uninstaller: Some(uninstaller),
                item_count: 1
            } if title == "Tool" && uninstaller == "Tool Uninstaller"
        ));
    }
}
