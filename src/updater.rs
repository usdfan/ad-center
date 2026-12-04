use std::cmp::Ordering;
use serde_json::{json, Value};

use crate::host;
use crate::schema;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "usdfan/ad-center";
pub const GITHUB_RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/usdfan/ad-center/releases/latest";
const ALLOWED_ASSET_PREFIX: &str = "https://github.com/usdfan/ad-center/releases/download/";

fn require_admin(input: &Value) -> Result<u64, String> {
    if input["is_admin"].as_bool() != Some(true) {
        return Err("仅管理员可执行在线更新操作".into());
    }
    Ok(input["user_id"].as_u64().unwrap_or(0))
}

pub fn normalize_version(raw: &str) -> &str {
    raw.trim().trim_start_matches(['v', 'V'])
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let pa: Vec<&str> = normalize_version(a).split(['.', '-', '+']).collect();
    let pb: Vec<&str> = normalize_version(b).split(['.', '-', '+']).collect();
    let max_len = pa.len().max(pb.len());
    for idx in 0..max_len {
        let sa = pa.get(idx).copied().unwrap_or("0");
        let sb = pb.get(idx).copied().unwrap_or("0");
        let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            _ => sa.cmp(sb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    Ordering::Equal
}

fn fetch_latest_release_json() -> Result<Value, String> {
    let resp = host::call(
        "http.safe_fetch",
        &json!({
            "url": GITHUB_RELEASES_LATEST_API,
            "method": "GET",
            "headers": {
                "User-Agent": "usdfan-pc-page-ad-center",
                "Accept": "application/vnd.github+json"
            },
            "timeout_ms": 20000
        }),
    )?;

    let status = resp["status"].as_u64().unwrap_or(0);
    let body = resp["body"].as_str().unwrap_or("");
    if status != 200 {
        return Err(format!("查询 GitHub 最新版本失败（HTTP {}）", status));
    }
    serde_json::from_str::<Value>(body).map_err(|e| format!("解析 GitHub Release 响应失败：{}", e))
}

fn extract_lsmod_asset(release: &Value) -> Option<(String, String, u64, String)> {
    let assets = release["assets"].as_array()?;
    for asset in assets {
        let name = asset["name"].as_str().unwrap_or("");
        let url = asset["browser_download_url"].as_str().unwrap_or("");
        if name.ends_with(".lsmod") && url.starts_with(ALLOWED_ASSET_PREFIX) {
            let size = asset["size"].as_u64().unwrap_or(0);
            let digest = asset["digest"].as_str().unwrap_or("").to_string();
            return Some((name.to_string(), url.to_string(), size, digest));
        }
    }
    None
}

pub fn handle_check_update(input: &Value) -> Result<Value, String> {
    let _ = require_admin(input)?;
    let release = fetch_latest_release_json()?;
    let tag_name = release["tag_name"].as_str().unwrap_or("").trim();
    if tag_name.is_empty() {
        return Err("GitHub 仓库暂无已发布的正式版本".into());
    }
    let remote_ver = normalize_version(tag_name).to_string();
    let has_update = compare_versions(CURRENT_VERSION, &remote_ver) == Ordering::Less;

    let (asset_name, download_url, asset_size, asset_digest) =
        extract_lsmod_asset(&release).unwrap_or_default();

    Ok(json!({
        "repo": GITHUB_REPO,
        "current_version": CURRENT_VERSION,
        "latest_version": remote_ver,
        "tag_name": tag_name,
        "has_update": has_update,
        "has_package": !download_url.is_empty(),
        "asset_name": asset_name,
        "asset_size": asset_size,
        "asset_digest": asset_digest,
        "download_url": download_url,
        "html_url": release["html_url"].as_str().unwrap_or("https://github.com/usdfan/ad-center/releases"),
        "published_at": release["published_at"].as_str().unwrap_or(""),
        "release_notes": release["body"].as_str().unwrap_or(""),
    }))
}

pub fn handle_fetch_update_package(input: &Value) -> Result<Value, String> {
    let admin_id = require_admin(input)?;
    let release = fetch_latest_release_json()?;
    let tag_name = release["tag_name"].as_str().unwrap_or("").trim();
    let remote_ver = normalize_version(tag_name).to_string();
    let (asset_name, download_url, _, _) = extract_lsmod_asset(&release)
        .ok_or_else(|| "最新 GitHub Release 中未找到 .lsmod 安装包资产，请稍后重试".to_string())?;

    if !download_url.starts_with(ALLOWED_ASSET_PREFIX) {
        return Err("安装包下载地址未通过安全白名单校验".into());
    }

    let resp = host::call(
        "http.safe_fetch",
        &json!({
            "url": download_url,
            "method": "GET",
            "follow_redirects": true,
            "headers": {
                "User-Agent": "usdfan-pc-page-ad-center",
                "Accept": "application/octet-stream"
            },
            "response_encoding": "base64",
            "timeout_ms": 60000,
            "max_bytes": 16_777_216_u64
        }),
    )?;

    let status = resp["status"].as_u64().unwrap_or(0);
    if status != 200 {
        return Err(format!("从 GitHub 下载安装包失败（HTTP {}）", status));
    }

    let b64 = resp["body"].as_str().unwrap_or("").trim();
    // Base64 of b"LSMOD3" (4c 53 4d 4f 44 33) starts with "TFNNT0Qz"
    if !b64.starts_with("TFNNT0Qz") {
        return Err("下载的文件不是有效的 LightSNS LSMOD3 模块包".into());
    }

    if let (Ok(prefix), Ok(clock)) = (host::db_prefix(), host::site_clock()) {
        let _ = schema::write_log(
            &prefix,
            None,
            admin_id,
            0,
            0,
            "online_update",
            "",
            "",
            &format!("从 GitHub 拉取在线更新安装包 v{} -> v{}", CURRENT_VERSION, remote_ver),
            Some(json!({ "from": CURRENT_VERSION, "to": remote_ver, "asset": asset_name })),
            clock.now_unix,
        );
    }

    Ok(json!({
        "version": remote_ver,
        "file_name": asset_name,
        "base64": b64,
    }))
}

pub fn handle_admin_page(_input: &Value) -> Result<Value, String> {
    let config = schema::load_config()?;
    Ok(json!({
        "version": CURRENT_VERSION,
        "route": config.route,
        "title": config.title,
        "currency_name": config.currency_name,
        "pc_enabled": config.pc_enabled,
        "mobile_enabled": config.mobile_enabled,
        "repo": GITHUB_REPO,
        "repo_url": "https://github.com/usdfan/ad-center",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_comparison() {
        assert_eq!(compare_versions("2.0.2", "v2.0.3"), Ordering::Less);
        assert_eq!(compare_versions("2.0.2", "2.0.2"), Ordering::Equal);
        assert_eq!(compare_versions("2.0.10", "2.0.3"), Ordering::Greater);
        assert_eq!(compare_versions("2.1.0", "2.0.99"), Ordering::Greater);
    }
}
