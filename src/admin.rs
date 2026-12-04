use std::collections::BTreeMap;
use serde_json::{json, Value};

use crate::bidding;
use crate::host;
use crate::money;
use crate::schema;

fn require_admin(input: &Value) -> Result<u64, String> {
    if input["is_admin"].as_bool() != Some(true) {
        return Err("仅管理员可执行此操作".into());
    }
    Ok(input["user_id"].as_u64().unwrap_or(0))
}

pub fn handle_admin_campaigns(input: &Value) -> Result<Value, String> {
    let _ = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let config = schema::load_config()?;
    let clock = host::site_clock()?;
    let _ = bidding::settle_due_placements(&prefix, &config, clock.now_unix, None, 30);

    let params = &input["params"];
    let page = params["page"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1)
        .max(1);
    let per_page = 15_u64;
    let status_filter = params["status"].as_str().unwrap_or("all").trim();
    let platform_filter = params["platform"].as_str().unwrap_or("all").trim();
    let keyword = params["keyword"].as_str().unwrap_or("").trim();

    let mut where_sql = String::from("WHERE 1=1");
    let mut query_params: Vec<Value> = Vec::new();

    if matches!(status_filter, "active" | "paused" | "offline") {
        where_sql.push_str(" AND c.status = ?");
        query_params.push(json!(status_filter));
    }
    if matches!(platform_filter, "pc" | "mobile") {
        where_sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM `{}` p WHERE p.campaign_id = c.id AND p.platform = ?)",
            schema::table_placements(&prefix)
        ));
        query_params.push(json!(platform_filter));
    }
    if !keyword.is_empty() {
        if let Ok(uid) = keyword.trim_start_matches('#').parse::<u64>() {
            where_sql.push_str(" AND (c.owner_id = ? OR c.id = ? OR c.title LIKE ?)");
            query_params.push(json!(uid));
            query_params.push(json!(uid));
            query_params.push(json!(format!("%{}%", keyword)));
        } else {
            where_sql.push_str(" AND (c.title LIKE ? OR c.content LIKE ? OR c.link_url LIKE ?)");
            let pat = format!("%{}%", keyword);
            query_params.push(json!(pat.clone()));
            query_params.push(json!(pat.clone()));
            query_params.push(json!(pat));
        }
    }

    let count_rows = host::db_query(
        &format!(
            "SELECT COUNT(*) AS total FROM `{}` c {}",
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
            "SELECT c.* FROM `{}` c {} ORDER BY FIELD(c.status, 'active', 'paused', 'offline'), c.id DESC LIMIT {} OFFSET {}",
            schema::table_campaigns(&prefix),
            where_sql,
            per_page,
            offset
        ),
        Value::Array(query_params),
        None,
    )?;

    let (market, rank_map) = bidding::build_market_snapshot(&prefix, &config, clock.now_unix)?;
    let items = bidding::decorate_campaigns(&prefix, &config, clock.now_unix, rows, &rank_map, true)?;

    // Summary KPIs
    let summary_rows = host::db_query(
        &format!(
            "SELECT
                (SELECT COUNT(*) FROM `{}` WHERE status = 'active') AS active_campaigns,
                (SELECT COUNT(*) FROM `{}`) AS blacklisted_users,
                (SELECT COALESCE(SUM(total_spent), 0) FROM `{}`) AS cumulative_revenue",
            schema::table_campaigns(&prefix),
            schema::table_blacklist(&prefix),
            schema::table_placements(&prefix)
        ),
        json!([]),
        None,
    )?;
    let sum_row = summary_rows.first().cloned().unwrap_or_else(|| json!({}));
    let rev_raw = match &sum_row["cumulative_revenue"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => "0".to_string(),
    };
    let rev_units = money::parse_db_units(&rev_raw, config.currency_decimals);

    Ok(json!({
        "items": items,
        "page": current_page,
        "pages": pages,
        "total": total,
        "market": market,
        "summary": {
            "active_campaigns": sum_row["active_campaigns"].as_u64().unwrap_or(0),
            "blacklisted_users": sum_row["blacklisted_users"].as_u64().unwrap_or(0),
            "cumulative_revenue": money::format_units(rev_units, config.currency_decimals),
            "currency_name": config.currency_name,
        }
    }))
}

pub fn handle_admin_config(input: &Value) -> Result<Value, String> {
    let _ = require_admin(input)?;
    let config = schema::load_config()?;
    let currencies: Vec<Value> = config
        .currencies
        .iter()
        .map(|c| {
            json!({
                "key": c.key,
                "name": c.name,
                "enabled": c.enabled,
                "decimals": c.decimals,
            })
        })
        .collect();

    Ok(json!({
        "currency": config.currency,
        "currency_name": config.currency_name,
        "currency_decimals": config.currency_decimals,
        "pc_enabled": config.pc_enabled,
        "mobile_enabled": config.mobile_enabled,
        "pc_min_budget": config.pc_min_budget,
        "mobile_min_budget": config.mobile_min_budget,
        "feed_interval": config.feed_interval,
        "feed_max": config.feed_max,
        "max_image_mb": config.max_image_mb,
        "currencies": currencies,
    }))
}

pub fn handle_save_config(input: &Value) -> Result<Value, String> {
    let admin_id = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let clock = host::site_clock()?;
    let currencies = host::list_currencies()?;
    let params = &input["params"];

    let currency_key = params["currency"].as_str().unwrap_or("").trim();
    let chosen = currencies
        .iter()
        .find(|c| c.key == currency_key && c.enabled)
        .ok_or_else(|| "请选择主程序已启用的结算币种".to_string())?;

    // Prevent switching currency while active placements in another currency exist
    let other_active = host::db_query(
        &format!(
            "SELECT COUNT(*) AS cnt FROM `{}` WHERE status = 'active' AND cycle_ends_at > ? AND currency <> ?",
            schema::table_placements(&prefix)
        ),
        json!([clock.now_unix, chosen.key]),
        None,
    )?;
    if other_active
        .first()
        .and_then(|r| r["cnt"].as_u64())
        .unwrap_or(0)
        > 0
    {
        return Err("当前仍有使用原币种投放中的广告，请先等待其结束或下架后再切换结算币种".into());
    }

    let decimals = chosen.decimals.min(4);
    let pc_units = money::parse_units(params["pc_min_budget"].as_str().unwrap_or(""), decimals)
        .map_err(|e| format!("PC 最低起投日预算无效：{}", e))?;
    let mobile_units =
        money::parse_units(params["mobile_min_budget"].as_str().unwrap_or(""), decimals)
            .map_err(|e| format!("移动端最低起投日预算无效：{}", e))?;
    if pc_units <= 0 || mobile_units <= 0 {
        return Err("最低起投日预算必须大于 0".into());
    }

    let pc_enabled = matches!(params["pc_enabled"].as_str(), Some("1" | "true" | "on"));
    let mobile_enabled = matches!(params["mobile_enabled"].as_str(), Some("1" | "true" | "on"));

    let feed_interval = params["feed_interval"]
        .as_str()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(5);
    if !(1..=50).contains(&feed_interval) {
        return Err("信息流插入间隔须在 1 到 50 条之间".into());
    }

    let feed_max = params["feed_max"]
        .as_str()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(5);
    if !(1..=20).contains(&feed_max) {
        return Err("单屏最大广告条数须在 1 到 20 条之间".into());
    }

    let max_image_mb = params["max_image_mb"]
        .as_str()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10);
    if !(1..=50).contains(&max_image_mb) {
        return Err("素材图片上限须在 1 到 50 MB 之间".into());
    }

    let pc_min_str = money::format_units(pc_units, decimals);
    let mobile_min_str = money::format_units(mobile_units, decimals);

    let payload = json!({
        "currency": chosen.key,
        "pc_enabled": pc_enabled,
        "mobile_enabled": mobile_enabled,
        "pc_min_budget": pc_min_str,
        "mobile_min_budget": mobile_min_str,
        "feed_interval": feed_interval,
        "feed_max": feed_max,
        "max_image_mb": max_image_mb,
    });

    host::call(
        "options.module.set",
        &json!({
            "key": "usdfan_ad_engine",
            "value": payload,
        }),
    )?;

    schema::write_log(
        &prefix,
        None,
        admin_id,
        0,
        0,
        "config_save",
        "",
        &chosen.key,
        &format!(
            "更新版位与竞价设置（币种：{}，PC 底价：{}，移动底价：{}）",
            chosen.name, pc_min_str, mobile_min_str
        ),
        Some(payload),
        clock.now_unix,
    )?;

    Ok(json!({ "saved": true }))
}

pub fn handle_ban_user(input: &Value) -> Result<Value, String> {
    let admin_id = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let clock = host::site_clock()?;
    let params = &input["params"];

    let target_uid: u64 = params["target_user_id"]
        .as_str()
        .and_then(|s| s.trim().trim_start_matches('#').parse().ok())
        .or_else(|| params["target_user_id"].as_u64())
        .unwrap_or(0);
    if target_uid == 0 {
        return Err("请提供有效的目标用户 UID".into());
    }
    if target_uid == admin_id {
        return Err("不能将当前管理员自己加入黑名单".into());
    }

    // Verify user exists in host if possible (unless already has campaigns)
    let campaign_id: u64 = params["campaign_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["campaign_id"].as_u64())
        .unwrap_or(0);

    let reason = params["reason"].as_str().unwrap_or("").trim();
    if reason.is_empty() {
        return Err("请填写违规原因或拉黑说明".into());
    }
    if reason.chars().count() > 500 {
        return Err("拉黑原因最多 500 个字符".into());
    }

    host::db_execute(
        &format!(
            "INSERT INTO `{}` (user_id, reason, operator_id, created_at)
             VALUES (?, ?, ?, ?)
             ON DUPLICATE KEY UPDATE reason = VALUES(reason), operator_id = VALUES(operator_id), created_at = VALUES(created_at)",
            schema::table_blacklist(&prefix)
        ),
        json!([target_uid, reason, admin_id, clock.now_unix]),
        None,
    )?;

    // Immediately take down ALL campaigns & placements owned by this UID (no refund)
    let (affected_campaigns, _) = host::db_execute(
        &format!(
            "UPDATE `{}` SET status = 'offline', offline_reason = ?, updated_at = ? WHERE owner_id = ?",
            schema::table_campaigns(&prefix)
        ),
        json!([reason, clock.now_unix, target_uid]),
        None,
    )?;

    host::db_execute(
        &format!(
            "UPDATE `{}` SET status = 'offline', pause_reason = 'blacklisted', auto_renew = 0, updated_at = ? WHERE owner_id = ?",
            schema::table_placements(&prefix)
        ),
        json!([clock.now_unix, target_uid]),
        None,
    )?;

    schema::write_log(
        &prefix,
        None,
        admin_id,
        target_uid,
        campaign_id,
        "ban_user",
        "",
        "",
        &format!("永久拉黑用户 #{} 并下架名下全部广告：{}", target_uid, reason),
        Some(json!({
            "target_user_id": target_uid,
            "reason": reason,
            "affected_campaigns": affected_campaigns,
        })),
        clock.now_unix,
    )?;

    host::send_notice_quiet(
        target_uid,
        &format!(
            "因违反广告投放规范（{}），您名下的广告已全部下架且已永久限制使用广告中心，已扣当期费用不予退还。",
            reason
        ),
        "/",
    );

    Ok(json!({ "banned": true, "target_user_id": target_uid }))
}

pub fn handle_unban_user(input: &Value) -> Result<Value, String> {
    let admin_id = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let clock = host::site_clock()?;
    let target_uid: u64 = input
        .pointer("/params/target_user_id")
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse().ok())
        .or_else(|| input.pointer("/params/target_user_id").and_then(Value::as_u64))
        .unwrap_or(0);
    if target_uid == 0 {
        return Err("无效的用户 UID".into());
    }

    host::db_execute(
        &format!(
            "DELETE FROM `{}` WHERE user_id = ?",
            schema::table_blacklist(&prefix)
        ),
        json!([target_uid]),
        None,
    )?;

    schema::write_log(
        &prefix,
        None,
        admin_id,
        target_uid,
        0,
        "unban_user",
        "",
        "",
        &format!("解除用户 #{} 的广告黑名单限制", target_uid),
        None,
        clock.now_unix,
    )?;

    Ok(json!({ "unbanned": true }))
}

pub fn handle_blacklist_list(input: &Value) -> Result<Value, String> {
    let _ = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let params = &input["params"];
    let page = params["page"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1)
        .max(1);
    let per_page = 20_u64;
    let keyword = params["keyword"].as_str().unwrap_or("").trim();

    let mut where_sql = String::new();
    let mut q_params = Vec::new();
    if !keyword.is_empty() {
        if let Ok(uid) = keyword.trim_start_matches('#').parse::<u64>() {
            where_sql = String::from("WHERE user_id = ? OR reason LIKE ?");
            q_params.push(json!(uid));
            q_params.push(json!(format!("%{}%", keyword)));
        } else {
            where_sql = String::from("WHERE reason LIKE ?");
            q_params.push(json!(format!("%{}%", keyword)));
        }
    }

    let count_rows = host::db_query(
        &format!(
            "SELECT COUNT(*) AS total FROM `{}` {}",
            schema::table_blacklist(&prefix),
            where_sql
        ),
        Value::Array(q_params.clone()),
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
            "SELECT * FROM `{}` {} ORDER BY created_at DESC LIMIT {} OFFSET {}",
            schema::table_blacklist(&prefix),
            where_sql,
            per_page,
            offset
        ),
        Value::Array(q_params),
        None,
    )?;

    let mut uids = Vec::new();
    for r in &rows {
        if let Some(u) = r["user_id"].as_u64() {
            uids.push(u);
        }
        if let Some(op) = r["operator_id"].as_u64() {
            uids.push(op);
        }
    }
    let user_map = host::fetch_users_map(&uids);

    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let uid = r["user_id"].as_u64().unwrap_or(0);
            let op_id = r["operator_id"].as_u64().unwrap_or(0);
            json!({
                "user_id": uid,
                "user": user_map.get(&uid).cloned().unwrap_or(Value::Null),
                "reason": r["reason"].as_str().unwrap_or(""),
                "operator_id": op_id,
                "operator": user_map.get(&op_id).cloned().unwrap_or(Value::Null),
                "created_at": r["created_at"].as_i64().unwrap_or(0),
            })
        })
        .collect();

    Ok(json!({
        "items": items,
        "page": current_page,
        "pages": pages,
        "total": total,
    }))
}

pub fn handle_audit_logs(input: &Value) -> Result<Value, String> {
    let _ = require_admin(input)?;
    let prefix = host::db_prefix()?;
    let params = &input["params"];
    let page = params["page"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1)
        .max(1);
    let per_page = 20_u64;
    let action_filter = params["log_action"].as_str().unwrap_or("all").trim();

    let mut where_sql = String::new();
    let mut q_params = Vec::new();
    if !action_filter.is_empty() && action_filter != "all" {
        where_sql = String::from("WHERE action = ?");
        q_params.push(json!(action_filter));
    }

    let count_rows = host::db_query(
        &format!(
            "SELECT COUNT(*) AS total FROM `{}` {}",
            schema::table_logs(&prefix),
            where_sql
        ),
        Value::Array(q_params.clone()),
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
            "SELECT * FROM `{}` {} ORDER BY id DESC LIMIT {} OFFSET {}",
            schema::table_logs(&prefix),
            where_sql,
            per_page,
            offset
        ),
        Value::Array(q_params),
        None,
    )?;

    let mut uids = Vec::new();
    for r in &rows {
        if let Some(a) = r["actor_id"].as_u64() {
            uids.push(a);
        }
        if let Some(t) = r["target_user_id"].as_u64() {
            uids.push(t);
        }
    }
    let user_map = host::fetch_users_map(&uids);

    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let actor_id = r["actor_id"].as_u64().unwrap_or(0);
            let target_id = r["target_user_id"].as_u64().unwrap_or(0);
            let detail = match &r["detail_json"] {
                Value::String(s) if !s.trim().is_empty() => {
                    serde_json::from_str::<Value>(s).unwrap_or(Value::Null)
                }
                v if v.is_object() => v.clone(),
                _ => Value::Null,
            };
            json!({
                "id": r["id"].as_u64().unwrap_or(0),
                "actor_id": actor_id,
                "actor": user_map.get(&actor_id).cloned().unwrap_or(Value::Null),
                "target_user_id": target_id,
                "target_user": user_map.get(&target_id).cloned().unwrap_or(Value::Null),
                "campaign_id": r["campaign_id"].as_u64().unwrap_or(0),
                "action": r["action"].as_str().unwrap_or(""),
                "amount": r["amount"].as_str().unwrap_or(""),
                "currency": r["currency"].as_str().unwrap_or(""),
                "summary": r["summary"].as_str().unwrap_or(""),
                "detail": detail,
                "created_at": r["created_at"].as_i64().unwrap_or(0),
            })
        })
        .collect();

    Ok(json!({
        "items": items,
        "page": current_page,
        "pages": pages,
        "total": total,
    }))
}

// ── Civil Date Arithmetic (Howard Hinnant algorithm, zero external deps) ──

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<&str> = s.trim().split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i32 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let d: u32 = parts[2].parse().ok()?;
    if !(1970..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = ymd_to_days(y, m, d);
    let check = days_to_ymd(days);
    if check != (y, m, d) {
        return None;
    }
    Some((y, m, d))
}

fn ymd_to_days(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn days_to_ymd(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

fn fmt_ymd(y: i32, m: u32, d: u32) -> String {
    format!("{:04}-{:02}-{:02}", y, m, d)
}

fn bucket_key_for_days(days: i64, grain: &str) -> String {
    match grain {
        "week" => {
            // 1970-01-01 (days = 0) was Thursday (offset 3 from Monday)
            let dow_mon0 = (days + 3).rem_euclid(7);
            let mon = days - dow_mon0;
            let (y, m, d) = days_to_ymd(mon);
            fmt_ymd(y, m, d)
        }
        "month" => {
            let (y, m, _) = days_to_ymd(days);
            fmt_ymd(y, m, 1)
        }
        _ => {
            let (y, m, d) = days_to_ymd(days);
            fmt_ymd(y, m, d)
        }
    }
}

pub fn handle_statistics(input: &Value) -> Result<Value, String> {
    let user_id = input["user_id"].as_u64().unwrap_or(0);
    if user_id == 0 {
        return Err("请先登录".into());
    }
    let is_admin = input["is_admin"].as_bool().unwrap_or(false);
    let prefix = host::db_prefix()?;
    let clock = host::site_clock()?;
    let params = &input["params"];

    let grain = match params["grain"].as_str().unwrap_or("day") {
        "week" => "week",
        "month" => "month",
        _ => "day",
    };
    let platform = match params["platform"].as_str().unwrap_or("all") {
        "pc" => "pc",
        "mobile" => "mobile",
        _ => "all",
    };
    let scope_all = is_admin && params["scope"].as_str() == Some("all");
    let campaign_id: u64 = params["campaign_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| params["campaign_id"].as_u64())
        .unwrap_or(0);
    let keyword = params["keyword"].as_str().unwrap_or("").trim();

    let today_ymd = parse_ymd(&clock.today).unwrap_or((2026, 12, 4));
    let today_days = ymd_to_days(today_ymd.0, today_ymd.1, today_ymd.2);

    let end_days = params["end"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_ymd(s).ok_or_else(|| "结束日期格式无效，应为 YYYY-MM-DD".to_string()))
        .transpose()?
        .map(|(y, m, d)| ymd_to_days(y, m, d))
        .unwrap_or(today_days);

    let start_days = params["start"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_ymd(s).ok_or_else(|| "开始日期格式无效，应为 YYYY-MM-DD".to_string()))
        .transpose()?
        .map(|(y, m, d)| ymd_to_days(y, m, d))
        .unwrap_or(end_days - 29);

    if end_days < start_days {
        return Err("结束日期不能早于开始日期".into());
    }
    if end_days - start_days > 365 {
        return Err("单次最多查询 366 天的数据".into());
    }

    let (sy, sm, sd) = days_to_ymd(start_days);
    let (ey, em, ed) = days_to_ymd(end_days);
    let start_str = fmt_ymd(sy, sm, sd);
    let end_str = fmt_ymd(ey, em, ed);

    // Fetch selectable campaigns for dropdown
    let mut camp_where = String::from("WHERE 1=1");
    let mut camp_params = Vec::new();
    if !scope_all {
        camp_where.push_str(" AND owner_id = ?");
        camp_params.push(json!(user_id));
    }
    if !keyword.is_empty() {
        camp_where.push_str(" AND title LIKE ?");
        camp_params.push(json!(format!("%{}%", keyword)));
    }
    let camp_rows = host::db_query(
        &format!(
            "SELECT id, title FROM `{}` {} ORDER BY id DESC LIMIT 100",
            schema::table_campaigns(&prefix),
            camp_where
        ),
        Value::Array(camp_params),
        None,
    )?;
    let campaigns_list: Vec<Value> = camp_rows
        .into_iter()
        .map(|r| {
            json!({
                "id": r["id"].as_u64().unwrap_or(0),
                "title": r["title"].as_str().unwrap_or(""),
            })
        })
        .collect();

    // Query stats_daily
    let mut stat_where = String::from("WHERE s.day >= ? AND s.day <= ?");
    let mut stat_params: Vec<Value> = vec![json!(start_str.clone()), json!(end_str.clone())];
    if !scope_all {
        stat_where.push_str(" AND s.owner_id = ?");
        stat_params.push(json!(user_id));
    }
    if platform != "all" {
        stat_where.push_str(" AND s.platform = ?");
        stat_params.push(json!(platform));
    }
    if campaign_id > 0 {
        stat_where.push_str(" AND s.campaign_id = ?");
        stat_params.push(json!(campaign_id));
    }
    if !keyword.is_empty() {
        stat_where.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM `{}` c WHERE c.id = s.campaign_id AND c.title LIKE ?)",
            schema::table_campaigns(&prefix)
        ));
        stat_params.push(json!(format!("%{}%", keyword)));
    }

    let rows = host::db_query(
        &format!(
            "SELECT s.day, SUM(s.shows) AS shows, SUM(s.clicks) AS clicks
             FROM `{}` s
             {}
             GROUP BY s.day
             ORDER BY s.day ASC",
            schema::table_stats(&prefix),
            stat_where
        ),
        Value::Array(stat_params),
        None,
    )?;

    let mut buckets: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for d in start_days..=end_days {
        let key = bucket_key_for_days(d, grain);
        buckets.entry(key).or_insert((0, 0));
    }

    let mut total_shows = 0_u64;
    let mut total_clicks = 0_u64;

    for r in rows {
        let day_s = r["day"].as_str().unwrap_or("");
        let Some((y, m, d)) = parse_ymd(day_s) else {
            continue;
        };
        let key = bucket_key_for_days(ymd_to_days(y, m, d), grain);
        let sh = r["shows"]
            .as_u64()
            .or_else(|| r["shows"].as_str().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        let cl = r["clicks"]
            .as_u64()
            .or_else(|| r["clicks"].as_str().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        total_shows += sh;
        total_clicks += cl;
        let entry = buckets.entry(key).or_insert((0, 0));
        entry.0 += sh;
        entry.1 += cl;
    }

    let points: Vec<Value> = buckets
        .into_iter()
        .map(|(date, (sh, cl))| {
            let ctr = if sh > 0 {
                Some((cl as f64) * 100.0 / (sh as f64))
            } else {
                None
            };
            json!({
                "date": date,
                "show": sh,
                "click": cl,
                "ctr": ctr,
            })
        })
        .collect();

    Ok(json!({
        "grain": grain,
        "platform": platform,
        "scope": if scope_all { "all" } else { "mine" },
        "start": start_str,
        "end": end_str,
        "campaign_id": campaign_id,
        "campaigns": campaigns_list,
        "show": total_shows,
        "click": total_clicks,
        "points": points,
    }))
}
