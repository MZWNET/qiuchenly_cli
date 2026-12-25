//! Filesystem scanning engine for compiled Hayaku rules and source DSL rules.

mod item;
mod matcher;
mod scanner;
mod source;
mod walk;

pub(crate) use self::item::{EntryKind, Identity, ScanItem};
pub(crate) use self::matcher::infer_domain_from_path;
pub(crate) use self::scanner::Scanner;
