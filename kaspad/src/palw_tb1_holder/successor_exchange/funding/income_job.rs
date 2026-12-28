//! A V1 observation preserves the first spend. This disposable projection
//! describes direct Job funding at one publication only. It is never restored
//! as an authorization, a payment, a second coin, or a reason to skip a read.
use super::*;
use kaspa_consensus_core::{
    blockstatus::BlockStatus,
    dns_finality::coinbase_spend_settled,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_autonomous_income::{checked_income_block, credit::included_at},
    palw_fast_final600::offer::{self, JobOfferV1},
    tx::UtxoEntry,
};
use std::io::Write;

// Decode only to locate the immutable selected record. Neither the frame
// nor the action id establishes acceptance or payment by this payer.
pub(super) fn offer_hint(payload: &[u8]) -> io::Result<Option<JobOfferV1>> {
    if !offer::is_payload(payload) {
        return Ok(None);
    }
    let bad = || invalid("SigningStateUncertain: malformed retained Job carrier");
    let (size, rest) = payload[offer::TAG.len()..].split_first_chunk::<4>().ok_or_else(bad)?;
    let size = u32::from_le_bytes(*size) as usize;
    if size == 0 || size > offer::MAX_BODY_BYTES || rest.len() != size + 3 * MLDSA87_SIGNATURE_LEN {
        return Err(bad());
    }
    let offer: JobOfferV1 = borsh::from_slice(&rest[..size]).map_err(|_| bad())?;
    if !payload.starts_with(&offer.message()?) {
        return Err(bad());
    }
    Ok(Some(offer))
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    state_root: Hash64,
    carrier_block: Hash64,
    carrier_index: u32,
    accepting_block: Hash64,
    accepting_daa: u64,
    change_live: bool,
    // Shares are attribution only. The one outpoint and the fee are
    // recorded once even if several same-model Claims were pooled.
    matching_claims: Vec<Hash64>,
}

fn exact_carrier(block: &[Transaction], original: &Transaction, message: &[u8]) -> io::Result<Option<u32>> {
    let mut matches = block
        .iter()
        .enumerate()
        .filter(|(_, tx)| tx.payload.len() == message.len() + 3 * MLDSA87_SIGNATURE_LEN && tx.payload.starts_with(message));
    let Some((i, tx)) = matches.next() else { return Ok(None) };
    if matches.next().is_some() || tx != original || !tx.id_is_current() {
        return Ok(None);
    }
    Ok(Some(u32::try_from(i).map_err(|_| invalid("Job carrier index overflow"))?))
}

fn history_error(err: kaspa_consensus_core::errors::consensus::ConsensusError) -> io::Error {
    use kaspa_consensus_core::errors::consensus::ConsensusError::{BlockNotFound, HeaderNotFound, MissingData};
    match err {
        BlockNotFound(_) | HeaderNotFound(_) | MissingData(_) => io::Error::new(io::ErrorKind::WouldBlock, err),
        _ => err.into_history_io_v1(),
    }
}

fn selected(
    native: &dyn ConsensusApi,
    config: &Config,
    tip: Hash64,
    proof: &NativeServiceIncomeV1,
    tx: &Transaction,
    offer: &JobOfferV1,
) -> io::Result<Option<Accepted>> {
    let mut point = None;
    let mut matching_claims = Vec::new();
    let mut root = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if root.replace(state.state_root()).is_some() || state.last_point().is_none_or(|p| p.block != tip) {
            return Err(invalid("wrong selected Job snapshot"));
        }
        let Some(job) = state.fast_cycle_offer(offer.id())? else { return Ok(()) };
        if &job.offer != offer || job.reward_reservation != offer.reward_reservation() {
            return Err(invalid("selected Job differs from original contract"));
        }
        for event in &proof.events {
            if state.moe3_service_income_event(event.claim, proof.recipient)?.as_ref() != Some(event) {
                return Ok(());
            }
            let award = state.moe3_award_receipt(event.claim).ok_or_else(|| invalid("missing income award"))?;
            if award.block != event.award || award.work != event.work || !state.moe3_work_consumed(event.work) {
                return Err(invalid("selected income award changed"));
            }
            if award.model == offer.job.class_id {
                matching_claims.push(event.claim);
            }
        }
        point = Some(job.accepted);
        Ok(())
    })?;
    let state_root = root.ok_or(io::ErrorKind::WouldBlock)?;
    let Some(point) = point else { return Ok(None) };
    if point.block == tip || !native.palw_gc2_checked_ancestor_v1(point.block, tip)? {
        return Ok(None);
    }
    // The origin verifier already authenticated the payment and its child.
    let Some(credit) = native.palw_service_payment_child_v1(proof.payment_block, tip)? else {
        return Ok(None);
    };
    if credit == proof.payment_block || !native.palw_gc2_checked_ancestor_v1(credit, point.block)? {
        return Ok(None);
    }
    let Some(child) = native.palw_service_payment_child_v1(point.block, tip)? else { return Ok(None) };
    if child == point.block || !native.palw_gc2_checked_ancestor_v1(child, tip)? {
        return Ok(None);
    }
    let body = checked_income_block(native, point.block)?;
    if body.header.daa_score != point.daa_score || body.header.blue_score != point.blue_score {
        return Err(invalid("selected Job acceptance point changed"));
    }
    let Some(index) = exact_carrier(&body.transactions, tx, &offer.message()?)? else { return Ok(None) };
    let limits = config
        .params
        .isolated_gc2_profile_at(point.daa_score)
        .ok_or_else(|| invalid("missing accepted Job history profile"))?
        .manifest()
        .history;
    if !included_at(native, limits, child, tx.id(), Some((point.block, index)))? {
        return Ok(None);
    }
    if native.get_block_status_checked_v1(child).map_err(history_error)? != Some(BlockStatus::StatusUTXOValid) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let header = native.get_header(child).map_err(history_error)?;
    if header.hash != child || kaspa_consensus_core::hashing::header::hash(&header) != child {
        return Err(invalid("selected Job accepting header changed"));
    }
    if !coinbase_spend_settled(proof.utxo_daa, header.daa_score, config.params.coinbase_spend_maturity(), None) {
        return Ok(None);
    }
    // A live UTXO is not required once the exact acceptance is known. A
    // later confirmed action may already have spent this particular change.
    let change = TransactionOutpoint::new(tx.id(), 0);
    let entry = native.get_checked_selected_utxo_entry_v1(change)?;
    if native.get_checked_virtual_utxo_entry_v1(change)? != entry {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if let Some(coin) = &entry {
        let output = &tx.outputs[0];
        if *coin != UtxoEntry::new(output.value, output.script_public_key.clone(), header.daa_score, false) {
            return Err(invalid("Job change differs from accepted signed carrier"));
        }
    }
    Ok(Some(Accepted {
        state_root,
        carrier_block: point.block,
        carrier_index: index,
        accepting_block: child,
        accepting_daa: header.daa_score,
        change_live: entry.is_some(),
        matching_claims,
    }))
}

// One bounded, replaceable file per signed Job payment. In particular a
// pending history walk must not leave an earlier success on this same view.
fn publish(root: &Path, id: Hash64, value: &[u8], current: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let path = root.join(format!("autonomous-job-payment-{id}.json"));
    if value.len() > MAX_INCOME_BYTES {
        return Err(invalid("Job payment observation exceeds its bound"));
    }
    if bounded_packet(&path, MAX_INCOME_BYTES).map_err(journal_error)?.as_deref() == Some(value) {
        return current();
    }
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(journal_error)?;
    file.write_all(value).map_err(journal_error)?;
    file.as_file().sync_all().map_err(journal_error)?;
    current()?;
    file.persist(path).map_err(|err| journal_error(err.error))?;
    std::fs::File::open(root).and_then(|dir| dir.sync_all()).map_err(journal_error)?;
    current()
}

impl Policy {
    pub(super) fn observe_job_payment(
        &self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        view: (Hash64, u64, u64),
        record: &Reservation,
        tx: &Transaction,
        proof: &NativeServiceIncomeV1,
        offer: &JobOfferV1,
        current: impl Fn() -> io::Result<()>,
    ) -> io::Result<SpendRead> {
        let (tip, epoch, generation) = view;
        let read = (|| {
            let input = native.get_checked_selected_utxo_entry_v1(proof.outpoint)?;
            if native.get_checked_virtual_utxo_entry_v1(proof.outpoint)? != input {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if input.is_some() || !self.spent_income_selected(native, config, tip, proof)? {
                return Ok(None);
            }
            current()?;
            selected(native, config, tip, proof, tx, offer)
        })();
        current()?;
        let (status, accepted, result) = match read {
            Ok(Some(receipt)) => {
                if receipt.change_live {
                    self.reinvestment_evidence(root, record, tx, Some((tip, receipt.state_root, epoch)))?;
                }
                ("accepted", Some(receipt), SpendRead::SelectedJob)
            }
            Ok(None) => ("unconfirmed", None, SpendRead::Unconfirmed),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                ("unavailable", None, SpendRead::Pending { continues: native.palw_service_history_continues_v1(&err) })
            }
            Err(err) => return Err(err),
        };
        let id = digest(&borsh::to_vec(&(b"MISAKA/selected-job-payment/v1".as_slice(), self.id, record.action))?);
        let contributions: Vec<_> = proof
            .events
            .iter()
            .map(|event| {
                serde_json::json!({
                    "claim":event.claim, "work":event.work, "award":event.award, "sompi":event.sompi.to_string(),
                })
            })
            .collect();
        let value = serde_json::to_vec(&serde_json::json!({
            "version":1, "policy":self.id, "action":record.action, "incomeId":proof.id()?,
            "tip":tip, "epoch":epoch, "generation":generation, "status":status, "accepted":accepted,
            "contributions":contributions, "paymentBlock":proof.payment_block, "allocationBlock":proof.allocation_block,
            "input":proof.outpoint, "inputSompi":proof.sompi.to_string(), "feeSompi":record.fee_sompi.to_string(),
            "change":TransactionOutpoint::new(tx.id(),0), "changeSompi":tx.outputs[0].value.to_string(),
            "job":offer.job.job, "offer":offer.id(), "class":offer.job.class_id, "reservation":offer.reward_reservation(),
        }))?;
        publish(root, id, &value, current)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_fast_final600::offer::{OriginalFeeV1, StaticJobV1},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutput},
    };

    // Shape only. Native verification, owner signatures and acceptance are
    // deliberately absent. Frame decoding must never infer any of them.
    fn unadmitted() -> JobOfferV1 {
        let mut empty = io::Cursor::new(vec![0; offer::MAX_BODY_BYTES]);
        let h = Hash64::from_u64_word;
        JobOfferV1 {
            version: 1,
            network: h(1),
            profile: h(2),
            lease: h(3),
            source_anchor: h(4),
            cycle_sequence: 5,
            job: StaticJobV1::deserialize_reader(&mut empty).unwrap(),
            original_fee: OriginalFeeV1::deserialize_reader(&mut empty).unwrap(),
            review: None,
        }
    }

    fn carrier(offer: &JobOfferV1, input: TransactionOutpoint) -> Transaction {
        Transaction::new(
            0,
            vec![TransactionInput::new(input, vec![1], 0, 1)],
            vec![TransactionOutput::new(900, p2pkh_mldsa87_spk(&[7; 64]))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            offer.payload([&[0; MLDSA87_SIGNATURE_LEN]; 3]).unwrap(),
        )
    }

    #[test]
    fn direct_job_requires_the_unique_original_carrier_including_witness() {
        let offer = unadmitted();
        let tx = carrier(&offer, TransactionOutpoint::new(Hash64::from_u64_word(21), 0));
        let message = offer.message().unwrap();
        assert_eq!(offer_hint(&tx.payload).unwrap().as_ref(), Some(&offer));
        assert_eq!(offer_hint(b"other").unwrap(), None);
        assert!(offer_hint(&tx.payload[..tx.payload.len() - 1]).is_err());
        let mut wrong_version = tx.payload.clone();
        wrong_version[..8].copy_from_slice(offer::REVIEW_TAG);
        assert!(offer_hint(&wrong_version).is_err());
        let independent = carrier(&offer, TransactionOutpoint::new(Hash64::from_u64_word(22), 0));
        let mut changed_witness = tx.clone();
        changed_witness.inputs[0].signature_script = vec![2];
        let check = |block: &[Transaction]| exact_carrier(block, &tx, &message).unwrap();
        assert_eq!(check(&[Transaction::default(), tx.clone()]), Some(1));
        assert_eq!(check(&[independent.clone()]), None);
        assert_eq!(check(&[changed_witness]), None);
        assert_eq!(check(&[independent, tx.clone()]), None);
    }

    #[test]
    fn returned_input_revokes_the_job_while_missing_history_remains_unknown() {
        struct Ledger(io::Result<Option<UtxoEntry>>);
        impl ConsensusApi for Ledger {
            fn get_checked_selected_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                self.0.as_ref().cloned().map_err(|e| e.kind().into())
            }
            fn get_checked_virtual_utxo_entry_v1(&self, p: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                self.get_checked_selected_utxo_entry_v1(p)
            }
            fn palw_service_history_continues_v1(&self, _: &io::Error) -> bool {
                false
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let h = Hash64::from_u64_word;
        let mut policy = super::super::tests::open(root, 1, 1000).unwrap();
        let config = super::super::super::tests::fixture().0;
        let mut record = super::super::super::tests::record(20);
        record.source_class = SourceClass::EarnedServiceIncome;
        let proof = super::super::tests::proof(&policy, 20, 1000);
        policy.append_income(root, proof.clone()).unwrap();
        policy.add(record.clone()).unwrap();
        let offer = unadmitted();
        let tx = carrier(&offer, proof.outpoint);
        let id = digest(&borsh::to_vec(&(b"MISAKA/selected-job-payment/v1".as_slice(), policy.id, record.action)).unwrap());
        let path = root.join(format!("autonomous-job-payment-{id}.json"));
        let old = br#"{"status":"accepted"}"#;
        publish(root, id, old, || Ok(())).unwrap();
        assert_eq!(
            publish(root, id, b"stale", || Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(std::fs::read(&path).unwrap(), old);
        let probe = |generation, coin| {
            let result = policy.observe_job_payment(
                root,
                &Ledger(coin),
                &config,
                (h(42), 11, generation),
                &record,
                &tx,
                &proof,
                &offer,
                || Ok(()),
            );
            let row: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(row["generation"], generation);
            assert!(row["accepted"].is_null());
            assert_eq!(row["inputSompi"], "1000");
            assert_eq!(row["contributions"][0]["sompi"], "1000");
            assert_eq!(policy.reserved_sources.get(&proof.outpoint), Some(&record.action));
            (result, row)
        };
        let (missing, row) = probe(3, Err(io::ErrorKind::WouldBlock.into()));
        assert!(matches!(missing, Ok(SpendRead::Pending { .. })));
        assert_eq!(row["status"], "unavailable");
        let coin = UtxoEntry::new(1000, p2pkh_mldsa87_spk(&proof.recipient.as_bytes()), 14, true);
        let (reorg, row) = probe(4, Ok(Some(coin)));
        assert!(matches!(reorg, Ok(SpendRead::Unconfirmed)));
        assert_eq!(row["status"], "unconfirmed");
    }
}
