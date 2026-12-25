//! Subprocess execution helpers that attach localized context on failure.

use std::process::{Command, Output};

use crate::{CoreError, Result};

/// Runs `command`, captures its output, and fails if it cannot spawn or exits non-zero.
///
/// # Errors
///
/// Returns [`CoreError::Io`] if spawning fails or [`CoreError::CommandFailed`] if `command` exits
/// with a non-zero status.
pub fn output(command: &mut Command, description: &str) -> Result<Output> {
    let output = command
        .output()
        .map_err(|error| CoreError::io(format!("运行 {description}"), error))?;
    if !output.status.success() {
        return Err(CoreError::CommandFailed {
            description: description.to_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    Ok(output)
}

/// Runs `command` and discards its output when it succeeds.
///
/// # Errors
///
/// Returns [`CoreError::Io`] if spawning fails or [`CoreError::CommandFailed`] if `command` exits
/// with a non-zero status.
pub fn run(command: &mut Command, description: &str) -> Result<()> {
    output(command, description).map(|_| ())
}
