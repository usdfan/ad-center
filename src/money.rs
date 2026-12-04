/// Fixed-point decimal utilities for LightSNS currencies.
/// All monetary inputs/outputs in LightSNS use exact decimal strings (never floats).

pub const DAY_SECONDS: i64 = 86_400;

pub fn scale_factor(decimals: u32) -> Result<i128, String> {
    if decimals > 8 {
        return Err("不支持超过 8 位小数的货币精度".into());
    }
    Ok(10_i128.pow(decimals))
}

/// Parses a positive or zero decimal string into scaled integer units (`10^decimals`).
pub fn parse_units(raw: &str, decimals: u32) -> Result<i128, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入有效金额".into());
    }
    if trimmed.starts_with('-') || trimmed.starts_with('+') {
        return Err("金额必须为正数".into());
    }

    let mut parts = trimmed.split('.');
    let int_part = parts.next().unwrap_or("");
    let frac_part = parts.next();
    if parts.next().is_some() {
        return Err("金额格式不正确".into());
    }
    if int_part.is_empty() && frac_part.map_or(true, str::is_empty) {
        return Err("金额格式不正确".into());
    }
    if !int_part.chars().all(|c| c.is_ascii_digit()) {
        return Err("金额只能包含数字与小数点".into());
    }
    if int_part.len() > 14 {
        return Err("金额超出允许上限".into());
    }

    let factor = scale_factor(decimals)?;
    let int_val: i128 = if int_part.is_empty() {
        0
    } else {
        int_part
            .parse::<i128>()
            .map_err(|_| "金额整数部分无效".to_string())?
    };

    let frac_val: i128 = match frac_part {
        None => 0,
        Some(f) => {
            if !f.chars().all(|c| c.is_ascii_digit()) {
                return Err("金额小数部分无效".into());
            }
            let trimmed_frac = f.trim_end_matches('0');
            if trimmed_frac.len() > decimals as usize {
                if decimals == 0 {
                    return Err("当前结算币种不支持小数".into());
                }
                return Err(format!("当前结算币种最多支持 {} 位小数", decimals));
            }
            if trimmed_frac.is_empty() {
                0
            } else {
                let mut padded = String::from(trimmed_frac);
                while padded.len() < decimals as usize {
                    padded.push('0');
                }
                padded
                    .parse::<i128>()
                    .map_err(|_| "金额小数部分无效".to_string())?
            }
        }
    };

    int_val
        .checked_mul(factor)
        .and_then(|v| v.checked_add(frac_val))
        .ok_or_else(|| "金额过大".to_string())
}

/// Parses a DB DECIMAL(18,4) string (which may have trailing zeros like `"10.0000"`)
/// into units scaled by `decimals` (rounding/truncating trailing zeros cleanly).
pub fn parse_db_units(raw: &str, decimals: u32) -> i128 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let negative = trimmed.starts_with('-');
    let unsigned = trimmed.trim_start_matches(['-', '+']);
    if let Ok(v) = parse_units(unsigned, decimals) {
        return if negative { -v } else { v };
    }
    // Fallback if DB has more fractional digits than current currency decimals
    let mut parts = unsigned.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next().unwrap_or("");
    let factor = scale_factor(decimals).unwrap_or(1);
    let int_val = int_part.parse::<i128>().unwrap_or(0);
    let mut frac_str = frac_part.chars().take(decimals as usize).collect::<String>();
    while frac_str.len() < decimals as usize {
        frac_str.push('0');
    }
    let frac_val = if decimals == 0 {
        0
    } else {
        frac_str.parse::<i128>().unwrap_or(0)
    };
    let res = int_val.saturating_mul(factor).saturating_add(frac_val);
    if negative { -res } else { res }
}

/// Formats scaled units (`10^decimals`) into a canonical decimal string (e.g., `"12.50"`).
pub fn format_units(units: i128, decimals: u32) -> String {
    let negative = units < 0;
    let abs = units.unsigned_abs();
    if decimals == 0 {
        return if negative {
            format!("-{}", abs)
        } else {
            abs.to_string()
        };
    }
    let factor = 10_u128.pow(decimals);
    let int_part = abs / factor;
    let frac_part = abs % factor;
    let sign = if negative { "-" } else { "" };
    format!(
        "{}{}.{:0width$}",
        sign,
        int_part,
        frac_part,
        width = decimals as usize
    )
}

/// Calculates the pro-rata supplement charge (in scaled units) when raising a daily bid
/// within an active 24-hour billing cycle.
///
/// Uses ceiling division `(diff * rem_secs + 86399) / 86400` and enforces a minimum of `1` unit,
/// ensuring an advertiser can never raise their bid for `0` cost even in the final seconds.
pub fn calc_bid_up_charge(old_units: i128, new_units: i128, remaining_secs: i64) -> Result<i128, String> {
    if new_units <= old_units {
        return Err("加价后的日预算必须高于当前生效日预算".into());
    }
    let clamped_secs = remaining_secs.clamp(1, DAY_SECONDS) as i128;
    let diff = new_units - old_units;
    let numer = diff
        .checked_mul(clamped_secs)
        .and_then(|n| n.checked_add((DAY_SECONDS - 1) as i128))
        .ok_or_else(|| "金额计算溢出".to_string())?;
    let charge = (numer / (DAY_SECONDS as i128)).max(1);
    Ok(charge)
}

/// Predicts the 1-based rank of `candidate_units` among `active_bid_units` (sorted DESC).
/// Because ties are broken by "first-come, first-served" (`bid_ranked_at ASC`),
/// a newly placed or newly raised bid at the exact same price ranks *after* existing ads at that price,
/// and *before* any ad with a strictly lower price.
pub fn predict_new_bid_rank(active_bid_units: &[i128], candidate_units: i128) -> usize {
    let ahead_or_equal = active_bid_units
        .iter()
        .filter(|&&b| b >= candidate_units)
        .count();
    ahead_or_equal + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_and_format_units() {
        assert_eq!(parse_units("10", 2).unwrap(), 1000);
        assert_eq!(parse_units("10.5", 2).unwrap(), 1050);
        assert_eq!(parse_units("10.5000", 2).unwrap(), 1050);
        assert!(parse_units("10.555", 2).is_err());
        assert!(parse_units("10.5", 0).is_err());
        assert!(parse_units("-5", 2).is_err());

        assert_eq!(format_units(1050, 2), "10.50");
        assert_eq!(format_units(-1050, 2), "-10.50");
        assert_eq!(format_units(42, 0), "42");
        assert_eq!(format_units(-42, 0), "-42");
    }

    #[test]
    fn test_bid_up_charge_pro_rata_and_anti_free_ride() {
        // Raising from 10.00 to 30.00 (+20.00) with exactly half a day (43200s) left => 10.00 (1000 units)
        assert_eq!(calc_bid_up_charge(1000, 3000, 43_200).unwrap(), 1000);

        // Full 86400s left => full 20.00 (2000 units)
        assert_eq!(calc_bid_up_charge(1000, 3000, 86_400).unwrap(), 2000);

        // Only 1 second left and +0.01 raise => still charges minimum 0.01 (1 unit), never 0!
        assert_eq!(calc_bid_up_charge(1000, 1001, 1).unwrap(), 1);

        // Integer currency (decimals = 0): raising from 10 to 11 with 100s left => ceiling gives 1
        assert_eq!(calc_bid_up_charge(10, 11, 100).unwrap(), 1);
    }

    #[test]
    fn test_predict_new_bid_rank_fcfs_tie_break() {
        let active = vec![5000, 3000, 3000, 1000];
        // Higher than top (50.01) => Rank 1
        assert_eq!(predict_new_bid_rank(&active, 5001), 1);
        // Equal to top (50.00) => Rank 2 (behind existing 50.00)
        assert_eq!(predict_new_bid_rank(&active, 5000), 2);
        // Equal to 30.00 => Rank 4 (behind 50.00 and two existing 30.00s)
        assert_eq!(predict_new_bid_rank(&active, 3000), 4);
        // 30.01 => Rank 2 (ahead of both 30.00s!)
        assert_eq!(predict_new_bid_rank(&active, 3001), 2);
        // Lowest (5.00) => Rank 5
        assert_eq!(predict_new_bid_rank(&active, 500), 5);
    }
}
