//! Compiled-rule filtering and reverse-DNS bundle identifier inference.

use std::ffi::OsStr;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use crate::rules::Filter;

const DOMAIN_EXTENSIONS: &[&str] = &[
    ".plist",
    ".savedstate",
    ".xpc",
    ".app",
    ".kext",
    ".prefpane",
    ".dylib",
];

const DOMAIN_PREFIXES: &[&str] = &["com.", "org.", "io.", "net.", "cn.", "dev.", "me.", "app."];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeKind {
    File,
    Folder,
    Package,
}

pub(super) fn node_kind(path: &Path, metadata: &Metadata) -> NodeKind {
    if !metadata.is_dir() {
        return NodeKind::File;
    }
    match path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("app" | "kext" | "prefpane" | "xpc" | "bundle" | "plugin" | "docset") => {
            NodeKind::Package
        }
        _ => NodeKind::Folder,
    }
}

pub(super) fn type_matches(filter: &Filter, kind: NodeKind) -> bool {
    match filter.r#type.as_deref() {
        Some("file") => kind == NodeKind::File,
        Some("folder") => kind == NodeKind::Folder,
        Some("package") => kind == NodeKind::Package,
        _ => true,
    }
}

pub(super) fn name_matches(filter: &Filter, name: &str) -> bool {
    filter.name.as_ref().is_none_or(|want| name == want)
        && filter
            .name_prefix
            .as_ref()
            .is_none_or(|prefix| name.starts_with(prefix.as_str()))
        && filter
            .name_suffix
            .as_ref()
            .is_none_or(|suffix| name.ends_with(suffix.as_str()))
}

pub(super) fn glob_match_any(patterns: &[String], value: &str) -> bool {
    patterns.iter().any(|pattern| {
        pattern
            .strip_suffix('*')
            .map_or(pattern == value, |prefix| value.starts_with(prefix))
    })
}

pub(super) fn ancestor_at_depth(path: &Path, depth: usize) -> PathBuf {
    path.components()
        .take(depth)
        .fold(PathBuf::from("/"), |path, component| {
            path.join(component.as_os_str())
        })
}

pub(super) fn infer_domain(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let has_prefix = DOMAIN_PREFIXES.iter().any(|prefix| {
        bytes
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    });
    if !has_prefix {
        return None;
    }
    let extension_len = DOMAIN_EXTENSIONS
        .iter()
        .find(|extension| {
            bytes.len() >= extension.len()
                && bytes[bytes.len() - extension.len()..].eq_ignore_ascii_case(extension.as_bytes())
        })
        .map_or(0, |extension| extension.len());
    // Pure ASCII suffixes always align on a UTF-8 character boundary.
    Some(name[..name.len() - extension_len].to_owned())
}

pub(crate) fn infer_domain_from_path(path: &Path) -> Option<String> {
    infer_domain(&path.file_name()?.to_string_lossy())
}
