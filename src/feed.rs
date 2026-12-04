use serde_json::{json, Value};

use crate::host;
use crate::schema::{
    self, EngineConfig, AD_ID_OFFSET,
};

fn query_ranked_feed_ads(
    prefix: &str,
    platform: &str,
    now_unix: i64,
    limit: u32,
) -> Result<Vec<Value>, String> {
    let sql = format!(
        "SELECT p.id AS placement_id, c.title, c.content, c.media_url, c.link_url
         FROM `{}` p
         INNER JOIN `{}` c ON c.id = p.campaign_id
         LEFT JOIN `{}` b ON b.user_id = p.owner_id
         WHERE p.platform = ?
           AND p.status = 'active'
           AND c.status = 'active'
           AND p.cycle_ends_at > ?
           AND c.media_url <> ''
           AND b.user_id IS NULL
         ORDER BY p.daily_budget DESC, p.rank_seq ASC, p.id ASC
         LIMIT {}",
        schema::table_placements(prefix),
        schema::table_campaigns(prefix),
        schema::table_blacklist(prefix),
        limit.clamp(1, 50)
    );
    let rows = host::db_query(&sql, json!([platform, now_unix]), None)?;
    let mut ads = Vec::with_capacity(rows.len());
    for row in rows {
        let pid = row["placement_id"].as_u64().unwrap_or(0);
        let media_url = row["media_url"].as_str().unwrap_or("").trim();
        if pid == 0 || media_url.is_empty() {
            continue;
        }
        ads.push(json!({
            "id": AD_ID_OFFSET + pid,
            "name": row["title"].as_str().unwrap_or("推广"),
            "content": row["content"].as_str().unwrap_or(""),
            "images": [media_url],
            "image_layout": "grid-equal",
            "link_url": row["link_url"].as_str().unwrap_or("#"),
            "link_target": "_blank",
        }));
    }
    Ok(ads)
}

fn merge_feed_config(existing: Option<&Value>, paid_ads: Vec<Value>, config: &EngineConfig) -> Option<Value> {
    if paid_ads.is_empty() {
        return None;
    }
    let mut combined = paid_ads;
    if let Some(orig) = existing {
        if orig["enable"].as_bool() == Some(true) && orig["source"].as_str() == Some("custom") {
            if let Some(arr) = orig["list"].as_array() {
                for item in arr {
                    let id = item["id"].as_u64().unwrap_or(0);
                    if id < AD_ID_OFFSET {
                        combined.push(item.clone());
                    }
                }
            }
        }
    }
    Some(json!({
        "enable": true,
        "source": "custom",
        "interval": config.feed_interval,
        "max": config.feed_max,
        "list": combined,
    }))
}

fn is_mobile_ua(input: &Value) -> bool {
    let ua = input["user_agent"]
        .as_str()
        .or_else(|| input.pointer("/context/user_agent").and_then(Value::as_str))
        .unwrap_or("")
        .to_ascii_lowercase();
    ua.contains("mobile")
        || ua.contains("android")
        || ua.contains("iphone")
        || ua.contains("ipad")
        || ua.contains("harmony")
}

/// Hook for `api.pc.sns.index`: `data.ad_config` is `AdConfig·mod` (`{ feed: FeedAdConfig }`).
pub fn hook_pc_sns_index(input: &Value) -> Result<Value, String> {
    let mut envelope = match input.get("value") {
        Some(v) if v.is_object() => v.clone(),
        _ => return Ok(Value::Null),
    };
    if envelope["code"].as_i64() != Some(1) {
        return Ok(Value::Null);
    }
    let config = schema::load_config()?;
    if !config.pc_enabled {
        return Ok(Value::Null);
    }
    let clock = host::site_clock()?;
    let prefix = host::db_prefix()?;
    let ads = query_ranked_feed_ads(&prefix, "pc", clock.now_unix, 30)?;
    let existing = envelope.pointer("/data/ad_config/feed");
    let Some(merged) = merge_feed_config(existing, ads, &config) else {
        return Ok(Value::Null);
    };

    if let Some(data) = envelope.get_mut("data").and_then(Value::as_object_mut) {
        let ad_cfg = data.entry("ad_config").or_insert_with(|| json!({}));
        if !ad_cfg.is_object() {
            *ad_cfg = json!({});
        }
        ad_cfg["feed"] = merged;
        return Ok(envelope);
    }
    Ok(Value::Null)
}

/// Hook for `api.mb.home.feed` and `api.feed.home`: `data.ad_config` is `AdConfig·widget`.
pub fn hook_home_widget_feed(event: &str, input: &Value) -> Result<Value, String> {
    let mut envelope = match input.get("value") {
        Some(v) if v.is_object() => v.clone(),
        _ => return Ok(Value::Null),
    };
    if envelope["code"].as_i64() != Some(1) {
        return Ok(Value::Null);
    }
    let config = schema::load_config()?;
    let platform = if event == "api.mb.home.feed" || is_mobile_ua(input) {
        "mobile"
    } else {
        // `/api/feed/home` is primarily used by mobile/app component stream, default to mobile unless PC-only
        "mobile"
    };
    if platform == "mobile" && !config.mobile_enabled {
        return Ok(Value::Null);
    }
    if platform == "pc" && !config.pc_enabled {
        return Ok(Value::Null);
    }

    let clock = host::site_clock()?;
    let prefix = host::db_prefix()?;
    let ads = query_ranked_feed_ads(&prefix, platform, clock.now_unix, 30)?;
    let existing = envelope.pointer("/data/ad_config");
    let Some(merged) = merge_feed_config(existing, ads, &config) else {
        return Ok(Value::Null);
    };

    if let Some(data) = envelope.get_mut("data").and_then(Value::as_object_mut) {
        data.insert("ad_config".into(), merged);
        return Ok(envelope);
    }
    Ok(Value::Null)
}

/// Hook for `api.ad.feed`: `data` itself is `FeedAdConfig`.
pub fn hook_api_ad_feed(input: &Value) -> Result<Value, String> {
    let mut envelope = match input.get("value") {
        Some(v) if v.is_object() => v.clone(),
        _ => return Ok(Value::Null),
    };
    if envelope["code"].as_i64() != Some(1) {
        return Ok(Value::Null);
    }
    let config = schema::load_config()?;
    let platform = if is_mobile_ua(input) { "mobile" } else { "pc" };
    if (platform == "pc" && !config.pc_enabled) || (platform == "mobile" && !config.mobile_enabled) {
        return Ok(Value::Null);
    }

    let clock = host::site_clock()?;
    let prefix = host::db_prefix()?;
    let ads = query_ranked_feed_ads(&prefix, platform, clock.now_unix, 30)?;
    let existing = envelope.get("data");
    let Some(merged) = merge_feed_config(existing, ads, &config) else {
        return Ok(Value::Null);
    };
    envelope["data"] = merged;
    Ok(envelope)
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_report_payload(body: Option<&str>, query: Option<&str>) -> Option<(u64, String)> {
    let mut ad_id: Option<u64> = None;
    let mut event_name: Option<String> = None;

    if let Some(b) = body.map(str::trim).filter(|s| !s.is_empty()) {
        if b.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(b) {
                ad_id = v["ad_id"]
                    .as_u64()
                    .or_else(|| v["ad_id"].as_str().and_then(|s| s.parse().ok()));
                event_name = v["event"].as_str().map(|s| s.trim().to_ascii_lowercase());
            }
        } else {
            for pair in b.split('&') {
                let mut kv = pair.splitn(2, '=');
                let k = kv.next().unwrap_or("").trim();
                let v = percent_decode(kv.next().unwrap_or(""));
                if k == "ad_id" {
                    ad_id = v.trim().parse().ok();
                } else if k == "event" {
                    event_name = Some(v.trim().to_ascii_lowercase());
                }
            }
        }
    }

    if (ad_id.is_none() || event_name.is_none()) && query.is_some() {
        for pair in query.unwrap_or("").split('&') {
            let mut kv = pair.splitn(2, '=');
            let k = kv.next().unwrap_or("").trim();
            let v = percent_decode(kv.next().unwrap_or(""));
            if k == "ad_id" && ad_id.is_none() {
                ad_id = v.trim().parse().ok();
            } else if k == "event" && event_name.is_none() {
                event_name = Some(v.trim().to_ascii_lowercase());
            }
        }
    }

    match (ad_id, event_name) {
        (Some(id), Some(ev)) if !ev.is_empty() => Some((id, ev)),
        _ => None,
    }
}

fn should_count_event(placement_id: u64, visitor_key: &str, event: &str, now_unix: i64) -> bool {
    // Show: deduplicate per visitor per minute; Click: deduplicate rapid accidental double-clicks within 5s.
    let bucket = if event == "show" {
        now_unix / 60
    } else {
        now_unix / 5
    };
    let ttl = if event == "show" { "65" } else { "6" };
    let redis_key = format!("usdfan_ad:dedupe:{}:{}:{}:{}", event, placement_id, visitor_key, bucket);
    match host::call(
        "cache.command",
        &json!({
            "command": "SET",
            "keys": [redis_key],
            "args": ["1", "NX", "EX", ttl],
        }),
    ) {
        Ok(reply) => reply.as_str() == Some("OK"),
        // If cache is unavailable, degrade gracefully and allow counting
        Err(_) => true,
    }
}

/// Entry hook for `api.ad.report.before`.
/// Intercepts impressions/clicks for module-managed FeedAds (`ad_id >= AD_ID_OFFSET`),
/// letting native LightSNS ads (`ad_id < AD_ID_OFFSET`) pass through untouched (`Ok(Value::Null)`).
pub fn hook_ad_report_before(input: &Value) -> Result<Value, String> {
    let body = input.pointer("/context/body").and_then(Value::as_str);
    let query = input.pointer("/context/query").and_then(Value::as_str);
    let Some((ad_id, event)) = parse_report_payload(body, query) else {
        return Ok(Value::Null);
    };
    if ad_id < AD_ID_OFFSET {
        return Ok(Value::Null);
    }
    if event != "show" && event != "click" {
        return Ok(json!({ "code": 1, "msg": "ok", "data": { "ok": true } }));
    }

    let placement_id = ad_id - AD_ID_OFFSET;
    let clock = host::site_clock()?;
    let prefix = host::db_prefix()?;
    let rows = host::db_query(
        &format!(
            "SELECT p.id, p.campaign_id, p.owner_id, p.platform
             FROM `{}` p
             INNER JOIN `{}` c ON c.id = p.campaign_id
             WHERE p.id = ? AND p.status = 'active' AND c.status = 'active' AND p.cycle_ends_at > ?",
            schema::table_placements(&prefix),
            schema::table_campaigns(&prefix)
        ),
        json!([placement_id, clock.now_unix]),
        None,
    )?;

    if let Some(row) = rows.first() {
        let user_id = input
            .pointer("/context/user_id")
            .and_then(Value::as_u64)
            .or_else(|| input["user_id"].as_u64())
            .unwrap_or(0);
        let ip = input["client_ip"]
            .as_str()
            .or_else(|| input.pointer("/context/client_ip").and_then(Value::as_str))
            .unwrap_or("0.0.0.0");
        let visitor = if user_id > 0 {
            format!("u{}", user_id)
        } else {
            format!("ip:{}", ip)
        };

        if should_count_event(placement_id, &visitor, &event, clock.now_unix) {
            let (inc_show, inc_click) = if event == "show" { (1_u64, 0_u64) } else { (0_u64, 1_u64) };
            let col = if event == "show" { "shows" } else { "clicks" };
            let sql = format!(
                "INSERT INTO `{}` (placement_id, campaign_id, owner_id, platform, day, shows, clicks)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON DUPLICATE KEY UPDATE {} = {} + 1",
                schema::table_stats(&prefix),
                col,
                col
            );
            let _ = host::db_execute(
                &sql,
                json!([
                    placement_id,
                    row["campaign_id"].as_u64().unwrap_or(0),
                    row["owner_id"].as_u64().unwrap_or(0),
                    row["platform"].as_str().unwrap_or("pc"),
                    clock.today,
                    inc_show,
                    inc_click
                ]),
                None,
            );
        }
    }

    Ok(json!({
        "code": 1,
        "msg": "ok",
        "data": { "ok": true }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_report_payload_json_and_form() {
        let j = parse_report_payload(Some(r#"{"ad_id": 1000000042, "ad_type": "feed", "event": "show"}"#), None);
        assert_eq!(j, Some((1_000_000_042, "show".into())));

        let f = parse_report_payload(Some("ad_type=feed&ad_id=1000000009&event=CLICK"), None);
        assert_eq!(f, Some((1_000_000_009, "click".into())));
    }
}
