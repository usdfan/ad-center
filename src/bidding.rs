use std::collections::BTreeMap;
use serde_json::{json, Value};

use crate::host;
use crate::money::{self, DAY_SECONDS};
use crate::schema::{self, EngineConfig, MODULE_ID, MODULE_NAME};

pub fn check_blacklist(prefix: &str, user_id: u64) -> Result<Option<Value>, String> {
    if user_id == 0 {
        return Ok(None);
    }
    let rows = host::db_query(
        &format!(
            "SELECT user_id, reason, created_at FROM `{}` WHERE user_id = ? LIMIT 1",
            schema::table_blacklist(prefix)
        ),
        json!([user_id]),
        None,
    )?;
    Ok(rows.into_iter().next())
}

fn require_active_advertiser(prefix: &str, user_id: u64) -> Result<(), String> {
    if user_id == 0 {
        return Err("请先登录后再操作".into());
    }
    if let Some(ban) = check_blacklist(prefix, user_id)? {
        let reason = ban["reason"].as_str().unwrap_or("").trim();
        if reason.is_empty() {
            return Err("当前账号已被永久限制使用广告中心".into());
        }
        return Err(format!("当前账号已被永久限制使用广告中心（原因：{}）", reason));
    }
    Ok(())
}

pub fn sync_campaign_status(prefix: &str, campaign_id: u64, now_unix: i64, tx: Option<&str>) -> Result<(), String> {
    let camp_rows = host::db_query(
        &format!(
            "SELECT status FROM `{}` WHERE id = ? LIMIT 1",
            schema::table_campaigns(prefix)
        ),
        json!([campaign_id]),
        tx,
    )?;
    let Some(camp) = camp_rows.first() else {
        return Ok(());
    };
    if camp["status"].as_str() == Some("offline") {
        return Ok(());
    }
    let active_rows = host::db_query(
        &format!(
            "SELECT COUNT(*) AS cnt FROM `{}` WHERE campaign_id = ? AND status = 'active' AND cycle_ends_at > ?",
            schema::table_placements(prefix)
        ),
        json!([campaign_id, now_unix]),
        tx,
    )?;
    let active_cnt = active_rows
        .first()
        .and_then(|r| r["cnt"].as_u64())
        .unwrap_or(0);
    let next_status = if active_cnt > 0 { "active" } else { "paused" };
    host::db_execute(
        &format!(
            "UPDATE `{}` SET status = ?, updated_at = ? WHERE id = ? AND status <> 'offline'",
            schema::table_campaigns(prefix)
        ),
        json!([next_status, now_unix, campaign_id]),
        tx,
    )?;
    Ok(())
}

/// Settles up to `limit` placements whose 24h cycle has reached `cycle_ends_at <= now_unix`.
/// Safe to call from both `billing_tick` scheduler and lazily before workbench reads.
pub fn settle_due_placements(
    prefix: &str,
    config: &EngineConfig,
    now_unix: i64,
    only_owner_id: Option<u64>,
    limit: u32,
) -> Result<u32, String> {
    let mut sql = format!(
        "SELECT p.id, p.campaign_id, p.owner_id, p.platform, p.auto_renew, p.currency,
                p.daily_budget, p.next_daily_budget, p.total_spent, p.rank_seq, p.cycle_ends_at,
                c.title, c.status AS campaign_status
         FROM `{}` p
         INNER JOIN `{}` c ON c.id = p.campaign_id
         WHERE p.status = 'active' AND p.cycle_ends_at <= ?",
        schema::table_placements(prefix),
        schema::table_campaigns(prefix)
    );
    let mut params = vec![json!(now_unix)];
    if let Some(uid) = only_owner_id.filter(|&u| u > 0) {
        sql.push_str(" AND p.owner_id = ?");
        params.push(json!(uid));
    }
    sql.push_str(&format!(" ORDER BY p.cycle_ends_at ASC LIMIT {}", limit.clamp(1, 100)));

    let due_rows = host::db_query(&sql, Value::Array(params), None)?;
    let mut processed = 0_u32;

    for row in due_rows {
        processed += 1;
        let pid = row["id"].as_u64().unwrap_or(0);
        let cid = row["campaign_id"].as_u64().unwrap_or(0);
        let owner_id = row["owner_id"].as_u64().unwrap_or(0);
        let platform = row["platform"].as_str().unwrap_or("pc");
        let auto_renew = row["auto_renew"].as_i64().unwrap_or(0) == 1;
        let title = row["title"].as_str().unwrap_or("推广");
        let prev_ends = row["cycle_ends_at"].as_i64().unwrap_or(now_unix);
        let platform_label = if platform == "mobile" { "移动端信息流" } else { "PC 信息流" };

        // 1. Check blacklist or offline campaign
        if row["campaign_status"].as_str() == Some("offline") || check_blacklist(prefix, owner_id)?.is_some() {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET status = 'offline', pause_reason = 'blacklisted', updated_at = ? WHERE id = ?",
                    schema::table_placements(prefix)
                ),
                json!([now_unix, pid]),
                None,
            )?;
            continue;
        }

        // 2. Auto-renew turned off -> pause cleanly at end of paid 24h cycle
        if !auto_renew {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET status = 'paused', pause_reason = 'period_ended', next_daily_budget = NULL, updated_at = ? WHERE id = ? AND status = 'active'",
                    schema::table_placements(prefix)
                ),
                json!([now_unix, pid]),
                None,
            )?;
            sync_campaign_status(prefix, cid, now_unix, None)?;
            let _ = schema::write_log(
                prefix,
                None,
                owner_id,
                owner_id,
                cid,
                "period_end",
                "",
                "",
                &format!("{} 本轮 24h 投放结束（已关闭自动续投）", platform_label),
                None,
                now_unix,
            );
            continue;
        }

        // 3. Check whether slot & currency are enabled
        let slot_enabled = if platform == "mobile" {
            config.mobile_enabled
        } else {
            config.pc_enabled
        };
        let min_units = if platform == "mobile" {
            config.mobile_min_units
        } else {
            config.pc_min_units
        };
        let row_currency = row["currency"].as_str().unwrap_or(&config.currency);

        if !slot_enabled || !config.currency_ready || row_currency != config.currency {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET status = 'paused', pause_reason = 'slot_disabled', updated_at = ? WHERE id = ?",
                    schema::table_placements(prefix)
                ),
                json!([now_unix, pid]),
                None,
            )?;
            sync_campaign_status(prefix, cid, now_unix, None)?;
            continue;
        }

        // 4. Determine renewal daily budget (apply scheduled downward adjustment if any)
        let current_units = money::parse_db_units(
            row["daily_budget"].as_str().unwrap_or("0"),
            config.currency_decimals,
        );
        let next_opt_units = row["next_daily_budget"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| money::parse_db_units(s, config.currency_decimals));
        let renew_units = next_opt_units.unwrap_or(current_units);

        if renew_units < min_units {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET status = 'paused', pause_reason = 'below_min_budget', updated_at = ? WHERE id = ?",
                    schema::table_placements(prefix)
                ),
                json!([now_unix, pid]),
                None,
            )?;
            sync_campaign_status(prefix, cid, now_unix, None)?;
            host::send_notice_quiet(
                owner_id,
                &format!(
                    "您的广告「{}」（{}）日预算低于当前版位最低起投价，已暂停续投，请调整日预算后恢复。",
                    title, platform_label
                ),
                &format!("{}/mine", config.route),
            );
            continue;
        }

        let renew_str = money::format_units(renew_units, config.currency_decimals);
        let prev_spent = money::parse_db_units(
            row["total_spent"].as_str().unwrap_or("0"),
            config.currency_decimals,
        );
        let new_spent_str = money::format_units(prev_spent + renew_units, config.currency_decimals);

        // Preserve continuity if tick runs within 1 hour of cycle_ends_at; otherwise start fresh from now_unix
        let (new_start, new_end) = if now_unix - prev_ends < 3600 {
            (prev_ends, prev_ends + DAY_SECONDS)
        } else {
            (now_unix, now_unix + DAY_SECONDS)
        };

        let tx = host::db_begin()?;
        let new_rank_seq = if next_opt_units.is_some() && renew_units != current_units {
            schema::next_rank_seq(prefix, Some(&tx))?
        } else {
            row["rank_seq"].as_u64().unwrap_or(1)
        };

        // Guard with optimistic WHERE cycle_ends_at = prev_ends AND status = 'active'
        let (affected, _) = match host::db_execute(
            &format!(
                "UPDATE `{}`
                 SET daily_budget = ?, next_daily_budget = NULL, total_spent = ?, rank_seq = ?,
                     cycle_started_at = ?, cycle_ends_at = ?, updated_at = ?
                 WHERE id = ? AND status = 'active' AND cycle_ends_at = ?",
                schema::table_placements(prefix)
            ),
            json!([
                renew_str,
                new_spent_str,
                new_rank_seq,
                new_start,
                new_end,
                now_unix,
                pid,
                prev_ends
            ]),
            Some(&tx),
        ) {
            Ok(res) => res,
            Err(e) => {
                host::db_rollback_quiet(&tx);
                return Err(e);
            }
        };

        if affected == 0 {
            host::db_rollback_quiet(&tx);
            continue;
        }

        let ledger_note = format!("广告自动续费（{}）：{}", platform_label, title);
        match host::currency_deduct(owner_id, &config.currency, &renew_str, &ledger_note, Some(&tx)) {
            Ok(_) => {
                let _ = schema::write_log(
                    prefix,
                    Some(&tx),
                    owner_id,
                    owner_id,
                    cid,
                    "renew_charge",
                    &renew_str,
                    &config.currency,
                    &format!("{} 自动续扣 24h 日预算", platform_label),
                    Some(json!({ "platform": platform, "daily_budget": renew_str })),
                    now_unix,
                );
                host::db_commit(&tx)?;
            }
            Err(err) => {
                host::db_rollback_quiet(&tx);
                if err.is_insufficient_balance() {
                    host::db_execute(
                        &format!(
                            "UPDATE `{}` SET status = 'paused', pause_reason = 'insufficient_balance', updated_at = ? WHERE id = ? AND cycle_ends_at = ?",
                            schema::table_placements(prefix)
                        ),
                        json!([now_unix, pid, prev_ends]),
                        None,
                    )?;
                    sync_campaign_status(prefix, cid, now_unix, None)?;
                    let _ = schema::write_log(
                        prefix,
                        None,
                        owner_id,
                        owner_id,
                        cid,
                        "renew_insufficient",
                        &renew_str,
                        &config.currency,
                        &format!("{} 余额不足，自动暂停投放", platform_label),
                        None,
                        now_unix,
                    );
                    host::send_notice_quiet(
                        owner_id,
                        &format!(
                            "您的广告「{}」（{}）因账户{}不足已暂停续投，充值后可在广告中心一键恢复。",
                            title, platform_label, config.currency_name
                        ),
                        &format!("{}/mine", config.route),
                    );
                }
            }
        }
    }

    Ok(processed)
}

pub fn build_market_snapshot(
    prefix: &str,
    config: &EngineConfig,
    now_unix: i64,
) -> Result<(Value, BTreeMap<u64, usize>), String> {
    let rows = host::db_query(
        &format!(
            "SELECT p.id, p.platform, p.daily_budget
             FROM `{}` p
             INNER JOIN `{}` c ON c.id = p.campaign_id
             LEFT JOIN `{}` b ON b.user_id = p.owner_id
             WHERE p.status = 'active'
               AND c.status = 'active'
               AND p.cycle_ends_at > ?
               AND b.user_id IS NULL
             ORDER BY p.daily_budget DESC, p.rank_seq ASC, p.id ASC",
            schema::table_placements(prefix),
            schema::table_campaigns(prefix),
            schema::table_blacklist(prefix)
        ),
        json!([now_unix]),
        None,
    )?;

    let mut pc_bids: Vec<String> = Vec::new();
    let mut mobile_bids: Vec<String> = Vec::new();
    let mut rank_by_placement: BTreeMap<u64, usize> = BTreeMap::new();

    for row in rows {
        let pid = row["id"].as_u64().unwrap_or(0);
        let plat = row["platform"].as_str().unwrap_or("pc");
        let units = money::parse_db_units(
            row["daily_budget"].as_str().unwrap_or("0"),
            config.currency_decimals,
        );
        let formatted = money::format_units(units, config.currency_decimals);
        if plat == "mobile" {
            mobile_bids.push(formatted);
            rank_by_placement.insert(pid, mobile_bids.len());
        } else {
            pc_bids.push(formatted);
            rank_by_placement.insert(pid, pc_bids.len());
        }
    }

    let snapshot = json!({
        "currency": config.currency,
        "currency_name": config.currency_name,
        "decimals": config.currency_decimals,
        "currency_ready": config.currency_ready,
        "feed_interval": config.feed_interval,
        "feed_max": config.feed_max,
        "max_image_mb": config.max_image_mb,
        "slots": {
            "pc": {
                "platform": "pc",
                "name": "PC 信息流广告",
                "enabled": config.pc_enabled,
                "min_budget": config.pc_min_budget,
                "active_count": pc_bids.len(),
                "top_bid": pc_bids.first().cloned(),
                "active_bids": pc_bids,
            },
            "mobile": {
                "platform": "mobile",
                "name": "移动端信息流广告",
                "enabled": config.mobile_enabled,
                "min_budget": config.mobile_min_budget,
                "active_count": mobile_bids.len(),
                "top_bid": mobile_bids.first().cloned(),
                "active_bids": mobile_bids,
            }
        }
    });

    Ok((snapshot, rank_by_placement))
}

pub fn handle_init(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    schema::ensure_tables(&prefix)?;
    let config = schema::load_config()?;
    let clock = host::site_clock()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    let is_admin = input["is_admin"].as_bool().unwrap_or(false);

    let _ = settle_due_placements(&prefix, &config, clock.now_unix, None, 20);
    let (market, _) = build_market_snapshot(&prefix, &config, clock.now_unix)?;

    let mut profile = Value::Null;
    let mut balance = String::from("0");
    let mut blacklisted = Value::Null;

    if user_id > 0 {
        let map = host::fetch_users_map(&[user_id]);
        if let Some(u) = map.get(&user_id) {
            profile = u.clone();
        }
        if config.currency_ready {
            if let Ok(b) = host::user_balance(user_id, &config.currency) {
                let units = money::parse_db_units(&b, config.currency_decimals);
                balance = money::format_units(units, config.currency_decimals);
            }
        }
        if let Some(ban) = check_blacklist(&prefix, user_id)? {
            blacklisted = json!({
                "reason": ban["reason"].as_str().unwrap_or(""),
                "created_at": ban["created_at"].as_i64().unwrap_or(0),
            });
        }
    }

    Ok(json!({
        "config": {
            "route": config.route,
            "title": config.title,
        },
        "viewer": {
            "id": user_id,
            "is_admin": is_admin,
            "profile": profile,
            "balance": balance,
            "blacklisted": blacklisted,
        },
        "market": market,
        "now_unix": clock.now_unix,
    }))
}

fn bind_module_upload(upload_id: u64, table: &str, target_id: u64, column: &str) -> Result<(), String> {
    if upload_id == 0 || target_id == 0 {
        return Ok(());
    }
    host::call(
        "upload.bind",
        &json!({
            "upload_id": upload_id,
            "biz": "module",
            "target_id": target_id,
            "detail": {
                "module": MODULE_ID,
                "name": MODULE_NAME,
                "table": table,
                "key": "id",
                "column": column,
            }
        }),
    )?;
    Ok(())
}

pub fn handle_upload_media(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    require_active_advertiser(&prefix, user_id)?;
    let config = schema::load_config()?;
    let clock = host::site_clock()?;

    let max_bytes = (config.max_image_mb as u64) * 1024 * 1024;

    let (upload_id, url, thumb_url, size_bytes, file_type) = if let Some(first_file) = input["files"]
        .as_array()
        .and_then(|arr| arr.first())
    {
        let file_token = first_file["id"]
            .as_str()
            .ok_or_else(|| "未读取到上传文件标识".to_string())?;
        let put = host::call(
            "upload.put",
            &json!({
                "file": file_token,
                "file_type": "img",
            }),
        )?;
        (
            put["upload_id"].as_u64().unwrap_or(0),
            put["url"].as_str().unwrap_or("").to_string(),
            put["thumb_url"].as_str().unwrap_or("").to_string(),
            put["size_bytes"].as_u64().unwrap_or(0),
            put["file_type"].as_str().unwrap_or("img").to_string(),
        )
    } else if let Some(md5) = input
        .pointer("/params/md5")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let got = host::call("upload.get", &json!({ "md5": md5 }))?;
        (
            got["upload_id"]
                .as_u64()
                .or_else(|| got["id"].as_u64())
                .unwrap_or(0),
            got["url"].as_str().unwrap_or("").to_string(),
            got["thumb_url"].as_str().unwrap_or("").to_string(),
            got["size_bytes"].as_u64().unwrap_or(0),
            got["file_type"].as_str().unwrap_or("img").to_string(),
        )
    } else {
        return Err("请选择要上传的图片素材".into());
    };

    if upload_id == 0 || url.is_empty() {
        return Err("图片保存失败，请重试".into());
    }
    if file_type != "img" {
        return Err("信息流广告仅支持图片素材".into());
    }
    if size_bytes > max_bytes {
        return Err(format!("图片大小不能超过 {} MB", config.max_image_mb));
    }

    let media_tbl = schema::table_media(&prefix);
    host::db_execute(
        &format!(
            "INSERT INTO `{}` (owner_id, upload_id, url, thumb_url, created_at)
             VALUES (?, ?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE url = VALUES(url), thumb_url = VALUES(thumb_url)",
            media_tbl
        ),
        json!([user_id, upload_id, url, thumb_url, clock.now_unix]),
        None,
    )?;
    let rows = host::db_query(
        &format!(
            "SELECT id FROM `{}` WHERE owner_id = ? AND upload_id = ? LIMIT 1",
            media_tbl
        ),
        json!([user_id, upload_id]),
        None,
    )?;
    let media_id = rows
        .first()
        .and_then(|r| r["id"].as_u64())
        .ok_or_else(|| "素材记录读取失败".to_string())?;

    let _ = bind_module_upload(upload_id, &media_tbl, media_id, "url");

    Ok(json!({
        "media_id": media_id,
        "upload_id": upload_id,
        "url": url,
        "thumb_url": if thumb_url.is_empty() { url } else { thumb_url },
        "file_type": "img",
    }))
}

fn validate_link_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请填写落地页链接".into());
    }
    if trimmed.chars().count() > 900 {
        return Err("落地页链接过长".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err("落地页链接必须以 https:// 或 http:// 开头".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("落地页链接包含非法字符".into());
    }
    Ok(trimmed.to_string())
}

fn validate_creative_inputs(
    prefix: &str,
    user_id: u64,
    params: &Value,
) -> Result<(String, String, String, u64, u64, String), String> {
    let title = params["title"].as_str().unwrap_or("").trim().to_string();
    if title.is_empty() {
        return Err("请填写广告标题".into());
    }
    if title.chars().count() > 80 {
        return Err("广告标题最多 80 个字符".into());
    }

    let content = params["content"].as_str().unwrap_or("").trim().to_string();
    if content.chars().count() > 500 {
        return Err("推广文案最多 500 个字符".into());
    }

    let link_url = validate_link_url(params["link_url"].as_str().unwrap_or(""))?;
    let media_id: u64 = params["media_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["media_id"].as_u64())
        .unwrap_or(0);
    if media_id == 0 {
        return Err("请先上传广告图片素材".into());
    }

    let media_rows = host::db_query(
        &format!(
            "SELECT id, upload_id, url FROM `{}` WHERE id = ? AND owner_id = ? LIMIT 1",
            schema::table_media(prefix)
        ),
        json!([media_id, user_id]),
        None,
    )?;
    let media_row = media_rows
        .first()
        .ok_or_else(|| "所选图片素材不存在或无权使用，请重新上传".to_string())?;
    let upload_id = media_row["upload_id"].as_u64().unwrap_or(0);
    let media_url = media_row["url"].as_str().unwrap_or("").to_string();
    if media_url.is_empty() {
        return Err("图片地址无效，请重新上传".into());
    }

    Ok((title, content, link_url, media_id, upload_id, media_url))
}

fn param_bool(params: &Value, key: &str) -> bool {
    match &params[key] {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1),
        Value::String(s) => matches!(s.trim(), "1" | "true" | "on" | "yes"),
        _ => false,
    }
}

pub fn handle_create_campaign(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    require_active_advertiser(&prefix, user_id)?;

    let config = schema::load_config()?;
    if !config.currency_ready {
        return Err("站点当前未启用结算货币，请联系管理员检查配置".into());
    }
    let clock = host::site_clock()?;
    let params = &input["params"];

    let request_key = params["request_key"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    if request_key.is_empty() {
        return Err("缺少防重复请求标识，请刷新页面后重试".into());
    }

    // Idempotency check
    let existing = host::db_query(
        &format!(
            "SELECT id FROM `{}` WHERE owner_id = ? AND request_key = ? LIMIT 1",
            schema::table_campaigns(&prefix)
        ),
        json!([user_id, request_key]),
        None,
    )?;
    if let Some(row) = existing.first() {
        return Ok(json!({
            "campaign_id": row["id"].as_u64().unwrap_or(0),
            "idempotent": true,
        }));
    }

    let (title, content, link_url, media_id, upload_id, media_url) =
        validate_creative_inputs(&prefix, user_id, params)?;

    let use_pc = param_bool(params, "pc_enabled");
    let use_mobile = param_bool(params, "mobile_enabled");
    if !use_pc && !use_mobile {
        return Err("请至少勾选一个投放版位（PC 或移动端信息流）".into());
    }

    let mut selections: Vec<(&str, i128, String)> = Vec::new();
    let mut total_day1_units: i128 = 0;

    if use_pc {
        if !config.pc_enabled {
            return Err("PC 信息流版位当前暂未开放投放".into());
        }
        let units = money::parse_units(
            params["pc_budget"].as_str().unwrap_or(""),
            config.currency_decimals,
        )
        .map_err(|e| format!("PC 信息流日预算无效：{}", e))?;
        if units < config.pc_min_units {
            return Err(format!(
                "PC 信息流最低起投日预算为 {} {}",
                config.pc_min_budget, config.currency_name
            ));
        }
        total_day1_units = total_day1_units
            .checked_add(units)
            .ok_or_else(|| "预算金额超出上限".to_string())?;
        selections.push(("pc", units, money::format_units(units, config.currency_decimals)));
    }

    if use_mobile {
        if !config.mobile_enabled {
            return Err("移动端信息流版位当前暂未开放投放".into());
        }
        let units = money::parse_units(
            params["mobile_budget"].as_str().unwrap_or(""),
            config.currency_decimals,
        )
        .map_err(|e| format!("移动端信息流日预算无效：{}", e))?;
        if units < config.mobile_min_units {
            return Err(format!(
                "移动端信息流最低起投日预算为 {} {}",
                config.mobile_min_budget, config.currency_name
            ));
        }
        total_day1_units = total_day1_units
            .checked_add(units)
            .ok_or_else(|| "预算金额超出上限".to_string())?;
        selections.push((
            "mobile",
            units,
            money::format_units(units, config.currency_decimals),
        ));
    }

    let total_day1_str = money::format_units(total_day1_units, config.currency_decimals);
    let camp_tbl = schema::table_campaigns(&prefix);
    let place_tbl = schema::table_placements(&prefix);

    let tx = host::db_begin()?;
    let result = (|| -> Result<u64, String> {
        let (_, campaign_id) = host::db_execute(
            &format!(
                "INSERT INTO `{}` (owner_id, title, content, media_id, upload_id, media_url, link_url, status, request_key, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, 'active', ?, ?, ?)",
                camp_tbl
            ),
            json!([
                user_id,
                title,
                content,
                media_id,
                upload_id,
                media_url,
                link_url,
                request_key,
                clock.now_unix,
                clock.now_unix
            ]),
            Some(&tx),
        )?;

        let ends_at = clock.now_unix + DAY_SECONDS;
        let mut detail_sides = Vec::new();

        for (platform, _units, budget_str) in &selections {
            let seq = schema::next_rank_seq(&prefix, Some(&tx))?;
            host::db_execute(
                &format!(
                    "INSERT INTO `{}` (campaign_id, owner_id, platform, status, pause_reason, auto_renew, currency, daily_budget, next_daily_budget, total_spent, rank_seq, cycle_started_at, cycle_ends_at, created_at, updated_at)
                     VALUES (?, ?, ?, 'active', '', 1, ?, ?, NULL, ?, ?, ?, ?, ?, ?)",
                    place_tbl
                ),
                json!([
                    campaign_id,
                    user_id,
                    platform,
                    config.currency,
                    budget_str,
                    budget_str,
                    seq,
                    clock.now_unix,
                    ends_at,
                    clock.now_unix,
                    clock.now_unix
                ]),
                Some(&tx),
            )?;
            detail_sides.push(json!({
                "platform": platform,
                "daily_budget": budget_str,
            }));
        }

        let note = format!("创建竞价广告首日扣费：{}", title);
        host::currency_deduct(user_id, &config.currency, &total_day1_str, &note, Some(&tx))
            .map_err(|e| e.to_string())?;

        schema::write_log(
            &prefix,
            Some(&tx),
            user_id,
            user_id,
            campaign_id,
            "create_charge",
            &total_day1_str,
            &config.currency,
            &format!("创建广告「{}」并支付首日（24h）预算", title),
            Some(json!({
                "title": title,
                "link_url": link_url,
                "media_url": media_url,
                "placements": detail_sides,
            })),
            clock.now_unix,
        )?;

        Ok(campaign_id)
    })();

    match result {
        Ok(campaign_id) => {
            host::db_commit(&tx)?;
            let _ = bind_module_upload(upload_id, &camp_tbl, campaign_id, "media_url");
            Ok(json!({
                "campaign_id": campaign_id,
                "charged": total_day1_str,
                "currency_name": config.currency_name,
            }))
        }
        Err(err) => {
            host::db_rollback_quiet(&tx);
            Err(err)
        }
    }
}

pub fn decorate_campaigns(
    prefix: &str,
    config: &EngineConfig,
    now_unix: i64,
    campaigns: Vec<Value>,
    rank_map: &BTreeMap<u64, usize>,
    include_owner: bool,
) -> Result<Vec<Value>, String> {
    if campaigns.is_empty() {
        return Ok(Vec::new());
    }
    let camp_ids: Vec<u64> = campaigns
        .iter()
        .filter_map(|c| c["id"].as_u64())
        .collect();
    let placeholders = camp_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let id_params = Value::Array(camp_ids.iter().map(|&id| json!(id)).collect());

    let p_rows = host::db_query(
        &format!(
            "SELECT * FROM `{}` WHERE campaign_id IN ({}) ORDER BY FIELD(platform, 'pc', 'mobile')",
            schema::table_placements(prefix),
            placeholders
        ),
        id_params.clone(),
        None,
    )?;

    let s_rows = host::db_query(
        &format!(
            "SELECT placement_id, SUM(shows) AS shows, SUM(clicks) AS clicks
             FROM `{}`
             WHERE campaign_id IN ({})
             GROUP BY placement_id",
            schema::table_stats(prefix),
            placeholders
        ),
        id_params,
        None,
    )?;

    let mut stats_by_pid: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for s in s_rows {
        let pid = s["placement_id"].as_u64().unwrap_or(0);
        let shows = s["shows"]
            .as_u64()
            .or_else(|| s["shows"].as_str().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        let clicks = s["clicks"]
            .as_u64()
            .or_else(|| s["clicks"].as_str().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        stats_by_pid.insert(pid, (shows, clicks));
    }

    let mut placements_by_cid: BTreeMap<u64, Vec<Value>> = BTreeMap::new();
    for p in p_rows {
        let cid = p["campaign_id"].as_u64().unwrap_or(0);
        let pid = p["id"].as_u64().unwrap_or(0);
        let status = p["status"].as_str().unwrap_or("paused");
        let ends_at = p["cycle_ends_at"].as_i64().unwrap_or(0);
        let is_live = status == "active" && ends_at > now_unix;
        let rem_secs = if ends_at > now_unix { ends_at - now_unix } else { 0 };
        let (shows, clicks) = stats_by_pid.get(&pid).copied().unwrap_or((0, 0));

        let daily_units = money::parse_db_units(
            p["daily_budget"].as_str().unwrap_or("0"),
            config.currency_decimals,
        );
        let next_budget = p["next_daily_budget"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| {
                money::format_units(
                    money::parse_db_units(s, config.currency_decimals),
                    config.currency_decimals,
                )
            });
        let spent_units = money::parse_db_units(
            p["total_spent"].as_str().unwrap_or("0"),
            config.currency_decimals,
        );

        placements_by_cid.entry(cid).or_default().push(json!({
            "id": pid,
            "platform": p["platform"].as_str().unwrap_or("pc"),
            "status": if status == "active" && !is_live { "paused" } else { status },
            "pause_reason": p["pause_reason"].as_str().unwrap_or(""),
            "auto_renew": p["auto_renew"].as_i64().unwrap_or(0) == 1,
            "currency": p["currency"].as_str().unwrap_or(&config.currency),
            "daily_budget": money::format_units(daily_units, config.currency_decimals),
            "next_daily_budget": next_budget,
            "total_spent": money::format_units(spent_units, config.currency_decimals),
            "rank": if is_live { rank_map.get(&pid).copied() } else { None },
            "cycle_started_at": p["cycle_started_at"].as_i64().unwrap_or(0),
            "cycle_ends_at": ends_at,
            "remaining_secs": rem_secs,
            "shows": shows,
            "clicks": clicks,
        }));
    }

    let owners_map = if include_owner {
        let uids: Vec<u64> = campaigns
            .iter()
            .filter_map(|c| c["owner_id"].as_u64())
            .collect();
        host::fetch_users_map(&uids)
    } else {
        BTreeMap::new()
    };

    let mut out = Vec::with_capacity(campaigns.len());
    for c in campaigns {
        let cid = c["id"].as_u64().unwrap_or(0);
        let owner_id = c["owner_id"].as_u64().unwrap_or(0);
        let plist = placements_by_cid.remove(&cid).unwrap_or_default();
        let mut total_shows = 0_u64;
        let mut total_clicks = 0_u64;
        let mut total_spent_units = 0_i128;
        let mut any_live = false;

        for item in &plist {
            total_shows += item["shows"].as_u64().unwrap_or(0);
            total_clicks += item["clicks"].as_u64().unwrap_or(0);
            total_spent_units += money::parse_db_units(
                item["total_spent"].as_str().unwrap_or("0"),
                config.currency_decimals,
            );
            if item["status"].as_str() == Some("active") {
                any_live = true;
            }
        }

        let raw_status = c["status"].as_str().unwrap_or("paused");
        let effective_status = if raw_status == "offline" {
            "offline"
        } else if any_live {
            "active"
        } else {
            "paused"
        };
        let ctr = if total_shows > 0 {
            Some((total_clicks as f64) * 100.0 / (total_shows as f64))
        } else {
            None
        };

        out.push(json!({
            "id": cid,
            "owner_id": owner_id,
            "user": owners_map.get(&owner_id).cloned().unwrap_or(Value::Null),
            "title": c["title"].as_str().unwrap_or(""),
            "content": c["content"].as_str().unwrap_or(""),
            "media_id": c["media_id"].as_u64().unwrap_or(0),
            "media_url": c["media_url"].as_str().unwrap_or(""),
            "link_url": c["link_url"].as_str().unwrap_or(""),
            "status": effective_status,
            "offline_reason": c["offline_reason"].as_str().unwrap_or(""),
            "created_at": c["created_at"].as_i64().unwrap_or(0),
            "updated_at": c["updated_at"].as_i64().unwrap_or(0),
            "placements": plist,
            "total_spent": money::format_units(total_spent_units, config.currency_decimals),
            "shows": total_shows,
            "clicks": total_clicks,
            "ctr": ctr,
        }));
    }

    Ok(out)
}

pub fn handle_my_campaigns(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    if user_id == 0 {
        return Err("请先登录".into());
    }
    let config = schema::load_config()?;
    let clock = host::site_clock()?;
    let _ = settle_due_placements(&prefix, &config, clock.now_unix, Some(user_id), 30);

    let params = &input["params"];
    let page = params["page"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1)
        .max(1);
    let per_page = 12_u64;
    let status_filter = params["status"].as_str().unwrap_or("all").trim();
    let keyword = params["keyword"].as_str().unwrap_or("").trim();

    let mut where_sql = String::from("WHERE owner_id = ?");
    let mut query_params: Vec<Value> = vec![json!(user_id)];

    if matches!(status_filter, "active" | "paused" | "offline") {
        where_sql.push_str(" AND status = ?");
        query_params.push(json!(status_filter));
    }
    if !keyword.is_empty() {
        where_sql.push_str(" AND (title LIKE ? OR content LIKE ?)");
        let pat = format!("%{}%", keyword);
        query_params.push(json!(pat.clone()));
        query_params.push(json!(pat));
    }

    let count_rows = host::db_query(
        &format!(
            "SELECT COUNT(*) AS total FROM `{}` {}",
            schema::table_campaigns(&prefix),
            where_sql
        ),
        Value::Array(query_params.clone()),
        None,
    )?;
    let total = count_rows
        .first()
        .and_then(|r| r["total"].as_u64())
        .unwrap_or(0);
    let pages = ((total + per_page - 1) / per_page).max(1);
    let current_page = page.min(pages);
    let offset = (current_page - 1) * per_page;

    let rows = host::db_query(
        &format!(
            "SELECT * FROM `{}` {} ORDER BY FIELD(status, 'active', 'paused', 'offline'), id DESC LIMIT {} OFFSET {}",
            schema::table_campaigns(&prefix),
            where_sql,
            per_page,
            offset
        ),
        Value::Array(query_params),
        None,
    )?;

    let (market, rank_map) = build_market_snapshot(&prefix, &config, clock.now_unix)?;
    let items = decorate_campaigns(&prefix, &config, clock.now_unix, rows, &rank_map, false)?;

    let balance = if config.currency_ready {
        host::user_balance(user_id, &config.currency)
            .map(|b| money::format_units(money::parse_db_units(&b, config.currency_decimals), config.currency_decimals))
            .unwrap_or_else(|_| "0".into())
    } else {
        "0".into()
    };

    Ok(json!({
        "items": items,
        "page": current_page,
        "pages": pages,
        "total": total,
        "market": market,
        "balance": balance,
        "now_unix": clock.now_unix,
    }))
}

pub fn handle_update_bid(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    require_active_advertiser(&prefix, user_id)?;

    let config = schema::load_config()?;
    if !config.currency_ready {
        return Err("站点结算货币暂未启用".into());
    }
    let clock = host::site_clock()?;
    let params = &input["params"];

    let campaign_id: u64 = params["campaign_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["campaign_id"].as_u64())
        .unwrap_or(0);
    let platform = params["platform"].as_str().unwrap_or("").trim();
    if platform != "pc" && platform != "mobile" {
        return Err("无效的版位端类型".into());
    }
    let platform_label = if platform == "mobile" { "移动端信息流" } else { "PC 信息流" };
    let slot_enabled = if platform == "mobile" { config.mobile_enabled } else { config.pc_enabled };
    let min_units = if platform == "mobile" { config.mobile_min_units } else { config.pc_min_units };
    let min_budget_str = if platform == "mobile" { &config.mobile_min_budget } else { &config.pc_min_budget };

    let new_units = money::parse_units(
        params["daily_budget"].as_str().unwrap_or(""),
        config.currency_decimals,
    )?;
    if new_units < min_units {
        return Err(format!(
            "{}最低起投日预算为 {} {}",
            platform_label, min_budget_str, config.currency_name
        ));
    }
    let new_str = money::format_units(new_units, config.currency_decimals);

    let _ = settle_due_placements(&prefix, &config, clock.now_unix, Some(user_id), 20);

    let camp_rows = host::db_query(
        &format!(
            "SELECT id, title, status FROM `{}` WHERE id = ? AND owner_id = ? LIMIT 1",
            schema::table_campaigns(&prefix)
        ),
        json!([campaign_id, user_id]),
        None,
    )?;
    let camp = camp_rows
        .first()
        .ok_or_else(|| "广告不存在或无权操作".to_string())?;
    if camp["status"].as_str() == Some("offline") {
        return Err("该广告已违规下架，无法修改".into());
    }
    let title = camp["title"].as_str().unwrap_or("推广");

    let place_rows = host::db_query(
        &format!(
            "SELECT * FROM `{}` WHERE campaign_id = ? AND platform = ? LIMIT 1",
            schema::table_placements(&prefix)
        ),
        json!([campaign_id, platform]),
        None,
    )?;

    // Case 1: Placement was not previously added -> create & charge first 24h immediately
    let Some(place) = place_rows.first() else {
        if !slot_enabled {
            return Err(format!("{}当前未开放投放", platform_label));
        }
        let tx = host::db_begin()?;
        let res = (|| -> Result<(), String> {
            let seq = schema::next_rank_seq(&prefix, Some(&tx))?;
            let ends_at = clock.now_unix + DAY_SECONDS;
            host::db_execute(
                &format!(
                    "INSERT INTO `{}` (campaign_id, owner_id, platform, status, pause_reason, auto_renew, currency, daily_budget, next_daily_budget, total_spent, rank_seq, cycle_started_at, cycle_ends_at, created_at, updated_at)
                     VALUES (?, ?, ?, 'active', '', 1, ?, ?, NULL, ?, ?, ?, ?, ?, ?)",
                    schema::table_placements(&prefix)
                ),
                json!([
                    campaign_id,
                    user_id,
                    platform,
                    config.currency,
                    new_str,
                    new_str,
                    seq,
                    clock.now_unix,
                    ends_at,
                    clock.now_unix,
                    clock.now_unix
                ]),
                Some(&tx),
            )?;
            sync_campaign_status(&prefix, campaign_id, clock.now_unix, Some(&tx))?;
            let note = format!("新增{}版位首日扣费：{}", platform_label, title);
            host::currency_deduct(user_id, &config.currency, &new_str, &note, Some(&tx))
                .map_err(|e| e.to_string())?;
            schema::write_log(
                &prefix,
                Some(&tx),
                user_id,
                user_id,
                campaign_id,
                "enable_placement",
                &new_str,
                &config.currency,
                &format!("开启{}并支付首日预算", platform_label),
                Some(json!({ "platform": platform, "daily_budget": new_str })),
                clock.now_unix,
            )?;
            Ok(())
        })();
        return match res {
            Ok(()) => {
                host::db_commit(&tx)?;
                Ok(json!({ "mode": "activated", "charged": new_str }))
            }
            Err(e) => {
                host::db_rollback_quiet(&tx);
                Err(e)
            }
        };
    };

    let pid = place["id"].as_u64().unwrap_or(0);
    let status = place["status"].as_str().unwrap_or("paused");
    let ends_at = place["cycle_ends_at"].as_i64().unwrap_or(0);
    let old_units = money::parse_db_units(
        place["daily_budget"].as_str().unwrap_or("0"),
        config.currency_decimals,
    );
    let old_str = money::format_units(old_units, config.currency_decimals);
    let is_live = status == "active" && ends_at > clock.now_unix;

    // Case 2: Currently live within paid 24h cycle
    if is_live {
        if new_units > old_units {
            if !slot_enabled {
                return Err(format!("{}当前未开放新加价", platform_label));
            }
            let rem_secs = ends_at - clock.now_unix;
            let delta_units = money::calc_bid_up_charge(old_units, new_units, rem_secs)?;
            let delta_str = money::format_units(delta_units, config.currency_decimals);
            let prev_spent = money::parse_db_units(
                place["total_spent"].as_str().unwrap_or("0"),
                config.currency_decimals,
            );
            let new_spent_str = money::format_units(prev_spent + delta_units, config.currency_decimals);

            let tx = host::db_begin()?;
            let res = (|| -> Result<(), String> {
                let seq = schema::next_rank_seq(&prefix, Some(&tx))?;
                host::db_execute(
                    &format!(
                        "UPDATE `{}` SET daily_budget = ?, next_daily_budget = NULL, total_spent = ?, rank_seq = ?, updated_at = ?
                         WHERE id = ? AND status = 'active'",
                        schema::table_placements(&prefix)
                    ),
                    json!([new_str, new_spent_str, seq, clock.now_unix, pid]),
                    Some(&tx),
                )?;
                let note = format!("广告加价补差（{}）：{}", platform_label, title);
                host::currency_deduct(user_id, &config.currency, &delta_str, &note, Some(&tx))
                    .map_err(|e| e.to_string())?;
                schema::write_log(
                    &prefix,
                    Some(&tx),
                    user_id,
                    user_id,
                    campaign_id,
                    "bid_up_charge",
                    &delta_str,
                    &config.currency,
                    &format!(
                        "{} 日预算由 {} 提至 {}（剩余 {} 秒折算补差）",
                        platform_label, old_str, new_str, rem_secs
                    ),
                    Some(json!({
                        "platform": platform,
                        "old_budget": old_str,
                        "new_budget": new_str,
                        "remaining_secs": rem_secs,
                        "charged": delta_str,
                    })),
                    clock.now_unix,
                )?;
                Ok(())
            })();
            return match res {
                Ok(()) => {
                    host::db_commit(&tx)?;
                    Ok(json!({ "mode": "bid_up", "charged": delta_str }))
                }
                Err(e) => {
                    host::db_rollback_quiet(&tx);
                    Err(e)
                }
            };
        } else if new_units < old_units {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET next_daily_budget = ?, auto_renew = 1, updated_at = ? WHERE id = ?",
                    schema::table_placements(&prefix)
                ),
                json!([new_str, clock.now_unix, pid]),
                None,
            )?;
            schema::write_log(
                &prefix,
                None,
                user_id,
                user_id,
                campaign_id,
                "bid_down_schedule",
                "",
                &config.currency,
                &format!(
                    "{} 已预约下期日预算降为 {}（当前周期保持 {}）",
                    platform_label, new_str, old_str
                ),
                Some(json!({ "platform": platform, "current_budget": old_str, "next_budget": new_str })),
                clock.now_unix,
            )?;
            return Ok(json!({ "mode": "bid_down_scheduled", "next_daily_budget": new_str }));
        } else {
            // Equal to current budget -> clear any scheduled reduction
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET next_daily_budget = NULL, updated_at = ? WHERE id = ?",
                    schema::table_placements(&prefix)
                ),
                json!([clock.now_unix, pid]),
                None,
            )?;
            return Ok(json!({ "mode": "unchanged" }));
        }
    }

    // Case 3: Placement is currently paused
    let want_resume = param_bool(params, "resume");
    if !want_resume {
        // Note: if still inside an unexpired paid window (`ends_at > now_unix`) while manually paused,
        // raising budget while paused must only be applied via resume or if expired; to prevent raising for free while paused and then resuming free, only allow free edit if `ends_at <= now_unix` or `new_units <= old_units`!
        if ends_at > clock.now_unix && new_units > old_units {
            return Err("当前版位仍在已付费周期内但处于暂停状态，请勾选“同时恢复投放并补差价”后再提高预算".into());
        }
        host::db_execute(
            &format!(
                "UPDATE `{}` SET daily_budget = ?, next_daily_budget = NULL, updated_at = ? WHERE id = ?",
                schema::table_placements(&prefix)
            ),
            json!([new_str, clock.now_unix, pid]),
            None,
        )?;
        return Ok(json!({ "mode": "saved_paused" }));
    }

    // Resume at the same time as updating bid
    resume_single_placement(&prefix, &config, clock.now_unix, user_id, campaign_id, title, place, Some(new_units))
}

fn resume_single_placement(
    prefix: &str,
    config: &EngineConfig,
    now_unix: i64,
    user_id: u64,
    campaign_id: u64,
    title: &str,
    place: &Value,
    override_units: Option<i128>,
) -> Result<Value, String> {
    let pid = place["id"].as_u64().unwrap_or(0);
    let platform = place["platform"].as_str().unwrap_or("pc");
    let platform_label = if platform == "mobile" { "移动端信息流" } else { "PC 信息流" };
    let slot_enabled = if platform == "mobile" { config.mobile_enabled } else { config.pc_enabled };
    let min_units = if platform == "mobile" { config.mobile_min_units } else { config.pc_min_units };

    if !slot_enabled {
        return Err(format!("{}当前暂未开放投放", platform_label));
    }
    if !config.currency_ready {
        return Err("站点结算货币暂未启用".into());
    }

    let old_units = money::parse_db_units(
        place["daily_budget"].as_str().unwrap_or("0"),
        config.currency_decimals,
    );
    let target_units = override_units.unwrap_or(old_units);
    if target_units < min_units {
        return Err(format!("日预算不能低于当前版位最低起投价"));
    }
    let target_str = money::format_units(target_units, config.currency_decimals);
    let ends_at = place["cycle_ends_at"].as_i64().unwrap_or(0);
    let prev_spent = money::parse_db_units(
        place["total_spent"].as_str().unwrap_or("0"),
        config.currency_decimals,
    );

    // Still inside already-paid 24h window!
    if ends_at > now_unix {
        let rem_secs = ends_at - now_unix;
        if target_units > old_units {
            let delta_units = money::calc_bid_up_charge(old_units, target_units, rem_secs)?;
            let delta_str = money::format_units(delta_units, config.currency_decimals);
            let new_spent_str = money::format_units(prev_spent + delta_units, config.currency_decimals);
            let tx = host::db_begin()?;
            let res = (|| -> Result<(), String> {
                let seq = schema::next_rank_seq(prefix, Some(&tx))?;
                host::db_execute(
                    &format!(
                        "UPDATE `{}` SET status = 'active', pause_reason = '', daily_budget = ?, next_daily_budget = NULL, total_spent = ?, rank_seq = ?, updated_at = ?
                         WHERE id = ?",
                        schema::table_placements(prefix)
                    ),
                    json!([target_str, new_spent_str, seq, now_unix, pid]),
                    Some(&tx),
                )?;
                sync_campaign_status(prefix, campaign_id, now_unix, Some(&tx))?;
                let note = format!("恢复广告并加价补差（{}）：{}", platform_label, title);
                host::currency_deduct(user_id, &config.currency, &delta_str, &note, Some(&tx))
                    .map_err(|e| e.to_string())?;
                schema::write_log(
                    prefix,
                    Some(&tx),
                    user_id,
                    user_id,
                    campaign_id,
                    "bid_up_charge",
                    &delta_str,
                    &config.currency,
                    &format!("恢复{}并加价至 {}", platform_label, target_str),
                    None,
                    now_unix,
                )?;
                Ok(())
            })();
            return match res {
                Ok(()) => {
                    host::db_commit(&tx)?;
                    Ok(json!({ "mode": "resumed_bid_up", "charged": delta_str }))
                }
                Err(e) => {
                    host::db_rollback_quiet(&tx);
                    Err(e)
                }
            };
        }

        let next_budget = if target_units < old_units {
            Value::String(target_str)
        } else {
            Value::Null
        };
        host::db_execute(
            &format!(
                "UPDATE `{}` SET status = 'active', pause_reason = '', next_daily_budget = ?, updated_at = ? WHERE id = ?",
                schema::table_placements(prefix)
            ),
            json!([next_budget, now_unix, pid]),
            None,
        )?;
        sync_campaign_status(prefix, campaign_id, now_unix, None)?;
        schema::write_log(
            prefix,
            None,
            user_id,
            user_id,
            campaign_id,
            "resume",
            "",
            "",
            &format!("恢复{}展示（当前已付费周期内免重复扣费）", platform_label),
            None,
            now_unix,
        )?;
        return Ok(json!({ "mode": "resumed_in_cycle", "charged": "0" }));
    }

    // Expired cycle -> charge fresh 24h cycle
    let new_spent_str = money::format_units(prev_spent + target_units, config.currency_decimals);
    let new_ends = now_unix + DAY_SECONDS;
    let tx = host::db_begin()?;
    let res = (|| -> Result<(), String> {
        let seq = schema::next_rank_seq(prefix, Some(&tx))?;
        host::db_execute(
            &format!(
                "UPDATE `{}` SET status = 'active', pause_reason = '', auto_renew = 1, currency = ?, daily_budget = ?, next_daily_budget = NULL, total_spent = ?, rank_seq = ?, cycle_started_at = ?, cycle_ends_at = ?, updated_at = ?
                 WHERE id = ?",
                schema::table_placements(prefix)
            ),
            json!([
                config.currency,
                target_str,
                new_spent_str,
                seq,
                now_unix,
                new_ends,
                now_unix,
                pid
            ]),
            Some(&tx),
        )?;
        sync_campaign_status(prefix, campaign_id, now_unix, Some(&tx))?;
        let note = format!("恢复广告投放（{}）：{}", platform_label, title);
        host::currency_deduct(user_id, &config.currency, &target_str, &note, Some(&tx))
            .map_err(|e| e.to_string())?;
        schema::write_log(
            prefix,
            Some(&tx),
            user_id,
            user_id,
            campaign_id,
            "resume_charge",
            &target_str,
            &config.currency,
            &format!("恢复{}并支付新 24h 周期预算", platform_label),
            Some(json!({ "platform": platform, "daily_budget": target_str })),
            now_unix,
        )?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            host::db_commit(&tx)?;
            Ok(json!({ "mode": "resumed_charged", "charged": target_str }))
        }
        Err(e) => {
            host::db_rollback_quiet(&tx);
            Err(e)
        }
    }
}

pub fn handle_placement_action(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    require_active_advertiser(&prefix, user_id)?;

    let config = schema::load_config()?;
    let clock = host::site_clock()?;
    let params = &input["params"];

    let campaign_id: u64 = params["campaign_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["campaign_id"].as_u64())
        .unwrap_or(0);
    let platform = params["platform"].as_str().unwrap_or("").trim();
    let op = params["op"].as_str().unwrap_or("").trim();

    let camp_rows = host::db_query(
        &format!(
            "SELECT id, title, status FROM `{}` WHERE id = ? AND owner_id = ? LIMIT 1",
            schema::table_campaigns(&prefix)
        ),
        json!([campaign_id, user_id]),
        None,
    )?;
    let camp = camp_rows
        .first()
        .ok_or_else(|| "广告不存在或无权操作".to_string())?;
    if camp["status"].as_str() == Some("offline") {
        return Err("该广告已违规下架，无法操作".into());
    }
    let title = camp["title"].as_str().unwrap_or("推广");

    let place_rows = host::db_query(
        &format!(
            "SELECT * FROM `{}` WHERE campaign_id = ? AND platform = ? LIMIT 1",
            schema::table_placements(&prefix)
        ),
        json!([campaign_id, platform]),
        None,
    )?;
    let place = place_rows
        .first()
        .ok_or_else(|| "未找到该版位的投放记录".to_string())?;
    let pid = place["id"].as_u64().unwrap_or(0);
    let platform_label = if platform == "mobile" { "移动端信息流" } else { "PC 信息流" };

    match op {
        "auto_renew_on" | "auto_renew_off" => {
            let next_val = if op == "auto_renew_on" { 1 } else { 0 };
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET auto_renew = ?, updated_at = ? WHERE id = ?",
                    schema::table_placements(&prefix)
                ),
                json!([next_val, clock.now_unix, pid]),
                None,
            )?;
            Ok(json!({ "auto_renew": next_val == 1 }))
        }
        "pause" => {
            host::db_execute(
                &format!(
                    "UPDATE `{}` SET status = 'paused', pause_reason = 'manual', updated_at = ? WHERE id = ? AND status <> 'offline'",
                    schema::table_placements(&prefix)
                ),
                json!([clock.now_unix, pid]),
                None,
            )?;
            sync_campaign_status(&prefix, campaign_id, clock.now_unix, None)?;
            schema::write_log(
                &prefix,
                None,
                user_id,
                user_id,
                campaign_id,
                "pause",
                "",
                "",
                &format!("手动暂停{}展示", platform_label),
                None,
                clock.now_unix,
            )?;
            Ok(json!({ "paused": true }))
        }
        "resume" => resume_single_placement(
            &prefix,
            &config,
            clock.now_unix,
            user_id,
            campaign_id,
            title,
            place,
            None,
        ),
        _ => Err("不支持的操作类型".into()),
    }
}

pub fn handle_update_creative(input: &Value) -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    require_active_advertiser(&prefix, user_id)?;
    let clock = host::site_clock()?;
    let params = &input["params"];

    let campaign_id: u64 = params["campaign_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["campaign_id"].as_u64())
        .unwrap_or(0);

    let camp_rows = host::db_query(
        &format!(
            "SELECT * FROM `{}` WHERE id = ? AND owner_id = ? LIMIT 1",
            schema::table_campaigns(&prefix)
        ),
        json!([campaign_id, user_id]),
        None,
    )?;
    let old = camp_rows
        .first()
        .ok_or_else(|| "广告不存在或无权编辑".to_string())?;
    if old["status"].as_str() == Some("offline") {
        return Err("违规下架的广告不可修改".into());
    }

    let (title, content, link_url, media_id, upload_id, media_url) =
        validate_creative_inputs(&prefix, user_id, params)?;

    let before = json!({
        "title": old["title"].as_str().unwrap_or(""),
        "content": old["content"].as_str().unwrap_or(""),
        "media_url": old["media_url"].as_str().unwrap_or(""),
        "link_url": old["link_url"].as_str().unwrap_or(""),
    });
    let after = json!({
        "title": title,
        "content": content,
        "media_url": media_url,
        "link_url": link_url,
    });

    let camp_tbl = schema::table_campaigns(&prefix);
    host::db_execute(
        &format!(
            "UPDATE `{}` SET title = ?, content = ?, media_id = ?, upload_id = ?, media_url = ?, link_url = ?, updated_at = ?
             WHERE id = ? AND owner_id = ?",
            camp_tbl
        ),
        json!([
            title,
            content,
            media_id,
            upload_id,
            media_url,
            link_url,
            clock.now_unix,
            campaign_id,
            user_id
        ]),
        None,
    )?;

    if old["upload_id"].as_u64().unwrap_or(0) != upload_id {
        let _ = host::call(
            "upload.unbind",
            &json!({
                "biz": "module",
                "target_id": campaign_id,
                "detail": {
                    "module": MODULE_ID,
                    "name": MODULE_NAME,
                    "table": camp_tbl,
                    "key": "id",
                    "column": "media_url",
                }
            }),
        );
        let _ = bind_module_upload(upload_id, &camp_tbl, campaign_id, "media_url");
    }

    schema::write_log(
        &prefix,
        None,
        user_id,
        user_id,
        campaign_id,
        "creative_edit",
        "",
        "",
        &format!("更新广告素材与文案：{}", title),
        Some(json!({ "before": before, "after": after })),
        clock.now_unix,
    )?;

    Ok(json!({ "updated": true }))
}

pub fn handle_billing_tick(input: &Value) -> Result<Value, String> {
    if input
        .pointer("/scheduler/authenticated")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err("仅允许宿主定时调度器调用续费巡检".into());
    }
    let prefix = host::db_prefix()?;
    let config = schema::load_config()?;
    let clock = host::site_clock()?;
    let count = settle_due_placements(&prefix, &config, clock.now_unix, None, 60)?;
    Ok(json!({ "processed": count }))
}
