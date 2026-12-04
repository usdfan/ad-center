use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct HostError {
    pub code: String,
    pub message: String,
}

impl HostError {
    pub fn is_insufficient_balance(&self) -> bool {
        self.code == "INSUFFICIENT_BALANCE"
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "{}", self.code)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl From<HostError> for String {
    fn from(err: HostError) -> Self {
        err.to_string()
    }
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static MOCK_HANDLER: std::cell::RefCell<Option<Box<dyn FnMut(&str, &Value) -> Result<Value, HostError>>>> =
        std::cell::RefCell::new(None);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn set_mock_host<F>(f: F)
where
    F: FnMut(&str, &Value) -> Result<Value, HostError> + 'static,
{
    MOCK_HANDLER.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(f));
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn invoke_raw(operation: &str, input: &Value) -> Result<Value, HostError> {
    MOCK_HANDLER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(handler) = borrow.as_mut() {
            handler(operation, input)
        } else {
            Err(HostError {
                code: "UNSUPPORTED".into(),
                message: format!("No mock host configured for operation: {}", operation),
            })
        }
    })
}

#[cfg(target_arch = "wasm32")]
fn invoke_raw(operation: &str, input: &Value) -> Result<Value, HostError> {
    let raw = crate::wasm_entry::raw_host_call(operation, &input.to_string()).map_err(|e| HostError {
        code: "INTERNAL".into(),
        message: e,
    })?;
    let envelope: Value = serde_json::from_str(&raw).map_err(|e| HostError {
        code: "INTERNAL".into(),
        message: format!("宿主响应 JSON 解析失败: {}", e),
    })?;
    if envelope["ok"].as_bool() == Some(true) {
        Ok(envelope.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(HostError {
            code: envelope["code"].as_str().unwrap_or("INTERNAL").to_string(),
            message: envelope["message"].as_str().unwrap_or("操作未完成").to_string(),
        })
    }
}

pub fn call_checked(operation: &str, input: &Value) -> Result<Value, HostError> {
    invoke_raw(operation, input)
}

pub fn call(operation: &str, input: &Value) -> Result<Value, String> {
    invoke_raw(operation, input).map_err(Into::into)
}

pub fn db_prefix() -> Result<String, String> {
    let v = call("db.prefix", &json!({}))?;
    Ok(v.as_str().unwrap_or("ls_").to_string())
}

pub fn db_query(sql: &str, params: Value, tx: Option<&str>) -> Result<Vec<Value>, String> {
    let mut payload = json!({
        "sql": sql,
        "params": params,
    });
    if let Some(t) = tx {
        payload["tx"] = json!(t);
    }
    let res = call("db.query", &payload)?;
    Ok(res.as_array().cloned().unwrap_or_default())
}

pub fn db_execute(sql: &str, params: Value, tx: Option<&str>) -> Result<(u64, u64), String> {
    let mut payload = json!({
        "sql": sql,
        "params": params,
    });
    if let Some(t) = tx {
        payload["tx"] = json!(t);
    }
    let res = call("db.execute", &payload)?;
    let affected = res["affected"].as_u64().unwrap_or(0);
    let last_id = res["last_insert_id"].as_u64().unwrap_or(0);
    Ok((affected, last_id))
}

pub fn db_begin() -> Result<String, String> {
    let res = call("db.begin", &json!({}))?;
    res["tx"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "无法开启数据库事务".into())
}

pub fn db_commit(tx: &str) -> Result<(), String> {
    call("db.commit", &json!({ "tx": tx }))?;
    Ok(())
}

pub fn db_rollback_quiet(tx: &str) {
    let _ = call("db.rollback", &json!({ "tx": tx }));
}

#[derive(Debug, Clone)]
pub struct SiteClock {
    pub now_unix: i64,
    pub today: String,
    pub site_name: String,
}

pub fn site_clock() -> Result<SiteClock, String> {
    let info = call("site.info", &json!({}))?;
    Ok(SiteClock {
        now_unix: info["now_unix"].as_i64().unwrap_or(0),
        today: info["today"].as_str().unwrap_or("1970-01-01").to_string(),
        site_name: info["name"].as_str().unwrap_or("本站").to_string(),
    })
}

#[derive(Debug, Clone)]
pub struct CurrencyMeta {
    pub key: String,
    pub name: String,
    pub enabled: bool,
    pub decimals: u32,
}

/// Built-in `users_rank` cumulative stat counters returned by `currency.list` that are NOT spendable wallet currencies.
const NON_SPENDABLE_STAT_KEYS: &[&str] = &[
    "exp",
    "vip_number",
    "reward_credit",
    "reward_money",
    "recharge_credit",
    "recharge_money",
    "sign",
    "charm",
    "task",
    "invite",
    "online",
    "gift_credit",
];

pub fn is_spendable_currency_key(key: &str) -> bool {
    let trimmed = key.trim();
    !trimmed.is_empty() && !NON_SPENDABLE_STAT_KEYS.contains(&trimmed)
}

pub fn list_currencies() -> Result<Vec<CurrencyMeta>, String> {
    let raw = call("currency.list", &json!({}))?;
    let mut list = Vec::new();
    if let Some(arr) = raw.as_array() {
        for item in arr {
            if let Some(key) = item["key"].as_str() {
                if !is_spendable_currency_key(key) {
                    continue;
                }
                list.push(CurrencyMeta {
                    key: key.to_string(),
                    name: item["name"].as_str().unwrap_or(key).to_string(),
                    enabled: item["enabled"].as_bool().unwrap_or(false),
                    decimals: item["decimals"].as_u64().unwrap_or(2) as u32,
                });
            }
        }
    }
    Ok(list)
}

pub fn user_balance(user_id: u64, currency: &str) -> Result<String, String> {
    let v = call(
        "currency.balance",
        &json!({
            "user_id": user_id,
            "currency": currency,
        }),
    )?;
    Ok(v.as_str().unwrap_or("0").to_string())
}

pub fn currency_deduct(
    user_id: u64,
    currency: &str,
    positive_amount_str: &str,
    note: &str,
    tx: Option<&str>,
) -> Result<Value, HostError> {
    let amount = format!("-{}", positive_amount_str.trim_start_matches('-'));
    let mut payload = json!({
        "user_id": user_id,
        "currency": currency,
        "amount": amount,
        "note": note,
    });
    if let Some(t) = tx {
        payload["tx"] = json!(t);
    }
    call_checked("currency.add", &payload)
}

pub fn send_notice_quiet(user_id: u64, content: &str, landing_path: &str) {
    if user_id == 0 {
        return;
    }
    let _ = call(
        "notice.send",
        &json!({
            "user_id": user_id,
            "notice_type": "usdfan_ad_center",
            "content": content,
            "landing_path": landing_path,
        }),
    );
}

pub fn fetch_users_map(user_ids: &[u64]) -> std::collections::BTreeMap<u64, Value> {
    let mut unique: Vec<u64> = user_ids.iter().copied().filter(|&id| id > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    let mut map = std::collections::BTreeMap::new();
    for chunk in unique.chunks(150) {
        if let Ok(res) = call("user.list", &json!({ "user_ids": chunk })) {
            if let Some(arr) = res.as_array() {
                for u in arr {
                    if let Some(uid) = u["user_id"].as_u64() {
                        map.insert(
                            uid,
                            json!({
                                "id": uid,
                                "nickname": u["nickname"].as_str().unwrap_or(""),
                                "avatar": u["avatar_url"].as_str().unwrap_or(""),
                                "link": u["profile_path"].as_str().unwrap_or("#"),
                            }),
                        );
                    }
                }
            }
        }
    }
    map
}
