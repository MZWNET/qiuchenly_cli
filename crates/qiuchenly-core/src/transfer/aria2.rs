//! File downloading backed by the `aria2c` command-line client.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use reqwest::Url;
use tempfile::NamedTempFile;
use tokio::process::Command;

use crate::{CoreError, Result};

/// Wrapper around an `aria2c` executable path.
#[derive(Debug)]
pub struct Downloader {
    program: PathBuf,
}

fn download_name(url: &Url, file_name: Option<&str>) -> Result<String> {
    let name = if let Some(name) = file_name {
        name.to_owned()
    } else {
        let encoded = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .unwrap_or_default();
        percent_encoding::percent_decode_str(encoded)
            .decode_utf8()?
            .into_owned()
    };
    let path = Path::new(&name);
    let mut components = path.components();
    if name.bytes().any(|b| b == b'\n' || b == b'\r' || b == 0)
        || !matches!(components.next(), Some(Component::Normal(part)) if part == name.as_str())
        || components.next().is_some()
    {
        return Err(CoreError::InvalidDownloadFileName { name });
    }

    Ok(name)
}

fn validate_request(
    url: &str,
    file_name: Option<&str>,
    headers: &[(String, String)],
) -> Result<(String, String)> {
    let parsed = Url::parse(url).map_err(|error| CoreError::InvalidDownloadUrl {
        url: url.to_owned(),
        reason: error.to_string(),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(CoreError::InvalidDownloadUrl {
            url: url.to_owned(),
            reason: format!("仅支持 http 或 https 协议: {}", parsed.scheme()),
        });
    }
    let name = download_name(&parsed, file_name)?;
    for (header, value) in headers {
        if header.is_empty()
            || header.bytes().any(|b| b <= b' ' || b == b':' || b == 0x7f)
            || value.bytes().any(|b| b == b'\n' || b == b'\r' || b == 0)
        {
            return Err(CoreError::InvalidDownloadHeader {
                header: header.clone(),
            });
        }
    }

    Ok((parsed.as_str().to_owned(), name))
}

fn format_input_file(canonical_url: &str, name: &str, headers: &[(String, String)]) -> String {
    let mut content = format!("{canonical_url}\n  out={name}\n");
    for (header, value) in headers {
        writeln!(content, "  header={header}: {value}").expect("writing to a String cannot fail");
    }
    content
}

impl Downloader {
    /// Creates a downloader that invokes `program`.
    #[must_use]
    pub const fn new(program: PathBuf) -> Self {
        Self { program }
    }

    /// Downloads `url` into `dest_dir` with an optional output `file_name`.
    ///
    /// # Errors
    ///
    /// Returns an error if `url` is invalid, the resolved file name fails validation, spawning
    /// `aria2c` fails, or `aria2c` exits with a non-zero status.
    pub async fn download(
        &self,
        url: &str,
        dest_dir: &Path,
        file_name: Option<&str>,
    ) -> Result<PathBuf> {
        self.download_with_headers(url, dest_dir, file_name, &[])
            .await
    }

    /// Downloads `url` into `dest_dir` with custom HTTP `headers`.
    ///
    /// # Errors
    ///
    /// Returns an error if `url` is invalid, the resolved file name or any header fails
    /// validation, spawning `aria2c` fails, or `aria2c` exits with a non-zero status.
    pub async fn download_with_headers(
        &self,
        url: &str,
        dest_dir: &Path,
        file_name: Option<&str>,
        headers: &[(String, String)],
    ) -> Result<PathBuf> {
        let (canonical_url, name) = validate_request(url, file_name, headers)?;
        let input_content = format_input_file(&canonical_url, &name, headers);
        // Write URL and headers to a mode 0600 input file so they stay out of process argv.
        let mut input_file =
            NamedTempFile::new().map_err(|error| CoreError::io("创建 aria2c 输入文件", error))?;
        input_file
            .write_all(input_content.as_bytes())
            .map_err(|error| CoreError::io("写入 aria2c 输入文件", error))?;
        input_file
            .flush()
            .map_err(|error| CoreError::io("刷新 aria2c 输入文件", error))?;
        let mut command = Command::new(&self.program);
        command.args([
            "--continue=true",
            "--file-allocation=none",
            "--console-log-level=warn",
            "--summary-interval=0",
            "--max-connection-per-server=8",
            "--split=8",
            "--min-split-size=1M",
            "--auto-file-renaming=false",
        ]);
        let mut dir_arg = OsString::from("--dir=");
        dir_arg.push(dest_dir);
        let mut input_arg = OsString::from("--input-file=");
        input_arg.push(input_file.path());
        let status = command
            .arg(dir_arg)
            .arg(input_arg)
            .status()
            .await
            .map_err(|error| CoreError::io(format!("运行 {}", self.program.display()), error))?;
        drop(input_file);
        if !status.success() {
            return Err(CoreError::Aria2Exit {
                code: status.code(),
            });
        }

        Ok(dest_dir.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_url_filename_and_rejects_traversal() {
        let url = Url::parse("https://example.com/My%20App.zip?token=abc").unwrap();
        assert_eq!(download_name(&url, None).unwrap(), "My App.zip");
        for url in [
            "https://example.com/%2e%2e%2fapp.zip",
            "https://example.com/%2Ftmp%2Fapp.zip",
            "https://example.com/bad%0adir=tmp.zip",
        ] {
            download_name(&Url::parse(url).unwrap(), None).unwrap_err();
        }
        download_name(&url, Some("../app.zip")).unwrap_err();
        download_name(&url, Some("bad\ndir=/tmp")).unwrap_err();
    }

    #[test]
    fn rejects_non_http_urls_and_invalid_headers() {
        assert_eq!(
            validate_request(
                "https://example.com/app.zip",
                None,
                &[("X-Test".to_owned(), "ok".to_owned())],
            )
            .unwrap(),
            (
                "https://example.com/app.zip".to_owned(),
                "app.zip".to_owned()
            )
        );
        validate_request("file:///etc/passwd", None, &[]).unwrap_err();
        validate_request(
            "https://example.com/app.zip",
            None,
            &[("Bad:Name".to_owned(), "v".to_owned())],
        )
        .unwrap_err();
        validate_request(
            "https://example.com/app.zip",
            None,
            &[("X-Test".to_owned(), "bad\r\nHeader: x".to_owned())],
        )
        .unwrap_err();
    }

    #[test]
    fn formats_aria2_input_file() {
        let content = format_input_file(
            "https://example.com/My%20App.zip?token=secret",
            "My App.zip",
            &[
                ("X-Api-Key".to_owned(), "key".to_owned()),
                ("User-Agent".to_owned(), "Creative Cloud".to_owned()),
            ],
        );
        assert_eq!(
            content,
            "https://example.com/My%20App.zip?token=secret\n  out=My App.zip\n  header=X-Api-Key: key\n  header=User-Agent: Creative Cloud\n"
        );
    }
}
