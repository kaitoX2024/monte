use crate::validation::{
    ValidationError, validate_env_names, validate_nonzero_options, validate_order_caps,
    validate_positive_option, validate_required_string_option, validate_venue_instrument,
};
use monte_core::InstrumentId;
use serde::Deserialize;

/// The environment variable holding a Kraken venue's public API key when
/// `api_key_env` is unset.
pub const DEFAULT_KRAKEN_API_KEY_ENV: &str = "KRAKEN_API_KEY";

/// A Kraken spot pair, traded over Kraken's authenticated WebSocket v2 with
/// REST v0 HMAC-SHA512 authentication. Pair precisions, tick size, and
/// minimums (`ordermin`, `costmin`) are read from `AssetPairs` at startup.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KrakenVenueConfig {
    #[serde(default)]
    pub instrument: Option<InstrumentId>,
    /// Price tick the strategy rounds to; startup checks that it is a whole
    /// multiple of the pair's `tick_size` from `AssetPairs`.
    #[serde(default)]
    pub tick_size: Option<f64>,
    /// Kraken's websocket v2 pair, e.g. `BTC/USD` or `USDC/USD`. Required.
    #[serde(default)]
    pub native_id: Option<String>,
    /// The base balance the account holds when flat. Required to trade live:
    /// startup sets the starting position to base balance minus this.
    #[serde(default)]
    pub target_base_quantity: Option<f64>,
    /// How long graceful shutdown waits for cancels to be confirmed.
    #[serde(default)]
    pub shutdown_grace_secs: Option<u64>,
    #[serde(default)]
    pub max_order_quantity: Option<f64>,
    #[serde(default)]
    pub max_order_quote_notional: Option<f64>,
    /// The environment variable holding this venue's Kraken public API key;
    /// defaults to `KRAKEN_API_KEY`.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// The environment variable holding this venue's base64 Kraken API secret;
    /// defaults to `STRATEGY_PRIVATE_KEY`.
    #[serde(default)]
    pub private_key_env: Option<String>,
}

impl KrakenVenueConfig {
    pub fn api_key_env(&self) -> &str {
        self.api_key_env
            .as_deref()
            .unwrap_or(DEFAULT_KRAKEN_API_KEY_ENV)
    }
}

pub(crate) fn validate_kraken_venue(
    venue: &KrakenVenueConfig,
    errors: &mut Vec<ValidationError>,
) {
    validate_venue_instrument(venue.instrument.as_ref(), "KRAKEN.", "Kraken", errors);
    validate_positive_option(venue.tick_size, "venue.tick_size", errors);
    validate_required_string_option(venue.native_id.as_deref(), "venue.native_id", errors);
    if let Some(pair) = venue.native_id.as_deref()
        && !pair.trim().is_empty()
    {
        let valid_pair = pair
            .split_once('/')
            .is_some_and(|(base, quote)| !base.is_empty() && !quote.is_empty() && !quote.contains('/'));
        if !valid_pair {
            errors.push(ValidationError::new(
                "venue.native_id",
                "must be a Kraken websocket v2 spot pair, such as BTC/USD",
            ));
        }
    }
    validate_env_names(
        &[(venue.api_key_env.as_deref(), "venue.api_key_env")],
        errors,
    );
    validate_nonzero_options(
        &[(venue.shutdown_grace_secs, "venue.shutdown_grace_secs")],
        errors,
    );
    validate_order_caps(
        venue.max_order_quantity,
        venue.max_order_quote_notional,
        errors,
    );
}
