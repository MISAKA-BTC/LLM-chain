//! The op14 carrier is a separate, ordinary ALL spend. Neither of the
//! two signatures inside its payload authorizes this transaction.
use super::selected::fee::{discover, ordinary};
use super::*;
use crate::positive_source::selected_fee_coin;
use kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1;
use kaspa_consensus_core::{
    constants::MAX_SOMPI,
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    mass::{
        MLDSA87_P2PKH_UNLOCK_BYTES as UNLOCK, MassCalculator, PQ_PRODUCTION_MINIMUM_RELAY_TRANSACTION_FEE as RATE,
        below_native_dust_threshold, minimum_relay_fee_for_mass,
    },
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    tx::PopulatedTransaction,
};
use kaspa_hashes::blake2b_512_address_payload;
use kaspa_rpc_core::RpcHeader;
use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder, verify_mldsa87_with_context};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Relay registration payload, transaction or signature mismatch")
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "Relay registration needs a distinct live fee input, sufficient cap and relayable change",
    )
}

/// An unsigned carrier and its selected ordinary UTXO. The planned fee
/// split is not evidence that the registration was accepted or charged.
pub struct CaseRelayRegistration {
    tx: Transaction,
    entry: UtxoEntry,
    key: [u8; PUBKEY_BYTES],
    fees: Fees,
    storage: u64,
}

impl CaseRelayRegistration {
    pub fn transaction(&self) -> &Transaction {
        &self.tx
    }

    pub fn entry(&self) -> &UtxoEntry {
        &self.entry
    }

    pub fn gross_fee(&self) -> u64 {
        self.fees.gross_fee()
    }

    pub fn signing_hash(&self) -> Hash64 {
        let populated = PopulatedTransaction::new(&self.tx, vec![self.entry.clone()]);
        calc_mldsa87_signature_hash(&populated, 0, SIG_HASH_ALL, &Mldsa87SigHashReusedValuesUnsync::new())
    }

    /// Check the literal signed carrier, including fields outside the ID.
    /// Reprice and recheck the selected inputs before handing it to Full.
    pub fn verify_signed(&self, tx: &Transaction) -> io::Result<()> {
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        if input.signature_script.len() != UNLOCK
            || tx.outputs != self.tx.outputs
            || tx.payload != self.tx.payload
            || tx.mass() != self.storage
            || !tx.id_is_current()
        {
            return Err(invalid());
        }
        let mut unsigned = tx.clone();
        unsigned.inputs[0].signature_script.clear();
        if unsigned != self.tx || p2pkh_mldsa87_payload(&self.entry.script_public_key) != Some(blake2b_512_address_payload(&self.key))
        {
            return Err(invalid());
        }
        check_all_unlock(&input.signature_script, &self.key, self.signing_hash())
    }
}

// The key can be recovered from an archived, selected ALL spend after
// its input has moved. Framing alone never authenticates an input.
pub(super) fn all_unlock(script: &[u8]) -> io::Result<(&[u8; PUBKEY_BYTES], &[u8])> {
    if script.len() != UNLOCK {
        return Err(invalid());
    }
    let data = &script[3..3 + SIGNATURE_BYTES + 1];
    let key: &[u8; PUBKEY_BYTES] = script[UNLOCK - PUBKEY_BYTES..].try_into().map_err(|_| invalid())?;
    let canonical = ScriptBuilder::new().add_data(data).and_then(|b| b.add_data(key)).map_err(|_| invalid())?.drain();
    if data[SIGNATURE_BYTES] != SIG_HASH_ALL.to_u8() || canonical != script {
        return Err(invalid());
    }
    Ok((key, &data[..SIGNATURE_BYTES]))
}

pub(super) fn check_all_unlock(script: &[u8], key: &[u8; PUBKEY_BYTES], hash: Hash64) -> io::Result<()> {
    let (actual, signature) = all_unlock(script)?;
    if actual != key
        || !verify_mldsa87_with_context(key, hash.as_byte_slice(), signature, MLDSA87_TX_CONTEXT).map_err(|_| invalid())?
    {
        return Err(invalid());
    }
    Ok(())
}

struct Registration<'a> {
    params: &'a Params,
    now: u64,
    excluded: [TransactionOutpoint; 5],
    key: &'a [u8; PUBKEY_BYTES],
    payload: &'a [u8],
    metadata: u64,
    cap: u64,
}

impl Registration<'_> {
    fn eligible(&self, point: TransactionOutpoint, entry: &UtxoEntry) -> bool {
        !self.excluded.contains(&point)
            && self.metadata > 0
            && self.metadata <= self.cap
            && entry.amount >= self.metadata
            && ordinary(self.params, self.now, point, entry, blake2b_512_address_payload(self.key))
    }

    fn quote(&self, point: TransactionOutpoint, entry: &UtxoEntry) -> Option<CaseRelayRegistration> {
        if !self.eligible(point, entry) || self.params.max_tx_inputs == 0 || UNLOCK > self.params.max_signature_script_len {
            return None;
        }
        let calc = MassCalculator::new_with_consensus_params(self.params);
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, vec![0; UNLOCK], 0, 1)],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            self.payload.to_vec(),
        );
        // Mempool prices the gross fee. Native acceptance deducts metadata
        // from that same fee. The ordinary selected input excludes bond and
        // escrow burns, and this op14 pays no TIR, batch or close rent.
        let price = |tx: &Transaction| {
            let mass = calc.calc_non_contextual_masses(tx);
            minimum_relay_fee_for_mass(mass.compute_mass, RATE).max(self.metadata)
        };
        let mut gross = price(&tx);
        if entry.amount != gross {
            if entry.amount < gross
                || self.params.max_tx_outputs == 0
                || entry.script_public_key.script().len() > self.params.max_script_public_key_len
            {
                return None;
            }
            tx.outputs.push(TransactionOutput::new(1, entry.script_public_key.clone()));
            gross = price(&tx);
            tx.outputs[0].value = entry.amount.checked_sub(gross)?;
            if below_native_dust_threshold(&tx.outputs[0], RATE) {
                return None;
            }
        }
        if gross > self.cap {
            return None;
        }
        let fees = Fees::new(gross, 0, gross, gross).ok()?.plan_registration_charge(self.metadata).ok()?;
        let storage = calc.calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()]))?.storage_mass;
        if calc.calc_non_contextual_masses(&tx).max().max(storage) > self.params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS) {
            return None;
        }
        tx.inputs[0].signature_script.clear();
        tx.set_mass(storage);
        tx.finalize();
        Some(CaseRelayRegistration { tx, entry: entry.clone(), key: *self.key, fees, storage })
    }
}

fn placeholder_payload(terms: FundingRelayTermsV2, frame_bytes: u64) -> io::Result<Vec<u8>> {
    let body = FundingRelayRegistrationBodyV2 {
        version: CONTRACT_VERSION,
        revision: CONTRACT_REVISION,
        operation: FUNDING_RELAY_OPERATION_V2,
        terms,
        purpose_signature: [0; SIGNATURE_BYTES],
        relay_signature: [0; SIGNATURE_BYTES],
    };
    let mut payload = vec![1, 0, 176];
    borsh::to_writer(&mut payload, &body)?;
    if payload.len() as u64 != frame_bytes.checked_add(3).ok_or_else(invalid)? {
        return Err(invalid());
    }
    Ok(payload)
}

impl CaseRelayPlan {
    /// Price a separately funded op14 for these exact R2 signatures.
    /// Pass the original fee outpoint on resume. Never infer registration
    /// success or absence from a transaction ID or a failed pending read.
    pub async fn prepare_selected_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        payload: &[u8],
        fee_key: &[u8; PUBKEY_BYTES],
        gross_fee_cap: u64,
        fixed: Option<TransactionOutpoint>,
    ) -> io::Result<CaseRelayRegistration> {
        self.check_registration_payload(payload)?;
        self.quote_selected(client, params, report, payload, fee_key, gross_fee_cap, fixed).await
    }

    /// Check sufficient ordinary funding before asking for either consent.
    /// Only the fixed serialized length matters here. No packet is exported.
    pub async fn check_payer_registration_cost(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        cap: u64,
        point: Option<TransactionOutpoint>,
    ) -> io::Result<(TransactionOutpoint, u64)> {
        // The fixed-size quote was derived from these exact terms. Keep
        // the two large placeholder signatures out of the async frame.
        let payload = placeholder_payload(self.terms, self.quote.usage.frame_bytes)?;
        let plan = self.quote_selected(client, params, report, &payload, &self.key, cap, point).await?;
        Ok((plan.transaction().inputs[0].previous_outpoint, plan.gross_fee()))
    }

    async fn quote_selected(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        payload: &[u8],
        fee_key: &[u8; PUBKEY_BYTES],
        gross_fee_cap: u64,
        fixed: Option<TransactionOutpoint>,
    ) -> io::Result<CaseRelayRegistration> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let now = s.close.now_daa;
        if self.quote.fee == 0
            || self.quote.fee > gross_fee_cap
            || gross_fee_cap > MAX_SOMPI
            || self.quote.fee > self.terms.max_metadata_fee
            || now >= self.terms.register_before_daa
            || report.genesis != params.genesis.hash
            || !self.spend.id_is_current()
        {
            return Err(unavailable());
        }
        let fee_point = self.spend.inputs.get(1).ok_or_else(invalid)?.previous_outpoint;
        let window = CaseRelayWindow {
            registration_daa: now,
            register_before_daa: self.terms.register_before_daa,
            funding_admission_before_daa: self.terms.funding_admission_before_daa,
            custody_until_daa: self.terms.custody_until_daa,
            max_metadata_fee: self.terms.max_metadata_fee,
        };
        let refreshed = self
            .candidate
            .prepare_selected_case_relay(client, params, report, window, (fee_point, &self.fee_entry, self.external_fee))
            .await?;
        if refreshed.key != self.key
            || refreshed.terms != self.terms
            || refreshed.quote != self.quote
            || refreshed.debit_entry != self.debit_entry
            || refreshed.spend != self.spend
        {
            return Err(held());
        }
        drop(refreshed);
        let request = Registration {
            params,
            now,
            excluded: [
                s.original,
                self.candidate.debit,
                fee_point,
                native_assignment_outpoint_v2(self.terms.funding_outpoint),
                native_assignment_outpoint_v2(self.terms.payer_bond),
            ],
            key: fee_key,
            payload,
            metadata: self.quote.fee,
            cap: gross_fee_cap,
        };
        let registration = if let Some(point) = fixed {
            let entry = selected_fee_coin(client, report, point).await?.ok_or_else(unavailable)?;
            request.quote(point, &entry).ok_or_else(unavailable)?
        } else {
            discover(
                client,
                report,
                params,
                blake2b_512_address_payload(fee_key),
                |p, e| request.eligible(p, e),
                |p, e| request.quote(p, e),
            )
            .await?
        };
        let point = registration.tx.inputs[0].previous_outpoint;
        if selected_fee_coin(client, report, fee_point).await?.as_ref() != Some(&self.fee_entry)
            || selected_fee_coin(client, report, point).await?.as_ref() != Some(&registration.entry)
        {
            return Err(unavailable());
        }
        Ok(registration)
    }

    fn check_registration_payload(&self, payload: &[u8]) -> io::Result<()> {
        let raw = payload.strip_prefix(&[1, 0, 176]).ok_or_else(invalid)?;
        let body = FundingRelayRegistrationBodyV2::decode(raw, self.quote.usage.frame_bytes).map_err(|_| invalid())?;
        if body.terms != self.terms || !funding_relay_carrier_matches_v2(&body, payload) {
            return Err(invalid());
        }
        check_signatures(&body, &self.key)
    }
}

fn checkpoint_missing() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected payment requires its original committed parent")
}

// Header H commits the state of its selected parent. Do not silently
// replace an unavailable historical checkpoint with the latest state.
pub(super) async fn checkpoint(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    block: Hash64,
) -> io::Result<(PalwStateCarriageVerifiedV1, RpcHeader)> {
    let raw = client.get_block(block, false).await.map_err(|_| missing_history())?;
    let info = raw.verbose_data.ok_or_else(missing_history)?;
    if !info.is_chain_block
        || info.hash != block
        || raw.header.hash != block
        || Header::try_from(&raw.header).map_err(|_| invalid())?.hash != block
    {
        return Err(checkpoint_missing());
    }
    let mut view = crate::state_carriage_rpc::fetch_pinned_carriage(client, params, block).await.map_err(|_| missing_history())?;
    if view.parent != info.selected_parent_hash || view.committed_root != raw.header.palw_state_root {
        return Err(checkpoint_missing());
    }
    // Only the decoded view is used below. Release the transfer buffer.
    view.carriage = Vec::new();
    Ok((view, raw.header))
}

// Read the committed post-state, never a newer payment or the pre-state.
pub(super) async fn after_settlement(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    accepting_block: Hash64,
    accepted_daa: u64,
) -> io::Result<PalwStateCarriageVerifiedV1> {
    let (view, _) = Box::pin(after_with_header(client, params, accepting_block, accepted_daa)).await?;
    Ok(view)
}

// A consecutive Case debit can reuse this same published parent.
// Keep the child header so its acceptance scores are checked as well.
pub(super) async fn after_with_header(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    accepting_block: Hash64,
    accepted_daa: u64,
) -> io::Result<(PalwStateCarriageVerifiedV1, RpcHeader)> {
    let path = client.get_virtual_chain_from_block(accepting_block, false, Some(0)).await.map_err(|_| missing_history())?;
    if !path.removed_chain_block_hashes.is_empty() {
        return Err(held());
    }
    let child = path.added_chain_block_hashes.first().copied().ok_or_else(missing_history)?;
    drop(path);
    let (after, header) = Box::pin(checkpoint(client, params, child)).await?;
    if after.parent != accepting_block || after.parent_daa != accepted_daa {
        return Err(held());
    }
    Ok((after, header))
}

mod assignment;
pub(super) mod case;
pub use assignment::{
    AssignmentRefundReceipt, AssignmentRefundSpend, AssignmentRegistrationPlan, SavedAssignmentRegistration,
    plan_assignment_registration, resume_assignment_refund, selected_assignment_refund_receipt,
};

#[cfg(test)]
mod tests;
