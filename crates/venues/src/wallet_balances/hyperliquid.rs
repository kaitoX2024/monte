use super::{Result, WalletBalance, decimal_amount, decimal_units};
use crate::evm::EvmError;
use num_bigint::{BigInt, Sign};
use serde_json::Value;
use std::time::Duration;

pub(super) fn read_hyperliquid_balances(
    info_url: &str,
    owner: &str,
    coin: &str,
) -> Result<Vec<WalletBalance>> {
    let response: Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .and_then(|client| {
            client
                .post(info_url)
                .json(&serde_json::json!({"type": "clearinghouseState", "user": owner}))
                .send()
        })
        .and_then(reqwest::blocking::Response::error_for_status)
        .and_then(reqwest::blocking::Response::json)
        .map_err(|e| EvmError::new(format!("Hyperliquid balance request: {}", e.without_url())))?;
    hyperliquid_balances(&response, coin)
}

/// A Hyperliquid `clearinghouseState`: the collateral deposited, which is the
/// account value less unrealized PnL (so neither equity nor what is
/// withdrawable), and the coin's signed position.
pub(super) fn hyperliquid_balances(response: &Value, coin: &str) -> Result<Vec<WalletBalance>> {
    let number = |value: &Value| -> Result<f64> {
        value
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|value| value.is_finite())
            .ok_or_else(|| EvmError::new("Hyperliquid balance invalid"))
    };
    let positions = response["assetPositions"]
        .as_array()
        .ok_or_else(|| EvmError::new("Hyperliquid positions missing"))?;
    let mut collateral = number(&response["marginSummary"]["accountValue"])?;
    let mut size = BigInt::from(0);
    for entry in positions {
        let position = &entry["position"];
        collateral -= number(&position["unrealizedPnl"])?;
        if position["coin"] == coin {
            let szi = position["szi"]
                .as_str()
                .ok_or_else(|| EvmError::new("Hyperliquid position invalid"))?;
            size += decimal_units(szi)?;
        }
    }
    let amount = decimal_amount(size.magnitude().clone(), 36)?;
    Ok(vec![
        WalletBalance {
            asset: "USDC".into(),
            amount: format!("{collateral:.6}"),
            kind: "deposited collateral".into(),
        },
        WalletBalance {
            asset: coin.into(),
            amount: if size.sign() == Sign::Minus {
                format!("-{amount}")
            } else {
                amount
            },
            kind: "position".into(),
        },
    ])
}
