use super::{Result, WalletBalance};
use crate::evm::EvmError;
use serde_json::Value;
use std::time::Duration;

pub(super) fn read_binance_balances(
    rest_url: &str,
    category: crate::binance::Category,
    symbol: &str,
    base: &str,
    quote: &str,
    api_key: &str,
    api_secret: &str,
) -> Result<Vec<WalletBalance>> {
    let signer = crate::binance::signing::BinanceSigner::new(
        api_key.to_owned(),
        api_secret.to_owned(),
    )
    .map_err(EvmError::new)?;
    let timestamp_ms = crate::worker::now_timestamp_ns() / 1_000_000;
    let query = signer.signed_query(&[], timestamp_ms);
    let path = match category {
        crate::binance::Category::Spot => "/api/v3/account",
        crate::binance::Category::Perp => "/fapi/v2/account",
    };
    let url = format!("{}{path}?{query}", rest_url.trim_end_matches('/'));
    let response: Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .and_then(|client| {
            client
                .get(&url)
                .header("X-MBX-APIKEY", signer.api_key())
                .send()
        })
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json)
        .map_err(|e| EvmError::new(format!("Binance balance request: {}", e.without_url())))?;
    match category {
        crate::binance::Category::Spot => binance_spot_balances(&response, base, quote),
        crate::binance::Category::Perp => binance_perp_balances(&response, symbol, base, quote),
    }
}

/// A Binance Spot `/api/v3/account`: total (`free + locked`) of `base` then
/// `quote`, both `"deposited"`.
fn binance_spot_balances(response: &Value, base: &str, quote: &str) -> Result<Vec<WalletBalance>> {
    let base_total = crate::binance::parse_spot_asset_total(response, base).map_err(EvmError::new)?;
    let quote_total =
        crate::binance::parse_spot_asset_total(response, quote).map_err(EvmError::new)?;
    Ok(vec![
        WalletBalance {
            asset: base.to_owned(),
            amount: base_total.to_string(),
            kind: "deposited".into(),
        },
        WalletBalance {
            asset: quote.to_owned(),
            amount: quote_total.to_string(),
            kind: "deposited".into(),
        },
    ])
}

/// A Binance USD-M Futures `/fapi/v2/account`: `totalWalletBalance` (wallet
/// collateral excluding unrealized PnL, matching Hyperliquid and Lighter) as
/// `"deposited collateral"`, and `symbol`'s `positionAmt` (`positionSide=BOTH`)
/// as `"position"`.
fn binance_perp_balances(
    response: &Value,
    symbol: &str,
    base: &str,
    quote: &str,
) -> Result<Vec<WalletBalance>> {
    let collateral = response["totalWalletBalance"]
        .as_str()
        .filter(|text| text.parse::<f64>().is_ok_and(f64::is_finite))
        .ok_or_else(|| EvmError::new("Binance USD-M totalWalletBalance invalid"))?;
    let position =
        crate::binance::parse_perp_position_amt(response, symbol).map_err(EvmError::new)?;
    Ok(vec![
        WalletBalance {
            asset: quote.to_owned(),
            amount: collateral.to_owned(),
            kind: "deposited collateral".into(),
        },
        WalletBalance {
            asset: base.to_owned(),
            amount: position.to_owned(),
            kind: "position".into(),
        },
    ])
}
