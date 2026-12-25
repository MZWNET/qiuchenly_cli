//! Streaming SHA256 verification for downloaded files.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use sha2::{Digest as _, Sha256};

use crate::{CoreError, Result};

/// Computes the SHA256 digest of `path` and verifies it matches `expected` (case-insensitive).
///
/// # Errors
///
/// Returns [`CoreError::Io`] if opening or reading `path` fails, or [`CoreError::ChecksumMismatch`]
/// if the computed digest differs from `expected`.
pub fn verify_sha256(path: &Path, expected: &str, label: &str) -> Result<()> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)
        .map_err(|error| CoreError::io(format!("打开 {} 失败", path.display()), error))?;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| CoreError::io(format!("读取 {} 失败", path.display()), error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut actual = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(actual, "{byte:02x}").expect("writing hexadecimal bytes to a String cannot fail");
    }
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(CoreError::ChecksumMismatch {
            label: label.to_owned(),
            expected: expected.to_owned(),
            actual,
        });
    }

    Ok(())
}
