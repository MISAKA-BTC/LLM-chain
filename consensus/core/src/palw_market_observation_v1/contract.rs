//! The browser cannot reconstruct the native PALW genesis state. Export only
//! the read rules from a locally checked preset. These bytes must be pinned
//! by the application independently of the node answering an order query.
use super::{Anchor, Book, Check, Hash64, Params, Profile, Value, check, json, n, observation};
use crate::{Hash, network::NetworkId};
use serde::{Deserialize, Serialize};

const KIND: &str = "moe3-order-contract-v1";
const LIMIT: usize = 16 * 1024;

#[derive(Clone, Debug)]
pub struct OrderContract {
    pub(super) network: NetworkId,
    pub(super) genesis: Hash64,
    pub(super) params: Hash,
    pub(super) schedule: Hash,
    pub(super) profile: Hash64,
    pub(super) activation: u64,
    pub(super) book: Profile,
    pub(super) burn_only: bool,
    pub(super) seller_receipts: bool,
    pub(super) market_one: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    network: NetworkId,
    genesis: Hash64,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    profile_id: Hash64,
    activation_daa: String,
    // Includes u128 lot sizes. A JS caller must never parse these as doubles.
    book_json: String,
    burn_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seller_payout_scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    market_rules: Option<String>,
}

impl OrderContract {
    pub fn from_params(params: &Params, daa: u64) -> Check<Self> {
        let tx = params.palw_tx_profile_at(daa).ok_or("no active transaction profile")?;
        let book = params.palw_market_book_at(daa).filter(|p| p.listing.is_some() && p.valid()).ok_or("no active listing profile")?;
        check(params.palw_exec_schedule.as_ref().is_some_and(|s| tx.matches_schedule(s)) && params.palw_batch_auction == Some(book))?;
        let activation = tx.activation_daa.max(book.activation_daa);
        check(params.palw_market_book_at(activation) == Some(book) && params.palw_tx_profile_at(activation) == Some(tx))?;
        let market_one = params.t13_market_1_at(daa);
        check(market_one == tx.t13_market_1.is_some() && market_one == params.t13_market_1_at(activation))?;
        Ok(Self {
            market_one,
            network: params.net,
            genesis: params.genesis.hash,
            params: params.consensus_params_id(),
            schedule: params.consensus_schedule_id(),
            profile: tx.id(),
            activation,
            book,
            burn_only: params.moe3_burn_only_at(book.activation_daa),
            seller_receipts: params.isolated_gc2_profile_at(activation).and_then(|p| p.public_activation()).is_some(),
        })
    }

    pub fn encode(&self) -> Check<String> {
        let wire = Wire {
            kind: KIND.into(),
            network: self.network,
            genesis: self.genesis,
            consensus_params_id: self.params,
            consensus_schedule_id: self.schedule,
            profile_id: self.profile,
            activation_daa: self.activation.to_string(),
            book_json: serde_json::to_string(&self.book).map_err(|_| "invalid listing profile")?,
            burn_only: self.burn_only,
            market_rules: self.market_one.then(|| "T13-MARKET-1".to_owned()),
            seller_payout_scheme: self.seller_receipts.then(|| "market-seller-v1".to_owned()),
        };
        let text = serde_json::to_string(&wire).map_err(|_| "invalid order contract")?;
        check(text.len() <= LIMIT)?;
        Ok(text)
    }

    /// Decode application configuration, never a field of the observation.
    pub fn from_trusted_json(text: &str, network: NetworkId) -> Check<Self> {
        check(text.len() <= LIMIT)?;
        let wire: Wire = serde_json::from_str(text).map_err(|_| "invalid order contract")?;
        let book: Profile = serde_json::from_str(&wire.book_json).map_err(|_| "invalid listing profile")?;
        let activation = n(&Value::String(wire.activation_daa))?;
        check(
            wire.kind == KIND
                && wire.network == network
                && wire
                    .market_rules
                    .as_deref()
                    .is_none_or(|v| v == "T13-MARKET-1" && wire.burn_only && activation == book.activation_daa)
                && matches!(wire.seller_payout_scheme.as_deref(), None | Some("market-seller-v1"))
                && wire.genesis != Hash64::default()
                && wire.consensus_params_id != Hash::default()
                && wire.consensus_schedule_id != Hash::default()
                && wire.profile_id != Hash64::default()
                && activation != u64::MAX
                && activation >= book.activation_daa
                && book.listing.is_some()
                && book.valid(),
        )?;
        Ok(Self {
            network,
            genesis: wire.genesis,
            params: wire.consensus_params_id,
            schedule: wire.consensus_schedule_id,
            profile: wire.profile_id,
            activation,
            book,
            burn_only: wire.burn_only,
            seller_receipts: wire.seller_payout_scheme.is_some(),
            market_one: wire.market_rules.is_some(),
        })
    }

    /// A receipt does not have a move ordinal. Improvement keys always do.
    /// Read this rule from the locally pinned profile, never from an RPC hint.
    pub fn seller_payment_rules(&self, daa: u64) -> Option<(bool, bool)> {
        (daa >= self.activation).then_some((self.seller_receipts, self.burn_only))
    }

    pub fn check_result(&self, doc: &Value, tip: Hash64, order: Hash64, previous: Option<Anchor>) -> Check {
        check(
            doc["network"] == self.network.to_string()
                && doc["genesis"] == json!(self.genesis)
                && doc["profileId"] == json!(self.profile)
                && doc["consensusParamsId"] == json!(self.params)
                && doc["consensusScheduleId"] == json!(self.schedule),
        )?;
        for point in [doc, &doc["settled"], &doc["comparison"]["previous"]] {
            if !point.is_null() {
                check(n(&point["daa"])? >= self.activation)?;
            }
        }
        observation(doc, tip, previous, Book { order, p: self.book, burn_only: self.burn_only, market_one: self.market_one })
    }
}
