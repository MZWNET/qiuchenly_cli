//! Adobe Creative Cloud product catalog client.

mod model;
mod resolve;

use reqwest::Url;
use tokio::process::Command;

use self::model::CatalogResponse;
use crate::model::{Application, Product};
use crate::{AdobeError, Result, application};

const CATALOG_URL: &str =
    "https://prod-rel-ffc-ccm.oobesaas.adobe.com/adobe-ffc-external/core/v6/products/all";
const APPLICATION_URL: &str = "https://cdn-ffc.oobesaas.adobe.com/core/v3/applications";
const API_KEY: &str = "qiolito74e5uKpdpfjtJyu7bXXWEJdO2d";
const APP_ID: &str = "accc-apps-panel-desktop";
const USER_AGENT: &str = "Adobe Application Manager 2.0";
const PLATFORMS: &str = "macarm64,macuniversal,osx10-64,osx10";

pub(crate) fn download_headers() -> Vec<(String, String)> {
    vec![
        ("X-Adobe-App-Id".to_owned(), APP_ID.to_owned()),
        ("X-Api-Key".to_owned(), API_KEY.to_owned()),
        ("User-Agent".to_owned(), "Creative Cloud".to_owned()),
    ]
}

async fn get_body(
    url: &str,
    query: Option<&[(&str, &str)]>,
    build_guid: Option<&str>,
) -> Result<String> {
    let mut parsed = Url::parse(url).map_err(|error| AdobeError::InvalidUrl {
        url: url.to_owned(),
        reason: error.to_string(),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AdobeError::InvalidUrl {
            url: url.to_owned(),
            reason: format!("仅支持 http 或 https 协议: {}", parsed.scheme()),
        });
    }
    if let Some(query) = query {
        let mut pairs = parsed.query_pairs_mut();
        for (key, value) in query {
            pairs.append_pair(key, value);
        }
    }
    let mut command = Command::new("curl");
    command
        .args([
            "--silent",
            "--show-error",
            "--fail",
            "--compressed",
            "--location",
            "--max-time",
            "300",
        ])
        .arg("--header")
        .arg(format!("X-Adobe-App-Id: {APP_ID}"))
        .arg("--header")
        .arg(format!("X-Api-Key: {API_KEY}"))
        .arg("--header")
        .arg(format!("User-Agent: {USER_AGENT}"));
    if let Some(build_guid) = build_guid {
        if build_guid
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            return Err(AdobeError::InvalidData(
                "Adobe buildGuid 包含无效控制字符".to_owned(),
            ));
        }
        command
            .arg("--header")
            .arg(format!("x-adobe-build-guid: {build_guid}"));
    }
    let output = command
        .arg("--")
        .arg(parsed.as_str())
        .output()
        .await
        .map_err(|error| AdobeError::io("运行 curl 失败", error))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(AdobeError::HttpFailed {
            url: url.to_owned(),
            stderr,
        });
    }
    let body = String::from_utf8(output.stdout)
        .map_err(|error| AdobeError::utf8(format!("Adobe 响应不是有效的 UTF-8: {url}"), error))?;
    if body.trim().is_empty() {
        return Err(AdobeError::EmptyResponse {
            url: url.to_owned(),
        });
    }
    Ok(body)
}

pub(crate) async fn resolve_products(
    app: &str,
    version: Option<&str>,
    beta: bool,
) -> Result<Option<Vec<Product>>> {
    let query: &[(&str, &str)] = &[
        ("channel", "ccm"),
        ("channel", "sti"),
        ("platform", PLATFORMS),
        ("_type", "json"),
        ("productType", "Desktop"),
        ("payload", "true"),
        ("filterTranslatedApps", "true"),
        ("hidpi", "true"),
    ];
    let sti_query: &[(&str, &str)] = &[
        ("channel", "sti"),
        ("platform", PLATFORMS),
        ("_type", "json"),
        ("productType", "Desktop"),
    ];
    let (body, sti_body) = tokio::join!(
        get_body(CATALOG_URL, Some(query), None),
        get_body(CATALOG_URL, Some(sti_query), None),
    );
    let mut response: CatalogResponse = serde_json::from_str(&body?)
        .map_err(|error| AdobeError::json("Adobe 产品目录 JSON 解析失败", error))?;
    let sti_response: CatalogResponse = serde_json::from_str(&sti_body?)
        .map_err(|error| AdobeError::json("Adobe STI 产品目录 JSON 解析失败", error))?;
    response.channels.channel = response
        .channels
        .channel
        .append(sti_response.channels.channel);
    resolve::resolve_response(&response, app, version, beta)
}

pub(crate) async fn fetch_application(product: &Product) -> Result<(Application, String)> {
    let query: &[(&str, &str)] = &[
        ("sapCode", product.sap_code.as_str()),
        ("baseVersion", product.base_version.as_str()),
        ("platform", product.platform.as_str()),
    ];
    let raw = get_body(APPLICATION_URL, Some(query), Some(&product.build_guid))
        .await
        .map_err(|error| {
            error.context(format!("获取 {} application.json 失败", product.sap_code))
        })?;
    let application = application::parse_application(&raw, product).map_err(|error| {
        error.context(format!("解析 {} application.json 失败", product.sap_code))
    })?;
    Ok((application, raw))
}

pub(crate) async fn get_text(url: &str) -> Result<String> {
    get_body(url, None, None).await
}
