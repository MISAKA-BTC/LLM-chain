//! Local checks over the same selected view and exact finite grants used for signing.
use super::*;
use std::time::{Duration, Instant};

/// Watch only missing public records. A new file wakes the ordinary admission
/// checks, never a signer. Unchanged DAG polls do not rescan chain history.
#[derive(Default)]
pub(super) struct MissingRecords {
    paths: Vec<PathBuf>,
    checked: Option<Instant>,
}
impl MissingRecords {
    pub(super) fn replace(&mut self, paths: Vec<PathBuf>) {
        self.paths = paths;
        self.checked = None;
    }

    pub(super) fn arrived(&mut self, now: Instant) -> Result<bool, CliError> {
        if self.paths.is_empty() || self.checked.is_some_and(|last| now.saturating_duration_since(last) < Duration::from_millis(500)) {
            return Ok(false);
        }
        self.checked = Some(now);
        for path in &self.paths {
            if path.try_exists().map_err(error)? {
                self.paths.clear();
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The owner deadline and the original EXEC deadline are exclusive. No
/// estimate from an older candidate may authorize a fee or extend either.
pub(super) fn check_quote(
    quote: &Value,
    parent: Hash64,
    head: (Hash64, u64, u64),
    virtual_daa: u64,
    slot: u64,
    registration: Hash64,
    fees: &[&Funding],
) -> CliResult {
    if quote["point"] != json!(parent)
        || quote["freezeParent"] != json!(head.0)
        || quote["candidateBlue"].as_u64().is_none_or(|blue| blue <= head.1)
        || virtual_daa < head.2
        || quote["candidateDaa"].as_u64() != Some(virtual_daa)
        || quote["slot"].as_u64() != Some(slot)
        || quote["registrationKey"] != json!(registration)
        || quote["fundingConsent"] != json!(Hash64::from_bytes(Moe2ExecSlot::consent_ref(registration.as_bytes(), slot)))
        || quote["privateKeyReads"] != 0
        || quote["signatures"] != 0
        || quote["fundsCommitted"] != false
    {
        return Err(error("follow-on quote differs from the selected candidate, unsigned opening or slot"));
    }
    let rows = quote["feeQuotes"].as_array().ok_or_else(|| error("follow-on quote has no registration fees"))?;
    if rows.len() != fees.len() || rows.is_empty() {
        return Err(error("follow-on quote changes the number of authorized carriers"));
    }
    for (row, fee) in rows.iter().zip(fees) {
        if row["fundingOutpoint"] != json!(fee.point)
            || row["inputSompi"].as_u64() != Some(fee.output.value)
            || row["acceptingDaa"].as_u64() != Some(fee.accepting_daa)
            || row["scriptPublicKey"] != json!(fee.output.script_public_key)
            || row["feeCapSompi"].as_u64() != Some(fee.approved_fee_cap())
            || row["feeSompi"].as_u64().is_none_or(|paid| {
                paid > fee.approved_fee_cap()
                    || row["changeSompi"].as_u64().and_then(|change| change.checked_add(paid)) != Some(fee.output.value)
            })
        {
            return Err(error("follow-on carrier quote differs from its original fee grant or change"));
        }
    }
    Ok(())
}

pub(super) fn usable_service(native: &Value, deadline: u64, candidate_daa: u64) -> bool {
    native["funded"] == true
        && native.get("failedAt") == Some(&Value::Null)
        && native["claimUse"]["claim"] == json!(Hash64::default())
        && native["deadlineExclusiveDaa"].as_u64() == Some(deadline)
        && candidate_daa < deadline
}

/// Verify the two future response inputs at the supplier's actual bond owner.
/// The network's per-turn coverage checks still run on Original submission.
pub(in crate::paid_submission) async fn response_hold(
    node: &wallet::NodeView,
    state: &PalwChainStateV2,
    miner: &misaka_cli::paid_hex64::MinerAuthorization,
) -> Result<Option<TransactionOutpoint>, CliError> {
    let Some(points) = miner.public_funding().map_err(error)?.replies else { return Ok(None) };
    // protected_bonds yields producer first and the optional supplier second.
    let point = miner
        .protected_bonds()
        .map_err(error)?
        .nth(1)
        .ok_or_else(|| error("supplier response authorization lacks its bond"))?;
    let Some(owner) = state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)) else { return Ok(Some(point)) };
    let payload = kaspa_hashes::blake2b_512_address_payload(&owner.pubkey);
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
    let address = kaspa_txscript::extract_script_pub_key_address(&script, node.params.prefix()).map_err(error)?;
    let available = wallet::page_all(node, &address).await?;
    let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
    for point in points {
        let wire = kaspa_rpc_core::RpcTransactionOutpoint::from(point);
        if !available.iter().any(|u| u.outpoint == point && u.amount > 0 && u.selectable() && u.entry.script_public_key == script)
            || pending
                .iter()
                .flat_map(|group| group.sending.iter().chain(&group.receiving))
                .any(|entry| entry.transaction.inputs.iter().any(|input| input.previous_outpoint == wire))
        {
            return Ok(Some(point));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_role_file_wakes_the_same_view_only_on_arrival() {
        let temp = tempfile::tempdir().unwrap();
        let mut watch = MissingRecords::default();
        let now = Instant::now();
        assert!(!watch.arrived(now).unwrap());
        let first = temp.path().join("opening");
        let second = temp.path().join("deal");
        watch.replace(vec![first.clone(), second.clone()]);
        assert!(!watch.arrived(now).unwrap());
        std::fs::write(&second, b"arrived").unwrap();
        assert!(!watch.arrived(now + Duration::from_millis(499)).unwrap());
        assert!(watch.arrived(now + Duration::from_millis(500)).unwrap());
        assert!(!watch.arrived(now + Duration::from_secs(1)).unwrap());
        watch.replace(vec![first.clone()]);
        assert!(!watch.arrived(now + Duration::from_secs(1)).unwrap());
        std::fs::write(first, b"arrived").unwrap();
        assert!(watch.arrived(now + Duration::from_secs(2)).unwrap());
    }

    #[test]
    fn an_exhausted_or_previously_used_service_cannot_back_a_fresh_order() {
        let eligible = json!({"funded":true,"failedAt":null,"claimUse":{"claim":Hash64::default()},"deadlineExclusiveDaa":200});
        assert!(usable_service(&eligible, 200, 199));
        assert!(!usable_service(&eligible, 200, 200));
        assert!(!usable_service(&eligible, 201, 199));
        for (field, value) in
            [("funded", json!(false)), ("failedAt", json!({"stage":1})), ("claimUse", json!({"claim":Hash64::from_u64_word(3)}))]
        {
            let mut stale = eligible.clone();
            stale[field] = value;
            assert!(!usable_service(&stale, 200, 199));
        }
        let mut absent = eligible;
        absent.as_object_mut().unwrap().remove("failedAt");
        assert!(!usable_service(&absent, 200, 199));
    }

    #[test]
    fn unsigned_quote_cannot_change_the_worker_view_or_redirect_a_fee() {
        let h = Hash64::from_u64_word;
        let point = TransactionOutpoint::new(h(1), 2);
        let funding: Funding = serde_json::from_value(json!({"point":point,"output":{"value":1000,"scriptPublicKey":"000051"},
            "accepting_daa":3,"payer_seed":"never-read","fee_cap":100}))
        .unwrap();
        let consent = Hash64::from_bytes(Moe2ExecSlot::consent_ref(h(8).as_bytes(), 4));
        let quote = json!({"point":h(2),"freezeParent":h(3),"candidateBlue":11,"candidateDaa":7,"registrationKey":h(8),
            "slot":4,"fundingConsent":consent,"privateKeyReads":0,"signatures":0,"fundsCommitted":false,
            "feeQuotes":[{"fundingOutpoint":point,"inputSompi":1000,"acceptingDaa":3,"scriptPublicKey":funding.output.script_public_key,
                "feeCapSompi":100,"feeSompi":100,"changeSompi":900}]});
        let check = |row: &Value| check_quote(row, h(2), (h(3), 10, 7), 7, 4, h(8), &[&funding]);
        check(&quote).unwrap();
        for (field, value) in [
            ("/point", json!(h(5))),
            ("/freezeParent", json!(h(6))),
            ("/candidateBlue", json!(10)),
            ("/candidateDaa", json!(8)),
            ("/slot", json!(5)),
            ("/registrationKey", json!(h(9))),
            ("/fundingConsent", json!(h(9))),
            ("/signatures", json!(1)),
            ("/fundsCommitted", json!(true)),
            ("/feeQuotes/0/feeCapSompi", json!(101)),
            ("/feeQuotes/0/fundingOutpoint", json!(TransactionOutpoint::new(h(1), 3))),
            ("/feeQuotes/0/scriptPublicKey", json!("000052")),
            ("/feeQuotes/0/changeSompi", json!(u64::MAX)),
            ("/feeQuotes/0/acceptingDaa", json!(4)),
            ("/feeQuotes", json!([])),
        ] {
            let mut stale = quote.clone();
            *stale.pointer_mut(field).unwrap() = value;
            assert!(check(&stale).is_err(), "{field}");
        }
        let mut expensive = quote;
        expensive["feeQuotes"][0]["feeSompi"] = json!(101);
        expensive["feeQuotes"][0]["changeSompi"] = json!(899);
        assert!(check(&expensive).is_err());
    }
}

/// Join C1 to the existing local EXEC grant transaction. The carrier signer
/// remains separate. A saved pre-upgrade packet has its original key set.
pub(super) fn bind_c1(
    journal: &Path,
    pin: &mut Value,
    replay: bool,
    claim: Hash64,
    index: usize,
    point: TransactionOutpoint,
) -> Result<Option<TransactionOutpoint>, CliError> {
    let record = json!({"claim":claim,"job":index,"outpoint":point});
    if replay {
        let saved = signing_journal::read::<Value>(&journal.with_extension("reserved"), 4096)?
            .ok_or_else(|| error("missing protected follow-on reservation"))?;
        let Some(prior) = saved["pin"].get("followOnC1") else { return Ok(None) };
        if *prior != record {
            return Err(error("retained follow-on C1 reservation changed its claim, job or input"));
        }
    }
    pin["followOnC1"] = record;
    Ok(Some(point))
}

#[cfg(test)]
#[test]
fn c1_grant_cannot_follow_a_second_target_and_legacy_packets_keep_the_old_key_set() {
    let root = tempfile::tempdir().unwrap();
    let h = Hash64::from_u64_word;
    let journal = root.path().join("miner");
    let first = TransactionOutpoint::new(h(1), 0);
    let other = TransactionOutpoint::new(h(1), 1);
    let mut pin = json!({});
    assert_eq!(bind_c1(&journal, &mut pin, false, h(2), 0, first).unwrap(), Some(first));
    signing_journal::retain(&journal.with_extension("reserved"), &json!({"pin":pin}), 4096).unwrap();
    let mut resumed = json!({});
    assert_eq!(bind_c1(&journal, &mut resumed, true, h(2), 0, first).unwrap(), Some(first));
    assert_eq!(resumed, pin);
    for (claim, index, point) in [(h(3), 0, first), (h(2), 1, first), (h(2), 0, other)] {
        assert!(bind_c1(&journal, &mut json!({}), true, claim, index, point).is_err());
    }
    let old = root.path().join("legacy");
    signing_journal::retain(&old.with_extension("reserved"), &json!({"pin":{}}), 4096).unwrap();
    let mut legacy = json!({});
    assert_eq!(bind_c1(&old, &mut legacy, true, h(2), 0, first).unwrap(), None);
    assert_eq!(legacy, json!({}));
}

/// Re-open the original service principal at the synchronized candidate.
/// A service coin is deliberately locked to its PLAN6 and therefore cannot
/// be checked as a freely spendable carrier. Already paid stages retain
/// their rooted change chain and never acquire another original allowance.
pub(super) async fn service_backed(
    node: &wallet::NodeView,
    view: &PalwStateCarriageVerifiedV1,
    sink: Hash64,
    sponsor: &[u8],
    service: &[Option<Funding>],
    sources: &[TransactionOutpoint],
) -> Result<bool, CliError> {
    let owner = kaspa_hashes::blake2b_512_address_payload(sponsor);
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&owner.as_bytes());
    if service.iter().any(|row| row.as_ref().is_none_or(|fee| fee.output.script_public_key != script || fee.output.value == 0)) {
        return Err(error("service funding differs from the PLAN6 sponsor"));
    }
    if sources.is_empty() || sources.len() > 64 || sources.iter().collect::<HashSet<_>>().len() != sources.len() {
        return Ok(false);
    }
    let locks: HashSet<_> = view.state.gc2_native_locked_fee_outpoints().map_err(error)?.into_iter().collect();
    if sources.iter().any(|point| !locks.contains(point)) {
        return Ok(false);
    }
    let outpoints: Vec<_> = sources.iter().map(|p| format!("{}:{}", p.transaction_id, p.index)).collect();
    let response = node
        .client
        .get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
            reserve_blocks: Vec::new(),
            outpoints: outpoints.clone(),
        })
        .await
        .map_err(error)?;
    if !response.available
        || response.sink != sink.to_string()
        || response.virtual_daa != node.virtual_daa
        || !response.reserve_balances.is_empty()
        || response.outpoints.len() != sources.len()
    {
        return Ok(false);
    }
    let script_hex = faster_hex::hex_string(script.script());
    for ((row, expected), point) in response.outpoints.iter().zip(&outpoints).zip(sources) {
        if &row.outpoint != expected
            || !row.present
            || row.amount == 0
            || row.script_version != script.version()
            || row.script_hex != script_hex
            || row.block_daa_score > response.virtual_daa
            || row.is_coinbase
                && row.block_daa_score.checked_add(node.params.coinbase_maturity()).is_none_or(|at| at > response.virtual_daa)
        {
            return Ok(false);
        }
        if let Some(grant) = service.iter().flatten().find(|fee| fee.point == *point)
            && (grant.output.value != row.amount || grant.accepting_daa != row.block_daa_score)
        {
            return Err(error("service budget face value or accepting DAA differs from the selected UTXO"));
        }
    }
    Ok(true)
}
