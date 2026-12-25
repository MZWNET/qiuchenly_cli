//! Coordinated rule scanning, protection overrides, deduplication, and sizing.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, mem};

use walkdir::{DirEntry, WalkDir};

use super::item::{Identity, ScanItem};
use super::source::SkipPaths;
use super::{matcher, source, walk};
use crate::error::Result;
use crate::rules::source::{AppContext, SourceAppSelector, SourceProtection, SourceRuleType};
use crate::rules::{self, Rule, RuleDoc, RuleEntry};

pub(crate) struct Scanner {
    pub(crate) doc: RuleDoc,
    pub(crate) items: Vec<ScanItem>,
    pub(crate) protection: SourceProtection,
    skip: SkipPaths,
    target_bundle_id: Option<String>,
}

impl Scanner {
    pub(crate) fn new(doc: RuleDoc) -> Result<Self> {
        let protection = SourceProtection::compile(&doc.rules)?;
        let skip = SkipPaths::new(&protection);
        Ok(Self {
            doc,
            items: Vec::new(),
            protection,
            skip,
            target_bundle_id: None,
        })
    }

    // Scan all compiled rules and only the source rules that match the target app.
    pub(crate) fn scan_target(&mut self, context: &AppContext) {
        self.target_bundle_id.clone_from(&context.bundle_id);
        self.scan_compiled();
        for entry in &self.doc.rules {
            let RuleEntry::Source(rule) = entry else {
                continue;
            };
            if let Some(target_context) = rule.target_context(context) {
                source::scan_source_rule(rule, &target_context, &self.skip, &mut self.items);
            }
        }
    }

    // Scan compiled rules, global source rules, and source rules for declared uninstalled apps.
    pub(crate) fn scan_orphans(&mut self, installed: &[AppContext]) {
        self.scan_compiled();
        let fallback = AppContext::default();
        for entry in &self.doc.rules {
            let RuleEntry::Source(rule) = entry else {
                continue;
            };
            if matches!(rule.app, Some(SourceAppSelector::All(_))) {
                continue;
            }
            if rule.app.is_some() {
                if rule.is_installed_for_rule(installed) {
                    continue;
                }
                if let Some(context) = rule.declaration_context() {
                    source::scan_source_rule(rule, &context, &self.skip, &mut self.items);
                }
            } else if rule.kind != SourceRuleType::Protect {
                // Global rules omit a target app and naturally skip unresolved placeholders.
                source::scan_source_rule(rule, &fallback, &self.skip, &mut self.items);
            }
        }
    }

    fn scan_compiled(&mut self) {
        let skip_paths: HashSet<PathBuf> = self
            .doc
            .protection
            .skip_paths
            .iter()
            .map(|path| rules::expand_path(path))
            .collect();
        for entry in &self.doc.rules {
            let RuleEntry::Compiled(rule) = entry else {
                continue;
            };
            let root = rules::expand_path(&rule.path);
            if !fs::symlink_metadata(&root).is_ok_and(|metadata| metadata.is_dir()) {
                continue;
            }
            // The scan root itself can match at depth 0 and is exempt from skip checks.
            push_compiled_matches(rule, &root, 0, &mut self.items);
            let skip = &self.skip;
            let is_skipped = |path: &Path| skip_paths.contains(path) || skip.contains(path);
            let items = &mut self.items;
            let visit = |entry: &DirEntry| {
                push_compiled_matches(rule, entry.path(), entry.depth(), items);
                // Do not prune on match so sibling candidates remain reachable.
                false
            };
            walk::walk_tree(&root, usize::try_from(rule.deep).ok(), is_skipped, visit);
        }
    }

    pub(crate) fn post_process(&mut self, hide_system: bool) {
        if hide_system {
            self.items.retain(|item| {
                matcher::infer_domain_from_path(&item.path).is_none_or(|domain| {
                    !matcher::glob_match_any(&self.doc.protection.data_protected_bundles, &domain)
                })
            });
        }
        let mut roots: BTreeMap<String, HashSet<PathBuf>> = BTreeMap::new();
        for item in &self.items {
            if let Some(domain) = matcher::infer_domain_from_path(&item.path) {
                roots
                    .entry(domain)
                    .or_default()
                    .insert(matcher::ancestor_at_depth(&item.path, 3));
            }
        }
        for item in &mut self.items {
            if let Some(domain) = matcher::infer_domain_from_path(&item.path)
                && roots.get(&domain).is_some_and(|paths| paths.len() > 1)
            {
                item.shared_with.push(domain);
            }
        }
        self.apply_source_protection();
        self.merge_conservative();
        for item in &mut self.items {
            item.size_bytes = item_size(&item.path);
        }
    }

    // Apply protect rules last so any matching path or bundle becomes non-deletable.
    fn apply_source_protection(&mut self) {
        let target_bundle_id = self.target_bundle_id.as_deref();
        for item in &mut self.items {
            if let Some(reason) = self.protection.path_reason(&item.path) {
                item.deletable = false;
                item.reason = Some(reason.to_owned());
                continue;
            }
            let inferred = matcher::infer_domain_from_path(&item.path);
            let domain = inferred.as_deref().or(target_bundle_id);
            if let Some(reason) = domain.and_then(|domain| self.protection.bundle_reason(domain)) {
                item.deletable = false;
                item.reason = Some(reason.to_owned());
            }
        }
    }

    // Merge duplicate paths conservatively (no > ask > yes) and fold children into ancestors.
    fn merge_conservative(&mut self) {
        let mut sorted = mem::take(&mut self.items);
        sorted.sort_by(|left, right| left.path.cmp(&right.path));
        let mut merged: Vec<ScanItem> = Vec::new();
        for item in sorted {
            if let Some(last) = merged.last_mut().filter(|last| last.path == item.path) {
                merge_into(last, item);
            } else {
                merged.push(item);
            }
        }
        let mut kept: Vec<ScanItem> = Vec::new();
        for item in merged {
            match kept
                .iter()
                .rposition(|parent| item.path.starts_with(&parent.path))
            {
                Some(index) => merge_into(&mut kept[index], item),
                None => kept.push(item),
            }
        }
        self.items = kept;
    }
}

fn push_compiled_matches(rule: &Rule, path: &Path, depth: usize, out: &mut Vec<ScanItem>) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    let name = path
        .file_name()
        .map_or_default(|name| name.to_string_lossy());
    let kind = matcher::node_kind(path, &metadata);
    let mut matched = false;
    let mut domain = None;
    let mut separate = None;
    let mut is_system = None;
    for filter in &rule.filters {
        if usize::try_from(filter.deep).is_ok_and(|expected| expected != depth)
            || !matcher::type_matches(filter, kind)
            || !matcher::name_matches(filter, &name)
        {
            continue;
        }
        matched = true;
        domain = filter.domain.as_ref();
        separate = filter.separate;
        is_system = filter.is_system;
    }
    if !matched || separate == Some(false) {
        return;
    }
    let system_component = is_system.unwrap_or(false);
    out.push(ScanItem {
        path: path.to_path_buf(),
        deletable: !system_component,
        confidence: if domain.is_some() || matcher::infer_domain(&name).is_some() {
            "high"
        } else {
            "medium"
        },
        size_bytes: None,
        reason: system_component.then(|| "系统组件".to_owned()),
        shared_with: Vec::new(),
        identity: Identity::from_metadata(&metadata),
        from_source: false,
    });
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Policy {
    No,
    Ask,
    Yes,
}

fn policy_of(item: &ScanItem) -> Policy {
    if !item.deletable {
        Policy::No
    } else if item.confidence == "high" {
        Policy::Yes
    } else {
        Policy::Ask
    }
}

fn merge_into(parent: &mut ScanItem, mut item: ScanItem) {
    if policy_of(&item) < policy_of(parent) {
        parent.deletable = item.deletable;
        parent.confidence = item.confidence;
        parent.reason = item.reason.take();
    }
    if parent.reason.is_none() {
        parent.reason = item.reason;
    }
    for domain in item.shared_with {
        if !parent.shared_with.contains(&domain) {
            parent.shared_with.push(domain);
        }
    }
}

fn item_size(path: &Path) -> Option<u64> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_dir() {
        return Some(metadata.len());
    }
    WalkDir::new(path)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .try_fold(0_u64, |total, entry| {
            let entry = entry.ok()?;
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            Some(total.saturating_add(if metadata.is_dir() { 0 } else { metadata.len() }))
        })
}
