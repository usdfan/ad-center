pub mod admin;
pub mod bidding;
pub mod feed;
pub mod host;
pub mod money;
pub mod schema;
pub mod updater;

use serde_json::{json, Value};

#[cfg(target_arch = "wasm32")]
pub mod wasm_entry {
    wit_bindgen::generate!({ path: "wit", world: "runtime" });

    struct Module;

    impl exports::lightsns::module::guest::Guest for Module {
        fn handle(event: String, input: String) -> Result<String, String> {
            super::handle_event(&event, &input)
        }
    }

    export!(Module);

    pub fn raw_host_call(operation: &str, input: &str) -> Result<String, String> {
        lightsns::module::host::call(operation, input)
    }
}

pub fn handle_event(event: &str, raw_input: &str) -> Result<String, String> {
    let input: Value = if raw_input.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw_input).map_err(|e| format!("模块入参 JSON 解析失败：{}", e))?
    };
    let output = dispatch(event, &input)?;
    serde_json::to_string(&output).map_err(|e| format!("模块出参 JSON 序列化失败：{}", e))
}

fn on_activate() -> Result<Value, String> {
    let prefix = host::db_prefix()?;
    schema::ensure_tables(&prefix)?;

    for hook_name in schema::REGISTERED_HOOKS {
        let _ = host::call("hook.on", &json!({ "hook": hook_name }));
    }

    host::call(
        "task.define",
        &json!({
            "name": schema::TASK_BILLING_TICK,
            "title": "竞价广告24h自动续费巡检",
            "schedule": { "kind": "interval", "seconds": 60 },
            "payload": {}
        }),
    )?;

    Ok(Value::Null)
}

fn on_deactivate() -> Result<Value, String> {
    for hook_name in schema::REGISTERED_HOOKS {
        let _ = host::call("hook.off", &json!({ "hook": hook_name }));
    }
    let _ = host::call(
        "task.delete",
        &json!({ "name": schema::TASK_BILLING_TICK }),
    );
    Ok(Value::Null)
}

pub fn dispatch(event: &str, input: &Value) -> Result<Value, String> {
    match event {
        "install" | "update" | "enable" => on_activate(),
        "disable" | "uninstall" => on_deactivate(),

        // Feed injection & impression/click reporting hooks
        "api.pc.sns.index" => feed::hook_pc_sns_index(input),
        "api.mb.home.feed" | "api.feed.home" => feed::hook_home_widget_feed(event, input),
        "api.ad.feed" => feed::hook_api_ad_feed(input),
        "api.ad.report.before" => feed::hook_ad_report_before(input),

        // Scheduled 24h billing cycle tick
        schema::TASK_BILLING_TICK => bidding::handle_billing_tick(input),

        // Advertiser workbench actions
        "init" => bidding::handle_init(input),
        "upload_media" => bidding::handle_upload_media(input),
        "create_campaign" => bidding::handle_create_campaign(input),
        "my_campaigns" => bidding::handle_my_campaigns(input),
        "update_bid" => bidding::handle_update_bid(input),
        "placement_action" => bidding::handle_placement_action(input),
        "update_creative" => bidding::handle_update_creative(input),
        "statistics" => admin::handle_statistics(input),

        // Admin actions
        "admin_campaigns" => admin::handle_admin_campaigns(input),
        "admin_config" => admin::handle_admin_config(input),
        "save_config" => admin::handle_save_config(input),
        "ban_user" => admin::handle_ban_user(input),
        "unban_user" => admin::handle_unban_user(input),
        "blacklist_list" => admin::handle_blacklist_list(input),
        "audit_logs" => admin::handle_audit_logs(input),

        // Admin panel & GitHub online updater
        "admin.page" => updater::handle_admin_page(input),
        "check_update" => updater::handle_check_update(input),
        "fetch_update_package" => updater::handle_fetch_update_package(input),

        other => Err(format!("未知的广告中心事件：{}", other)),
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::host::{set_mock_host, HostError};

    #[test]
    fn test_pc_sns_hook_injects_ranked_ads_ahead_of_native() {
        set_mock_host(|op, input| match op {
            "options.module.get" => Ok(json!({
                "usdfan_ad_engine": {
                    "currency": "money",
                    "pc_enabled": true,
                    "mobile_enabled": true,
                    "pc_min_budget": "5.00",
                    "mobile_min_budget": "5.00",
                    "feed_interval": 4,
                    "feed_max": 3
                }
            })),
            "currency.list" => Ok(json!([
                { "key": "money", "name": "USD", "enabled": true, "decimals": 2 }
            ])),
            "site.info" => Ok(json!({
                "now_unix": 1_700_000_000_i64,
                "today": "2026-12-04",
                "name": "usd.fan"
            })),
            "db.prefix" => Ok(json!("ls_")),
            "db.query" => {
                let sql = input["sql"].as_str().unwrap_or("");
                assert!(sql.contains("ORDER BY p.daily_budget DESC, p.rank_seq ASC"));
                Ok(json!([
                    {
                        "placement_id": 12,
                        "title": "Top Bidder Card",
                        "content": "Best USD card",
                        "media_url": "https://usd.fan/a.webp",
                        "link_url": "https://usd.fan/card"
                    },
                    {
                        "placement_id": 8,
                        "title": "Second Bidder",
                        "content": "Low fee",
                        "media_url": "https://usd.fan/b.webp",
                        "link_url": "https://usd.fan/b"
                    }
                ]))
            }
            _ => Err(HostError {
                code: "UNSUPPORTED".into(),
                message: op.into(),
            }),
        });

        let hook_input = json!({
            "hook": "api.pc.sns.index",
            "value": {
                "code": 1,
                "msg": "ok",
                "data": {
                    "ad_config": {
                        "feed": {
                            "enable": true,
                            "source": "custom",
                            "interval": 6,
                            "max": 2,
                            "list": [
                                { "id": 7, "name": "House Ad", "content": "Native", "images": ["https://usd.fan/n.webp"], "image_layout": "grid-equal", "link_url": "https://usd.fan", "link_target": "_blank" }
                            ]
                        }
                    }
                }
            }
        });

        let out = dispatch("api.pc.sns.index", &hook_input).unwrap();
        let list = out.pointer("/data/ad_config/feed/list").unwrap().as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["id"], 1_000_000_012_u64);
        assert_eq!(list[0]["name"], "Top Bidder Card");
        assert_eq!(list[1]["id"], 1_000_000_008_u64);
        assert_eq!(list[2]["id"], 7); // Native house ad preserved after paid bidders
    }

    #[test]
    fn test_ad_report_hook_passes_through_native_and_intercepts_module_ad() {
        let recorded = std::rc::Rc::new(std::cell::RefCell::new(0_u64));
        let recorded_clone = recorded.clone();

        set_mock_host(move |op, _input| match op {
            "site.info" => Ok(json!({ "now_unix": 1_700_000_100_i64, "today": "2026-12-04", "name": "usd.fan" })),
            "db.prefix" => Ok(json!("ls_")),
            "db.query" => Ok(json!([
                { "id": 42, "campaign_id": 9, "owner_id": 3, "platform": "pc" }
            ])),
            "cache.command" => Ok(json!("OK")),
            "db.execute" => {
                *recorded_clone.borrow_mut() += 1;
                Ok(json!({ "affected": 1, "last_insert_id": 0 }))
            }
            _ => Err(HostError { code: "UNSUPPORTED".into(), message: op.into() }),
        });

        // 1. Native ad id (< 1_000_000_000) -> returns Null so LightSNS handles it
        let native_res = dispatch(
            "api.ad.report.before",
            &json!({
                "user_id": 5,
                "client_ip": "1.2.3.4",
                "context": { "body": r#"{"ad_id": 15, "ad_type": "feed", "event": "show"}"# }
            }),
        )
        .unwrap();
        assert!(native_res.is_null());
        assert_eq!(*recorded.borrow(), 0);

        // 2. Module ad id (>= 1_000_000_000) -> intercepted & counted!
        let mod_res = dispatch(
            "api.ad.report.before",
            &json!({
                "user_id": 5,
                "client_ip": "1.2.3.4",
                "context": { "body": r#"{"ad_id": 1000000042, "ad_type": "feed", "event": "click"}"# }
            }),
        )
        .unwrap();
        assert_eq!(mod_res["code"], 1);
        assert_eq!(*recorded.borrow(), 1);
    }

    #[test]
    fn test_create_campaign_charges_dual_slots_and_blocks_blacklisted_uid() {
        let charged_amounts = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let charged_clone = charged_amounts.clone();
        let is_banned = std::rc::Rc::new(std::cell::Cell::new(false));
        let is_banned_clone = is_banned.clone();

        set_mock_host(move |op, input| match op {
            "db.prefix" => Ok(json!("ls_")),
            "options.module.get" => Ok(json!({
                "usdfan_ad_engine": {
                    "currency": "money",
                    "pc_enabled": true,
                    "mobile_enabled": true,
                    "pc_min_budget": "5.00",
                    "mobile_min_budget": "8.00"
                }
            })),
            "currency.list" => Ok(json!([
                { "key": "money", "name": "USD", "enabled": true, "decimals": 2 }
            ])),
            "site.info" => Ok(json!({ "now_unix": 1_700_000_000_i64, "today": "2026-12-04", "name": "usd.fan" })),
            "db.query" => {
                let sql = input["sql"].as_str().unwrap_or("");
                if sql.contains("usdfan_ad_blacklist") {
                    if is_banned_clone.get() {
                        Ok(json!([{ "user_id": 77, "reason": "钓鱼诈骗", "created_at": 1_700_000_000 }]))
                    } else {
                        Ok(json!([]))
                    }
                } else if sql.contains("request_key") {
                    Ok(json!([]))
                } else if sql.contains("usdfan_ad_media") {
                    Ok(json!([{ "id": 3, "upload_id": 88, "url": "https://usd.fan/ad.webp" }]))
                } else if sql.contains("usdfan_ad_seq") {
                    Ok(json!([{ "val": 10 }]))
                } else {
                    Ok(json!([]))
                }
            }
            "db.begin" => Ok(json!({ "tx": "tx_1" })),
            "db.execute" => Ok(json!({ "affected": 1, "last_insert_id": 101 })),
            "currency.add" => {
                charged_clone.borrow_mut().push(input["amount"].as_str().unwrap_or("").to_string());
                Ok(json!({ "balance": "100.00" }))
            }
            "db.commit" | "upload.bind" => Ok(Value::Null),
            _ => Err(HostError { code: "UNSUPPORTED".into(), message: op.into() }),
        });

        let res = dispatch(
            "create_campaign",
            &json!({
                "user_id": 77,
                "is_admin": false,
                "params": {
                    "request_key": "rk-001",
                    "title": "USD Card Promo",
                    "content": "0 fee virtual card",
                    "link_url": "https://usd.fan/topic/1",
                    "media_id": "3",
                    "pc_enabled": "1",
                    "pc_budget": "12.50",
                    "mobile_enabled": "1",
                    "mobile_budget": "17.50"
                }
            }),
        )
        .unwrap();
        assert_eq!(res["campaign_id"], 101);
        assert_eq!(res["charged"], "30.00");
        assert_eq!(charged_amounts.borrow().as_slice(), &["-30.00"]);

        // Once blacklisted, creation must be immediately rejected
        is_banned.set(true);
        let err = dispatch(
            "create_campaign",
            &json!({
                "user_id": 77,
                "is_admin": false,
                "params": {
                    "request_key": "rk-002",
                    "title": "Scam",
                    "content": "",
                    "link_url": "https://scam.example",
                    "media_id": "3",
                    "pc_enabled": "1",
                    "pc_budget": "50.00"
                }
            }),
        )
        .unwrap_err();
        assert!(err.contains("永久限制"));
    }

    #[test]
    fn test_billing_tick_auto_pauses_and_notifies_on_insufficient_balance() {
        let paused_flag = std::rc::Rc::new(std::cell::Cell::new(false));
        let paused_clone = paused_flag.clone();
        let notified_flag = std::rc::Rc::new(std::cell::Cell::new(false));
        let notified_clone = notified_flag.clone();

        set_mock_host(move |op, input| match op {
            "db.prefix" => Ok(json!("ls_")),
            "options.module.get" => Ok(json!({
                "usdfan_ad_engine": {
                    "currency": "money",
                    "pc_enabled": true,
                    "mobile_enabled": true,
                    "pc_min_budget": "5.00",
                    "mobile_min_budget": "5.00"
                }
            })),
            "currency.list" => Ok(json!([
                { "key": "money", "name": "USD", "enabled": true, "decimals": 2 }
            ])),
            "site.info" => Ok(json!({ "now_unix": 1_700_086_500_i64, "today": "2026-12-05", "name": "usd.fan" })),
            "db.query" => {
                let sql = input["sql"].as_str().unwrap_or("");
                if sql.contains("WHERE p.status = 'active' AND p.cycle_ends_at <=") {
                    Ok(json!([{
                        "id": 55,
                        "campaign_id": 9,
                        "owner_id": 22,
                        "platform": "pc",
                        "auto_renew": 1,
                        "currency": "money",
                        "daily_budget": "25.0000",
                        "next_daily_budget": Value::Null,
                        "total_spent": "25.0000",
                        "rank_seq": 4,
                        "cycle_ends_at": 1_700_086_400_i64,
                        "title": "My Ad",
                        "campaign_status": "active"
                    }]))
                } else if sql.contains("usdfan_ad_blacklist") {
                    Ok(json!([]))
                } else if sql.contains("SELECT status FROM") {
                    Ok(json!([{ "status": "active" }]))
                } else {
                    Ok(json!([{ "cnt": 0 }]))
                }
            }
            "db.begin" => Ok(json!({ "tx": "tx_renew" })),
            "db.execute" => {
                let sql = input["sql"].as_str().unwrap_or("");
                if sql.contains("pause_reason = 'insufficient_balance'") {
                    paused_clone.set(true);
                }
                Ok(json!({ "affected": 1, "last_insert_id": 0 }))
            }
            "currency.add" => Err(HostError {
                code: "INSUFFICIENT_BALANCE".into(),
                message: "余额不足".into(),
            }),
            "db.rollback" => Ok(Value::Null),
            "notice.send" => {
                notified_clone.set(true);
                Ok(json!({ "notice_id": 1 }))
            }
            _ => Err(HostError { code: "UNSUPPORTED".into(), message: op.into() }),
        });

        // Rejects unauthenticated direct call
        assert!(dispatch("billing_tick", &json!({})).is_err());

        // Authenticated scheduler call -> attempts renewal, catches INSUFFICIENT_BALANCE, pauses & notifies!
        let out = dispatch(
            "billing_tick",
            &json!({
                "scheduler": { "authenticated": true, "run_id": "r1" }
            }),
        )
        .unwrap();
        assert_eq!(out["processed"], 1);
        assert!(paused_flag.get());
        assert!(notified_flag.get());
    }

    #[test]
    fn test_list_currencies_filters_out_rank_stat_counters() {
        set_mock_host(|op, _| match op {
            "currency.list" => Ok(json!([
                { "key": "credit", "name": "硬币", "enabled": true, "decimals": 0 },
                { "key": "money", "name": "余额", "enabled": false, "decimals": 2 },
                { "key": "exp", "name": "经验", "enabled": true, "decimals": 0 },
                { "key": "sign", "name": "累计签到", "enabled": true, "decimals": 0 },
                { "key": "recharge_money", "name": "充值余额", "enabled": true, "decimals": 2 },
                { "key": "usdt", "name": "USDT", "enabled": true, "decimals": 2 }
            ])),
            _ => Err(HostError { code: "UNSUPPORTED".into(), message: op.into() }),
        });

        let list = host::list_currencies().unwrap();
        let keys: Vec<&str> = list.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec!["credit", "money", "usdt"]);
    }
}
