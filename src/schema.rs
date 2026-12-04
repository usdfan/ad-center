use serde_json::{json, Value};

use crate::host::{self, CurrencyMeta};
use crate::money;

pub const MODULE_ID: &str = "usdfan-pc-page-ad-center";
pub const MODULE_NAME: &str = "广告中心";
pub const AD_ID_OFFSET: u64 = 1_000_000_000;
pub const TASK_BILLING_TICK: &str = "billing_tick";

pub const REGISTERED_HOOKS: &[&str] = &[
    "api.pc.sns.index",
    "api.mb.home.feed",
    "api.feed.home",
    "api.ad.feed",
    "api.ad.report.before",
];

pub fn table_media(prefix: &str) -> String {
    format!("{}usdfan_ad_media", prefix)
}
pub fn table_campaigns(prefix: &str) -> String {
    format!("{}usdfan_ad_campaigns", prefix)
}
pub fn table_placements(prefix: &str) -> String {
    format!("{}usdfan_ad_placements", prefix)
}
pub fn table_blacklist(prefix: &str) -> String {
    format!("{}usdfan_ad_blacklist", prefix)
}
pub fn table_stats(prefix: &str) -> String {
    format!("{}usdfan_ad_stats_daily", prefix)
}
pub fn table_logs(prefix: &str) -> String {
    format!("{}usdfan_ad_logs", prefix)
}
pub fn table_seq(prefix: &str) -> String {
    format!("{}usdfan_ad_seq", prefix)
}

pub fn ensure_tables(prefix: &str) -> Result<(), String> {
    let stmts = [
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                id TINYINT UNSIGNED NOT NULL PRIMARY KEY,
                val BIGINT UNSIGNED NOT NULL DEFAULT 0
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_seq(prefix)
        ),
        format!(
            "INSERT IGNORE INTO `{}` (id, val) VALUES (1, 1)",
            table_seq(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
                owner_id BIGINT UNSIGNED NOT NULL,
                upload_id BIGINT UNSIGNED NOT NULL,
                url VARCHAR(1000) NOT NULL,
                thumb_url VARCHAR(1000) NOT NULL DEFAULT '',
                created_at BIGINT NOT NULL,
                UNIQUE KEY uq_owner_upload (owner_id, upload_id),
                KEY idx_owner (owner_id, id)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_media(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
                owner_id BIGINT UNSIGNED NOT NULL,
                title VARCHAR(80) NOT NULL,
                content VARCHAR(500) NOT NULL DEFAULT '',
                media_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                upload_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                media_url VARCHAR(1000) NOT NULL,
                link_url VARCHAR(1000) NOT NULL,
                status VARCHAR(16) NOT NULL DEFAULT 'active',
                offline_reason VARCHAR(500) NOT NULL DEFAULT '',
                request_key VARCHAR(80) NOT NULL,
                created_at BIGINT NOT NULL,
                updated_at BIGINT NOT NULL,
                UNIQUE KEY uq_owner_req (owner_id, request_key),
                KEY idx_owner (owner_id, id),
                KEY idx_status (status, id)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_campaigns(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
                campaign_id BIGINT UNSIGNED NOT NULL,
                owner_id BIGINT UNSIGNED NOT NULL,
                platform VARCHAR(12) NOT NULL,
                status VARCHAR(16) NOT NULL DEFAULT 'active',
                pause_reason VARCHAR(32) NOT NULL DEFAULT '',
                auto_renew TINYINT NOT NULL DEFAULT 1,
                currency VARCHAR(64) NOT NULL,
                daily_budget DECIMAL(18,4) NOT NULL,
                next_daily_budget DECIMAL(18,4) NULL DEFAULT NULL,
                total_spent DECIMAL(18,4) NOT NULL DEFAULT 0,
                rank_seq BIGINT UNSIGNED NOT NULL DEFAULT 0,
                cycle_started_at BIGINT NOT NULL DEFAULT 0,
                cycle_ends_at BIGINT NOT NULL DEFAULT 0,
                created_at BIGINT NOT NULL,
                updated_at BIGINT NOT NULL,
                UNIQUE KEY uq_campaign_platform (campaign_id, platform),
                KEY idx_serving (platform, status, cycle_ends_at, daily_budget, rank_seq),
                KEY idx_due (status, cycle_ends_at),
                KEY idx_owner (owner_id, id)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_placements(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                user_id BIGINT UNSIGNED NOT NULL PRIMARY KEY,
                reason VARCHAR(500) NOT NULL DEFAULT '',
                operator_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                created_at BIGINT NOT NULL
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_blacklist(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                placement_id BIGINT UNSIGNED NOT NULL,
                campaign_id BIGINT UNSIGNED NOT NULL,
                owner_id BIGINT UNSIGNED NOT NULL,
                platform VARCHAR(12) NOT NULL,
                day DATE NOT NULL,
                shows BIGINT UNSIGNED NOT NULL DEFAULT 0,
                clicks BIGINT UNSIGNED NOT NULL DEFAULT 0,
                PRIMARY KEY (placement_id, day),
                KEY idx_owner_day (owner_id, day),
                KEY idx_campaign_day (campaign_id, day)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_stats(prefix)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS `{}` (
                id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
                actor_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                target_user_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                campaign_id BIGINT UNSIGNED NOT NULL DEFAULT 0,
                action VARCHAR(32) NOT NULL,
                amount VARCHAR(40) NOT NULL DEFAULT '',
                currency VARCHAR(64) NOT NULL DEFAULT '',
                summary VARCHAR(500) NOT NULL DEFAULT '',
                detail_json JSON NULL,
                created_at BIGINT NOT NULL,
                KEY idx_created (created_at, id),
                KEY idx_campaign (campaign_id, id),
                KEY idx_target (target_user_id, id)
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table_logs(prefix)
        ),
    ];

    for sql in stmts {
        host::db_execute(&sql, json!([]), None)?;
    }
    Ok(())
}

/// Allocates a strictly monotonic rank sequence number inside or outside a transaction.
/// Smaller `rank_seq` = achieved that bid price earlier ("同价先到先得").
pub fn next_rank_seq(prefix: &str, tx: Option<&str>) -> Result<u64, String> {
    let tbl = table_seq(prefix);
    host::db_execute(
        &format!("UPDATE `{}` SET val = val + 1 WHERE id = 1", tbl),
        json!([]),
        tx,
    )?;
    let rows = host::db_query(
        &format!("SELECT val FROM `{}` WHERE id = 1", tbl),
        json!([]),
        tx,
    )?;
    Ok(rows
        .first()
        .and_then(|r| r["val"].as_u64())
        .unwrap_or(1))
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub route: String,
    pub title: String,
    pub currency: String,
    pub currency_name: String,
    pub currency_decimals: u32,
    pub currency_ready: bool,
    pub pc_enabled: bool,
    pub mobile_enabled: bool,
    pub pc_min_units: i128,
    pub mobile_min_units: i128,
    pub pc_min_budget: String,
    pub mobile_min_budget: String,
    pub feed_interval: u32,
    pub feed_max: u32,
    pub max_image_mb: u32,
    pub currencies: Vec<CurrencyMeta>,
}

fn normalize_route(raw: Option<&str>) -> String {
    let s = raw.unwrap_or("/ad-center").trim();
    if s.is_empty() {
        return "/ad-center".into();
    }
    let with_slash = if s.starts_with('/') {
        s.to_string()
    } else {
        format!("/{}", s)
    };
    let trimmed = with_slash.trim_end_matches('/');
    if trimmed.is_empty() {
        "/ad-center".into()
    } else {
        trimmed.to_string()
    }
}

fn decode_json_option(v: &Value) -> Value {
    if v.is_object() {
        return v.clone();
    }
    if let Some(s) = v.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(s) {
            return parsed;
        }
    }
    json!({})
}

pub fn load_config() -> Result<EngineConfig, String> {
    let opts = host::call(
        "options.module.get",
        &json!({
            "keys": ["usdfan_ad_route", "usdfan_ad_title", "usdfan_ad_engine"]
        }),
    )
    .unwrap_or_else(|_| json!({}));

    let route = normalize_route(opts["usdfan_ad_route"].as_str());
    let title = opts["usdfan_ad_title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("广告中心")
        .to_string();

    let engine = decode_json_option(&opts["usdfan_ad_engine"]);
    let currencies = host::list_currencies().unwrap_or_default();

    let saved_currency = engine["currency"].as_str().unwrap_or("");
    let chosen: CurrencyMeta = currencies
        .iter()
        .find(|c| c.key == saved_currency && c.enabled)
        .or_else(|| currencies.iter().find(|c| c.key == "money" && c.enabled))
        .or_else(|| currencies.iter().find(|c| c.key == "credit" && c.enabled))
        .or_else(|| currencies.iter().find(|c| c.enabled))
        .or_else(|| currencies.first())
        .cloned()
        .unwrap_or(CurrencyMeta {
            key: "credit".into(),
            name: "金币".into(),
            enabled: true,
            decimals: 2,
        });

    let decimals = chosen.decimals.min(4);
    let default_min = 10_i128 * money::scale_factor(decimals).unwrap_or(100);

    let pc_min_units = engine["pc_min_budget"]
        .as_str()
        .map(|s| money::parse_db_units(s, decimals))
        .filter(|&u| u > 0)
        .unwrap_or(default_min);

    let mobile_min_units = engine["mobile_min_budget"]
        .as_str()
        .map(|s| money::parse_db_units(s, decimals))
        .filter(|&u| u > 0)
        .unwrap_or(default_min);

    let pc_enabled = engine
        .get("pc_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mobile_enabled = engine
        .get("mobile_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let feed_interval = engine["feed_interval"]
        .as_u64()
        .unwrap_or(5)
        .clamp(1, 50) as u32;
    let feed_max = engine["feed_max"]
        .as_u64()
        .unwrap_or(5)
        .clamp(1, 20) as u32;
    let max_image_mb = engine["max_image_mb"]
        .as_u64()
        .unwrap_or(10)
        .clamp(1, 50) as u32;

    Ok(EngineConfig {
        route,
        title,
        currency: chosen.key.clone(),
        currency_name: chosen.name.clone(),
        currency_decimals: decimals,
        currency_ready: chosen.enabled,
        pc_enabled,
        mobile_enabled,
        pc_min_units,
        mobile_min_units,
        pc_min_budget: money::format_units(pc_min_units, decimals),
        mobile_min_budget: money::format_units(mobile_min_units, decimals),
        feed_interval,
        feed_max,
        max_image_mb,
        currencies,
    })
}

pub fn write_log(
    prefix: &str,
    tx: Option<&str>,
    actor_id: u64,
    target_user_id: u64,
    campaign_id: u64,
    action: &str,
    amount: &str,
    currency: &str,
    summary: &str,
    detail: Option<Value>,
    now_unix: i64,
) -> Result<(), String> {
    let sql = format!(
        "INSERT INTO `{}` (actor_id, target_user_id, campaign_id, action, amount, currency, summary, detail_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        table_logs(prefix)
    );
    let detail_val = match detail {
        Some(v) => v,
        None => Value::Null,
    };
    host::db_execute(
        &sql,
        json!([
            actor_id,
            target_user_id,
            campaign_id,
            action,
            amount,
            currency,
            summary,
            detail_val,
            now_unix
        ]),
        tx,
    )?;
    Ok(())
}
