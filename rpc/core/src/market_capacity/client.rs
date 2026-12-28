//! Capacity is a read-only projection. A producer candidate is neither a
//! promise of inclusion nor authority to sign, spend or withdraw.
use super::*;
use crate::{
    GetPalwFenceScheduleRequest,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_order::{Publication, Unique},
};
use kaspa_consensus_core::{
    Hash,
    network::NetworkId,
    palw_state_v2::exec_carrier::tx_budget::{permit_budget_id, permit_id},
    palw_tx_profile::TxProfile,
    palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id,
};

mod policy;
use kaspa_consensus_core::palw_state_v2::moe3_order::batch::Profile;

const ROUND: &str = "moe3-market-round-supply-v1";
const CONTRACT: &str = "moe3-market-capacity-contract-v1";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    network: NetworkId,
    genesis: Hash64,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    profile_id: Hash64,
    activation_daa: String,
    // Preserve all integer widths across the browser boundary.
    profile_json: String,
    // A trusted application pin only. Older local configurations have no
    // listing profile and remain usable for the original capacity view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listing_json: Option<String>,
}

pub struct CapacityContract {
    pub(super) network: NetworkId,
    pub(super) genesis: Hash64,
    pub(super) params: Hash,
    pub(super) schedule: Hash,
    pub(super) profile: TxProfile,
    activation: u64,
    listing: Option<Profile>,
}

impl CapacityContract {
    /// A new signed round supersedes an older lookup for the same Claim
    /// across Wallet and direct wRPC reads on the same connection.
    pub fn observation_key(claim: Option<Hash64>) -> String {
        claim.map_or_else(|| "capacity".to_owned(), |id| format!("capacity/{id}"))
    }

    pub(super) fn local(params: &Params, profile: TxProfile, activation: u64) -> Self {
        Self {
            network: params.net,
            genesis: params.genesis.hash,
            params: params.consensus_params_id(),
            schedule: params.consensus_schedule_id(),
            profile,
            activation,
            listing: None,
        }
    }

    pub fn from_params(params: &Params, daa: u64) -> io::Result<Self> {
        let tx = params.palw_tx_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
        let book = params.palw_market_book_at(daa).filter(|b| b.listing.is_some() && b.valid()).ok_or(ErrorKind::Unsupported)?;
        let activation = tx.activation_daa.max(book.activation_daa);
        if !params.palw_exec_schedule.as_ref().is_some_and(|s| tx.matches_schedule(s))
            || params.palw_batch_auction != Some(book)
            || params.palw_market_book_at(activation) != Some(book)
            || params.palw_tx_profile_at(activation) != Some(tx)
        {
            return Err(bad());
        }
        let mut contract = Self::local(params, tx, activation);
        if tx.t13_market_1.is_some() {
            if !params.t13_market_1_at(daa) || !params.t13_market_1_at(activation) {
                return Err(bad());
            }
            contract.listing = Some(book);
            contract.check_listing()?;
        }
        Ok(contract)
    }

    pub fn encode(&self) -> io::Result<String> {
        let raw = serde_json::to_string(&Wire {
            kind: CONTRACT.into(),
            network: self.network,
            genesis: self.genesis,
            consensus_params_id: self.params,
            consensus_schedule_id: self.schedule,
            profile_id: self.profile.id(),
            activation_daa: self.activation.to_string(),
            profile_json: serde_json::to_string(&self.profile)?,
            listing_json: self.listing.as_ref().map(serde_json::to_string).transpose()?,
        })?;
        (raw.len() <= MAX_BYTES).then_some(raw).ok_or_else(bad)
    }

    /// Independently pin the output of 'palw market-capacity-contract'.
    pub fn from_trusted_json(text: &str, network: NetworkId) -> io::Result<Self> {
        if text.len() > MAX_BYTES {
            return Err(bad());
        }
        let wire: Wire = serde_json::from_str(text).map_err(|_| bad())?;
        let profile: TxProfile = serde_json::from_str(&wire.profile_json).map_err(|_| bad())?;
        let activation = decimal(&wire.activation_daa)?;
        if wire.kind != CONTRACT
            || wire.network != network
            || wire.genesis == Hash64::default()
            || wire.consensus_params_id == Hash::default()
            || wire.consensus_schedule_id == Hash::default()
            || !profile.valid()
            || profile.id() != wire.profile_id
            || activation < profile.activation_daa
            || activation == u64::MAX
        {
            return Err(bad());
        }
        let listing = wire.listing_json.as_deref().map(serde_json::from_str::<Profile>).transpose().map_err(|_| bad())?;
        let rules = Self {
            network,
            genesis: wire.genesis,
            params: wire.consensus_params_id,
            schedule: wire.consensus_schedule_id,
            profile,
            activation,
            listing,
        };
        rules.check_listing()?;
        Ok(rules)
    }

    pub fn identity(&self) -> (Hash64, Hash, Hash) {
        (self.genesis, self.params, self.schedule)
    }

    fn market(&self, daa: u64, q: Query, doc: &Value) -> io::Result<Observation> {
        let obs = observation(doc)?;
        if let Observation::Observed { budget: Some(b), .. } = &obs {
            if b.budget != permit_budget_id(b.budget) || b.final_id == Hash64::default() {
                return Err(bad());
            }
        }
        if render(self, daa, q, &obs, |at| at >= self.profile.activation_daa)? != *doc {
            return Err(bad());
        }
        Ok(obs)
    }

    pub fn check(&self, daa: u64, q: Query, round: Option<u64>, raw: &str) -> io::Result<Value> {
        if raw.len() > MAX_BYTES || daa < self.activation {
            return Err(bad());
        }
        q.key(round)?;
        let Unique(doc) = serde_json::from_str(raw).map_err(|_| bad())?;
        let Some(round) = round else {
            self.market(daa, q, &doc)?;
            return Ok(doc);
        };
        let status = doc["status"].as_str().ok_or_else(bad)?;
        let s = &doc["sample"];
        if doc
            != json!({"kind":ROUND,"version":1,"tip":q.tip,"claim":q.claim,
            "signedRound":round.to_string(),"readOnly":true,"admissionGuaranteed":false,
            "signingAuthorized":false,"externalWithdrawalAuthorized":false,"sample":s,"status":status})
        {
            return Err(bad());
        }
        match status {
            "pending" | "safety-stop" if s.is_null() => return Ok(doc),
            "observed" => {}
            _ => return Err(bad()),
        }
        let Observation::Observed { budget, .. } = self.market(daa, q, &s["market"])? else { return Err(bad()) };
        check_supply(daa, s, budget.as_ref())?;
        Ok(doc)
    }
}

fn decimal(s: &str) -> io::Result<u64> {
    s.parse::<u64>().ok().filter(|v| v.to_string() == s).ok_or_else(bad)
}

impl Query {
    pub fn key(self, round: Option<u64>) -> io::Result<String> {
        let base = self.encode();
        Self::decode(&base)?;
        match round {
            Some(n) if self.claim.is_some() => Ok(format!("{base}/round/{n}")),
            Some(_) => Err(ErrorKind::InvalidInput.into()),
            None => Ok(base),
        }
    }
}

fn check_supply(daa: u64, s: &Value, budget: Option<&BudgetView>) -> io::Result<()> {
    let at = num(&s["candidateDaa"])?;
    if at < daa {
        return Err(bad());
    }
    let status = match budget {
        None => "no-budget",
        Some(b) if b.consumed == b.issued => "consumed",
        Some(b) if b.invalidated != 0 && b.reserved == 0 && b.unreserved == 0 => "invalidated",
        Some(b) if at > b.expiry_daa => "expired",
        Some(b) if b.reserved > 0 => "reserved",
        Some(b) if b.unreserved > 0 => "awaiting-reservation",
        _ => "exhausted",
    };
    let market = &s["market"]["sample"];
    let bytes = num(&market["reserveBytesPerOrder"])?;
    let keys = num(&market["reserveKeysPerOrder"])?;
    let mut short = Vec::new();
    for (key, cost) in [("suffixBlocks", 1), ("orders", 1), ("deltaBytes", bytes), ("diskBytes", bytes), ("changedKeys", keys)] {
        if num(&market[key]["remaining"])? < cost {
            short.push(key);
        }
    }
    let lane = &s["producer"];
    if *s
        != json!({"market":s["market"],"candidateDaa":at.to_string(),"reservationStatus":status,
        "globalOrderCapacityExhausted":!short.is_empty(),"globalOrderShortfalls":short,"producer":lane})
    {
        return Err(bad());
    }
    let kind = lane["status"].as_str().ok_or_else(bad)?;
    let permit = match kind {
        "lane-unobserved" => None,
        "no-scheduled-permit" | "other-purpose" => Some(false),
        "no-claim-budget" if budget.is_none() => Some(false),
        "different-budget" if budget.is_some() => Some(false),
        "candidate-permit" if status == "reserved" => {
            let b = budget.ok_or_else(bad)?;
            let index = |k: &str| u16::try_from(lane[k].as_u64().ok_or_else(bad)?).map_err(|_| bad());
            let id = |k: &str| hash(&lane[k]).and_then(|v| (v != Hash64::default()).then_some(v).ok_or_else(bad));
            let child = index("childIndex")?;
            let policy = tx_policy_id(b.issued, b.provisional).ok_or_else(bad)?;
            let work = permit_id(b.budget, child, policy).ok_or_else(bad)?;
            // The child index belongs to the Claim budget. The producer index
            // and the schedule's own round/slot use independent namespaces.
            if *lane
                != json!({"status":kind,"claimPermit":true,"permitId":work,"childIndex":child,
                "permitIndex":index("permitIndex")?,"scheduleId":id("scheduleId")?,"templateAnchor":id("templateAnchor")?,
                "clockSlot":num(&lane["clockSlot"])?.to_string(),"scheduleGeneration":num(&lane["scheduleGeneration"])?.to_string(),
                "scheduleRound":num(&lane["scheduleRound"])?.to_string(),"reservation":id("reservation")?})
            {
                return Err(bad());
            }
            return Ok(());
        }
        _ => return Err(bad()),
    };
    (*lane == json!({"status":kind,"claimPermit":permit})).then_some(()).ok_or_else(bad)
}

/// Caller owns the connection lifetime. wRPC additionally guards against
/// reconnecting to the same URL and superseding a display read.
pub async fn read_capacity(
    client: &(impl RpcApi + ?Sized),
    rules: &CapacityContract,
    claim: Option<Hash64>,
    round: Option<u64>,
) -> Result<Value, RpcError> {
    let tip = client.get_sink().await?.sink;
    let q = Query { tip, claim };
    let fail = |code, retry, why: &str| {
        let mut d = RpcDiagnostic::new(code, retry, why.into());
        d.parent = Some(tip);
        RpcError::Diagnostic(Box::new(d))
    };
    let key = q.key(round).map_err(|_| fail(DiagnosticCode::InvalidRequest, RetryClass::Never, "invalid capacity subject"))?;
    let request = GetPalwFenceScheduleRequest { view: VIEW.into(), key };
    let check = |reply: crate::GetPalwFenceScheduleResponse| {
        if !reply.available || !reply.found {
            return Err(fail(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange, "market capacity unavailable"));
        }
        rules
            .check(reply.now_daa, q, round, &reply.view_json)
            .map(|doc| (reply.now_daa, doc))
            .map_err(|_| fail(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, "inconsistent market capacity response"))
    };
    let publication = Publication::read(client, tip).await?;
    let moved = || fail(DiagnosticCode::Conflict, RetryClass::Replan, "capacity publication or selected network changed");
    if publication.network != rules.network
        || publication.genesis != rules.genesis.to_string()
        || publication.params != rules.params.to_string()
        || publication.schedule != rules.schedule.to_string()
    {
        return Err(moved());
    }
    let cut = if rules.listing.is_some() {
        let cut = crate::market_position::PositionPublication::read(client, rules.network, rules.genesis, tip).await?;
        if cut.node() != &publication { return Err(moved()); }
        Some(cut)
    } else { None };
    let mut first = check(client.get_palw_fence_schedule(request.clone()).await?)?;
    if first.1["status"] == "observed" && first != check(client.get_palw_fence_schedule(request).await?)? {
        return Err(moved());
    }
    if let Some(cut) = cut {
        if cut != crate::market_position::PositionPublication::read(client, rules.network, rules.genesis, tip).await? {
            return Err(moved());
        }
        rules.attach_policy(&mut first.1, round, first.0, cut.selected_daa(), cut.virtual_generation(), cut.import_epoch())
            .map_err(|_| moved())?;
    }
    if publication != Publication::read(client, tip).await? || client.get_sink().await?.sink != tip {
        return Err(moved());
    }
    Ok(first.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        network::NetworkType, palw_state_v2::moe3_order::provisional::MarketLimitsV1, palw_tx_profile::RecoveryPolicy,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn fixture() -> (CapacityContract, Query, Value) {
        let profile = TxProfile {
            activation_daa: 3,
            permits: 100,
            provisional: true,
            t13_market_1: None, external_lock: None,
            external_payout: None,
            recovery: RecoveryPolicy { idle_ms: 2000, interval_ms: 2000, burst_limit: 2, cooldown_ms: 3000, max_inactivity_ms: 4000 },
            market: MarketLimitsV1 {
                max_blocks: 10,
                max_orders: 8,
                max_cash_flows: 8,
                max_account_orders: 8,
                max_model_orders: 8,
                max_delta_bytes: 80,
                max_changed_keys: 8,
                max_ram_bytes: 5000,
                max_disk_bytes: 100,
                max_io_bytes: 200,
                max_replay_ops: 40,
                max_replay_millis: 5,
                reserve_bytes_per_order: 10,
                reserve_keys_per_order: 1,
            },
        };
        let rules = CapacityContract {
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: h(1),
            params: Hash::from_u64_word(2),
            schedule: Hash::from_u64_word(3),
            profile,
            activation: 4,
            listing: None,
        };
        let q = Query { tip: h(4), claim: Some(h(5)) };
        let budget = permit_budget_id(h(6));
        let market = render(
            &rules,
            17,
            q,
            &Observation::Observed {
                generation: u64::MAX,
                capacity: MarketCapacityV1 {
                    checkpoint: MarketCheckpointV1 {
                        profile: profile.id(),
                        block: q.tip,
                        state_root: h(7),
                        utxo_root: h(8),
                        evm_root: h(9),
                        accounting: h(10),
                    },
                    latest_root: h(7),
                    suffix_blocks: 0,
                    market_blocks: 0,
                    orders: 0,
                    cash_flows: 0,
                    delta_bytes: 0,
                    changed_keys: 0,
                    disk_bytes: 0,
                    peak_account_bucket: 0,
                    peak_model_bucket: 0,
                    carriers: None,
                },
                budget: Some(BudgetView {
                    budget,
                    final_id: h(11),
                    issued: 100,
                    provisional: true,
                    issued_daa: 5,
                    expiry_daa: 18,
                    reserved: 1,
                    consumed: 0,
                    expired: 0,
                    invalidated: 0,
                    unreserved: 99,
                }),
            },
            |_| true,
        )
        .unwrap();
        let doc = json!({"kind":ROUND,"version":1,"tip":q.tip,"claim":q.claim,"signedRound":u64::MAX.to_string(),
            "readOnly":true,"admissionGuaranteed":false,"signingAuthorized":false,"externalWithdrawalAuthorized":false,
            "status":"observed","sample":{"market":market,"candidateDaa":"18","reservationStatus":"reserved",
                "globalOrderCapacityExhausted":false,"globalOrderShortfalls":[],
                "producer":{"status":"candidate-permit","claimPermit":true,
                    "permitId":permit_id(budget, 99, tx_policy_id(100,true).unwrap()).unwrap(),
                    "childIndex":99,"permitIndex":2,"scheduleId":h(12),"templateAnchor":h(13),
                    "clockSlot":"14","scheduleGeneration":"15","scheduleRound":"16","reservation":h(17)}}});
        (rules, q, doc)
    }

    #[test]
    fn capacity_envelope_requires_the_pinned_book_and_an_unchanged_publication() {
        use kaspa_consensus_core::{
            palw_attempt_v2::palw_network_domain_v2_for,
            palw_state_v2::moe3_order::batch::{mdc::Trial, venue::Policy},
        };
        let (mut rules, q, fixture) = fixture();
        let old = rules.encode().unwrap();
        assert!(!old.contains("listingJson"));
        let book = Profile {
            activation_daa: 4, max_step_ms: 500, lot_atoms: 1, max_tick: 150, max_orders: 8,
            max_lots: 50, mdc: Some(Trial::MAINNET_V4),
            listing: Some(Policy { reference: 100, low: 95, high: 105, max_matches: 4 }),
        };
        rules.listing = Some(book);
        let open = |text:&str| CapacityContract::from_trusted_json(text, NetworkId::new(NetworkType::Mainnet));
        assert!(open(&rules.encode().unwrap()).is_err()); // a book alone is not an opt-in
        let domain = palw_network_domain_v2_for(rules.network.to_string().as_bytes(), Some(rules.genesis));
        rules.profile.t13_market_1 = Some(TxProfile::market_1_book_id(domain, rules.genesis, &book));
        rules.profile.activation_daa = 4;
        rules.profile.permits = TxProfile::MARKET_1_PERMITS;
        rules.profile.market = MarketLimitsV1::T13_MARKET_1;
        rules.profile.recovery = RecoveryPolicy::T13_MARKET_1;
        let pin = rules.encode().unwrap();
        let mut wire: Value = serde_json::from_str(&pin).unwrap();
        for (key, wrong) in [("genesis", json!(h(22))), ("activationDaa", json!("5")),
            ("listingJson", json!(serde_json::to_string(&Profile { max_step_ms: 501, ..book }).unwrap()))] {
            let mut other = wire.clone();
            other[key] = wrong;
            assert!(open(&other.to_string()).is_err());
        }
        wire.as_object_mut().unwrap().remove("listingJson");
        let older = open(&wire.to_string()).unwrap();
        let current = open(&pin).unwrap();
        let Observation::Observed { generation, mut capacity, .. } = observation(&fixture["sample"]["market"]).unwrap() else {panic!()};
        capacity.checkpoint.profile = current.profile.id();
        let market = render(&current, 17, q, &Observation::Observed { generation, capacity, budget: None }, |_| true).unwrap();
        let mut round = fixture.clone();
        round["sample"]["market"] = market.clone();
        round["sample"]["reservationStatus"] = json!("no-budget");
        round["sample"]["producer"] = json!({"status":"no-claim-budget","claimPermit":false});
        for (n, doc) in [(None, market), (Some(u64::MAX), round)] {
            let mut checked = current.check(17, q, n, &doc.to_string()).unwrap();
            assert!(current.attach_policy(&mut checked,n,17,Some(17),Some(8),Some(3)).is_err());
            assert!(current.attach_policy(&mut checked,n,17,Some(16),Some(generation),Some(3)).is_err());
            current.attach_policy(&mut checked,n,17,None,None,Some(3)).unwrap();
            older.attach_policy(&mut checked,n,17,Some(17),Some(generation),Some(3)).unwrap();
            assert_eq!(checked, doc);
            current.attach_policy(&mut checked,n,17,Some(17),Some(generation),Some(3)).unwrap();
            let v = &checked["selectedEnvelope"];
            assert_eq!(v["generation"], u64::MAX.to_string());
            assert_eq!(v["maxIoBytes"], "34359738368");
            assert_eq!(v["marketOpeningVerified"], Value::Null);
            assert_eq!(v["admissionGuaranteed"], false);
            // A peer cannot supply the local review, even verbatim.
            assert!(current.check(17,q,n,&checked.to_string()).is_err());
        }
    }

    #[test]
    fn latest_capacity_read_is_scoped_to_the_claim_without_the_round() {
        assert_eq!(CapacityContract::observation_key(None), "capacity");
        assert_eq!(CapacityContract::observation_key(Some(h(1))), format!("capacity/{}", h(1)));
        assert_ne!(CapacityContract::observation_key(Some(h(1))), CapacityContract::observation_key(Some(h(2))));
    }

    #[test]
    fn capacity_contract_keeps_legacy_keys_and_never_downgrades_a_round() {
        let (rules, q, doc) = fixture();
        let raw = rules.encode().unwrap();
        let rules = CapacityContract::from_trusted_json(&raw, rules.network).unwrap();
        assert!(CapacityContract::from_trusted_json(&raw, NetworkId::new(NetworkType::Simnet)).is_err());
        let bare = Query { tip: q.tip, claim: None };
        assert_eq!(bare.key(None).unwrap(), q.tip.to_string());
        assert!(bare.key(Some(0)).is_err());
        assert_eq!(q.key(None).unwrap(), q.encode());
        assert_eq!(q.key(Some(0)).unwrap(), format!("{}/round/0", q.encode()));
        let legacy = doc["sample"]["market"].to_string();
        assert!(rules.check(17, q, None, &legacy).is_ok());
        assert!(rules.check(17, q, Some(u64::MAX), &legacy).is_err());
        assert!(rules.check(17, q, None, &doc.to_string()).is_err());
        assert!(rules.check(17, q, Some(16), &doc.to_string()).is_err());
        assert_eq!(rules.check(17, q, Some(u64::MAX), &doc.to_string()).unwrap(), doc);
        let duplicate = doc.to_string().replace("\"claimPermit\":true", "\"claimPermit\":false,\"claimPermit\":true");
        assert!(rules.check(17, q, Some(u64::MAX), &duplicate).is_err());
    }

    #[test]
    fn round_observation_binds_child_budget_and_candidate_without_inventing_a_permit() {
        let (rules, q, mut doc) = fixture();
        let check = |doc: &Value| rules.check(17, q, Some(u64::MAX), &doc.to_string());
        for (path, value) in [
            ("/sample/market/tip", json!(h(18))),
            ("/sample/market/claim", json!(h(19))),
            ("/sample/market/sample/claimBudget/reserved", json!("0")),
            ("/sample/market/daa", json!("18")),
            ("/sample/producer/childIndex", json!(2)),
            ("/sample/producer/permitId", json!(h(20))),
            ("/sample/candidateDaa", json!("19")),
            ("/sample/candidateDaa", json!("16")),
            ("/sample/globalOrderShortfalls", json!(["orders"])),
            ("/sample/reservationStatus", json!("expired")),
            ("/signingAuthorized", json!(true)),
            ("/status", json!("pending")),
        ] {
            let mut different = doc.clone();
            *different.pointer_mut(path).unwrap() = value;
            assert!(check(&different).is_err(), "{path}");
        }
        for (state, permit) in [("lane-unobserved", Value::Null), ("no-scheduled-permit", json!(false))] {
            doc["sample"]["producer"] = json!({"status":state,"claimPermit":permit});
            assert_eq!(check(&doc).unwrap()["sample"]["producer"]["claimPermit"], permit);
            doc["sample"]["producer"] = json!({"status":state});
            assert!(check(&doc).is_err());
        }
        doc["status"] = json!("pending");
        doc["sample"] = Value::Null;
        assert!(check(&doc).unwrap()["sample"].is_null());
    }
}
