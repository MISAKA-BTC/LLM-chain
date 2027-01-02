//! Producer policy for the funded Original's inseparable lifecycle carriers.
use super::{Qf1OriginalCarrier, TAG, certified_registration_fields};
use crate::{
    Hash64,
    block::Block,
    config::params::Params,
    hashing::tx::hash,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{exec_registration::PRODUCER_TAG, material_supplier::FUNDED_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionId, TransactionOutpoint, UtxoEntry},
};
use std::collections::HashSet;

// Producer limits only. Leave an oversubscribed or ambiguous pool selection
// pending; do not use these limits to accept or reject a block.
pub const MAX_ROWS_PER_ROLE: usize = 8;
const MAX_FULL_CHECKS: usize = 32;
pub const MAX_SCAN_PER_ROLE: usize = 4 * MAX_ROWS_PER_ROLE;

pub mod attempt;
mod shortlist;
pub use shortlist::shortlist_originals;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OriginalTemplateRole {
    Original,
    Reference,
    Producer,
    Supplier,
}

pub fn original_template_role(tx: &Transaction) -> Option<OriginalTemplateRole> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    match tx.payload.get(..8)? {
        tag if tag == TAG => Some(OriginalTemplateRole::Original),
        tag if tag == PRODUCER_TAG => Some(OriginalTemplateRole::Producer),
        tag if tag == FUNDED_TAG => Some(OriginalTemplateRole::Supplier),
        _ if Moe2AwardReference::is_carrier(tx) => Some(OriginalTemplateRole::Reference),
        _ => None,
    }
}

/// Keep the historical classifier used by the signed physical quota
/// unchanged. Local selection and pre-submission review also see the
/// six-hour duty envelopes emitted by the resident producer.
pub fn local_original_template_role(tx: &Transaction) -> Option<OriginalTemplateRole> {
    use crate::palw_tb1::fast_court_consent::{self, DutyRoleV1};
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    match fast_court_consent::role(&tx.payload) {
        Some(DutyRoleV1::Miner) => Some(OriginalTemplateRole::Producer),
        Some(DutyRoleV1::Supplier) => Some(OriginalTemplateRole::Supplier),
        Some(DutyRoleV1::Panel) => None,
        None => original_template_role(tx),
    }
}

fn belongs_to_original(tx: &Transaction, fast: bool, registration: Hash64, claim: Hash64) -> bool {
    use crate::palw_tb1::fast_court_consent;
    if !fast {
        return fast_court_consent::role(&tx.payload).is_none();
    }
    fast_court_consent::original_template_terms(&tx.payload)
        .is_some_and(|terms| terms.registration == registration && terms.claim == claim)
}

/// A unique group whose existing Original and supplier authorities were
/// checked together against this template's selected view.
pub struct FundedOriginalTemplatePacket {
    conditional: Option<(Hash64, Moe2AwardReference, u64)>,
    member_ids: [TransactionId; 4],
    members: [Hash64; 4],
    response: [TransactionOutpoint; 2],
}

impl FundedOriginalTemplatePacket {
    pub fn physical_template_fits(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        blue: u64,
        daa: u64,
        transactions: &[Transaction],
        lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> std::io::Result<bool> {
        let Some((id, reference, archive)) = self.conditional else { return Ok(true) };
        state.gc2_original_template_fits(params, id, reference, blue, daa, archive, transactions, lookup)
    }
    pub fn member_ids(&self) -> &[TransactionId; 4] {
        &self.member_ids
    }

    pub fn contains(&self, tx: &Transaction) -> bool {
        self.members.contains(&hash(tx))
    }

    /// Test for the exact packet in an unfiltered validated selector batch.
    pub fn all_members_present(&self, txs: &[&Transaction]) -> bool {
        self.member_ids.iter().zip(self.members).all(|(id, expected)| txs.iter().any(|tx| tx.id() == *id && hash(tx) == expected))
    }

    pub fn complete(&self, txs: &[Transaction]) -> bool {
        let mut seen = HashSet::new();
        for tx in txs.iter().filter(|tx| local_original_template_role(tx).is_some()) {
            let id = hash(tx);
            if !self.members.contains(&id) || !seen.insert(id) {
                return false;
            }
        }
        seen.len() == self.members.len()
    }

    /// Remove an incomplete packet after selection while keeping each fee
    /// paired with its transaction.
    pub fn remove_if_incomplete(&self, txs: &mut Vec<Transaction>, fees: &mut Vec<u64>) {
        if self.complete(txs) {
            return;
        }
        assert_eq!(txs.len(), fees.len(), "template fee follows selected transaction");
        let mut original_index = 0;
        let mut retained = 0;
        txs.retain(|tx| {
            let keep = !self.contains(tx);
            if keep {
                fees[retained] = fees[original_index];
                retained += 1;
            }
            original_index += 1;
            keep
        });
        fees.truncate(retained);
    }

    /// Shared references still belong to other lifecycle transitions when
    /// no Original owns this template. Producer/supplier rows never ride
    /// separately in this funded Original producer lane.
    pub fn permits(selection: Option<&Self>, tx: &Transaction) -> bool {
        match (selection, local_original_template_role(tx)) {
            (Some(packet), Some(_)) => packet.contains(tx),
            (None, Some(OriginalTemplateRole::Original | OriginalTemplateRole::Producer | OriginalTemplateRole::Supplier)) => false,
            _ => selection.is_none_or(|packet| !tx.inputs.iter().any(|input| packet.response.contains(&input.previous_outpoint))),
        }
    }
}

/// Keep a pre-existing certified contract on its normal template path.
pub fn has_legacy_original_contract(
    transactions: &[&Transaction],
    params: &Params,
    state: &PalwChainStateV2,
    mut read_close: impl FnMut(Hash64) -> Option<Block>,
) -> bool {
    let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let original = transactions
        .iter()
        .find(|tx| local_original_template_role(tx) == Some(OriginalTemplateRole::Original))
        .and_then(|tx| Qf1OriginalCarrier::decode(&tx.payload).ok());
    let Some(original) = original else {
        return false;
    };
    transactions
        .iter()
        .filter(|tx| local_original_template_role(tx) == Some(OriginalTemplateRole::Reference))
        .take(MAX_ROWS_PER_ROLE)
        .any(|tx| {
            let Ok(source) = Moe2AwardSource::from_transactions([*tx]) else {
                return false;
            };
            let Some(close) = read_close(source.reference.close) else {
                return false;
            };
            let Ok((_, registration, _)) = certified_registration_fields(state, source, &close) else {
                return false;
            };
            registration.local_evidence_policy.is_none()
                && super::check_signed_result(state, source.reference, &original, &registration).is_ok()
                && super::signing_id(
                    &chain.as_bytes(),
                    &registration.key,
                    source.reference.slot,
                    &source.reference.attempt,
                    original.body,
                ) == source.reference.claim
        })
}

/// A shortlist, not an admission decision: complete packets still pass the
/// ordinary Original, supplier, response-funding and UTXO checks below. Charge
/// these signature checks to the same budget, and defer rather than return an
/// unexamined suffix when the budget is exhausted.
fn authenticate_producer_candidates<'a>(
    producers: &[&'a Transaction],
    state: &PalwChainStateV2,
    beneficiary: Hash64,
    message: &[u8; 64],
    checks: &mut usize,
) -> Option<Vec<&'a Transaction>> {
    let mut qualified = Vec::new();
    for &producer in producers {
        *checks = checks.checked_sub(1)?;
        if super::super::exec_registration::original_producer(std::slice::from_ref(producer), state, beneficiary, message)
            .is_ok_and(|bond| bond.is_some())
        {
            qualified.push(producer);
        }
    }
    Some(qualified)
}

/// Select the first Original with one fully authenticated completion.
/// Lookup must use the already pinned template snapshot. Group ambiguity,
/// missing state or unrelated valid transactions are producer deferrals.
#[allow(clippy::too_many_arguments)]
pub fn select_funded_original_packet<'a>(
    transactions: impl IntoIterator<Item = &'a Transaction>,
    params: &Params,
    state: &PalwChainStateV2,
    blue: u64,
    daa: u64,
    read_close: impl FnMut(Hash64) -> Option<Block>,
    lookup_utxo: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> Option<FundedOriginalTemplatePacket> {
    select_funded_original_packet_with_gc2(transactions, params, state, blue, daa, read_close, lookup_utxo, |_, _, _| None)
}

/// The additional callback is the native producer's independently verified
/// full GC2 input. It is not an RPC proposal and carries no candidate hash.
#[allow(clippy::too_many_arguments)]
pub fn select_funded_original_packet_with_gc2<'a>(
    transactions: impl IntoIterator<Item = &'a Transaction>,
    params: &Params,
    state: &PalwChainStateV2,
    blue: u64,
    daa: u64,
    read_close: impl FnMut(Hash64) -> Option<Block>,
    lookup_utxo: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    verify_gc2: impl FnMut(
        &Block,
        Moe2AwardReference,
        &Qf1OriginalCarrier<'_>,
    ) -> Option<crate::palw_gc2::original::VerifiedOriginalPacket>,
) -> Option<FundedOriginalTemplatePacket> {
    select_with_history(transactions, params, state, blue, daa, read_close, lookup_utxo, verify_gc2, None)
}

#[allow(clippy::too_many_arguments)]
pub fn select_with_history<'a>(
    transactions: impl IntoIterator<Item = &'a Transaction>,
    params: &Params,
    state: &PalwChainStateV2,
    blue: u64,
    daa: u64,
    mut read_close: impl FnMut(Hash64) -> Option<Block>,
    mut lookup_utxo: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    mut verify_gc2: impl FnMut(
        &Block,
        Moe2AwardReference,
        &Qf1OriginalCarrier<'_>,
    ) -> Option<crate::palw_gc2::original::VerifiedOriginalPacket>,
    history: Option<&dyn crate::api::ConsensusApi>,
) -> Option<FundedOriginalTemplatePacket> {
    let mut groups: [Vec<&Transaction>; 4] = std::array::from_fn(|_| Vec::new());
    for tx in transactions {
        if let Some(kind) = local_original_template_role(tx) {
            let candidate = &mut groups[kind as usize];
            if candidate.len() == MAX_ROWS_PER_ROLE {
                return None;
            }
            candidate.push(tx);
        }
    }
    let [originals, references, producers, suppliers] = groups;
    let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let mut checks = MAX_FULL_CHECKS;
    for original_tx in originals {
        let Ok(original) = Qf1OriginalCarrier::decode(&original_tx.payload) else {
            continue;
        };
        let mut matched = None;
        for reference_tx in &references {
            let Ok(source) = Moe2AwardSource::from_transactions([*reference_tx]) else {
                continue;
            };
            let reference = source.reference;
            let Some(close) = read_close(reference.close) else {
                continue;
            };
            let Ok((_, registration, _)) = certified_registration_fields(state, source, &close) else {
                continue;
            };
            if super::signing_id(&chain.as_bytes(), &registration.key, reference.slot, &reference.attempt, original.body)
                != reference.claim
            {
                continue;
            }
            let slot_key = Hash64::from_bytes(crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot::consent_ref(
                registration.key,
                reference.slot,
            ));
            if registration.gc2_terms.is_some()
                && !state.gc2_original_marker_permits(slot_key, registration.deadline_exclusive_daa, blue, daa).ok()?
            {
                continue;
            }
            let gc2 = if registration.gc2_terms.is_some() {
                checks = checks.checked_sub(1)?;
                let Some(packet) = verify_gc2(&close, reference, &original) else { continue };
                Some(packet)
            } else {
                None
            };
            // Consent signs the registration and slot, independently of the
            // supplier. Authenticate that side once before forming complete
            // packets so unrelated users cannot consume the full-check budget
            // through a producer/supplier Cartesian product.
            let message =
                super::super::exec_registration::producer_consent_message(&chain.as_bytes(), &registration.key, reference.slot);
            // Filter by the original signed coordinates before spending
            // limited verification turns on unrelated simultaneous winners.
            let belongs = |tx: &&Transaction| {
                belongs_to_original(tx, registration.fast_final.is_some(), Hash64::from_bytes(registration.key), reference.claim)
            };
            let producers: Vec<_> = producers.iter().copied().filter(belongs).collect();
            let suppliers: Vec<_> = suppliers.iter().copied().filter(belongs).collect();
            if producers.is_empty() || suppliers.is_empty() {
                continue;
            }
            let qualified_producers = if registration.ticket_qualified_panel {
                authenticate_producer_candidates(&producers, state, registration.beneficiary, &message, &mut checks)?
            } else {
                producers
            };
            // Reuse the same parent review only within this authenticated
            // reference. Never walk the branch for each supplier combination.
            if qualified_producers.is_empty() || suppliers.is_empty() {
                continue;
            }
            let edge = match (history, gc2.as_ref()) {
                (Some(native), None) => super::clock::check(params, state, native, &close, reference.slot, blue, daa).ok()?,
                _ => None,
            };
            for producer in qualified_producers {
                for supplier in &suppliers {
                    checks = checks.checked_sub(1)?;
                    let rows = [original_tx, *reference_tx, producer, *supplier];
                    let mut inputs = HashSet::new();
                    if rows.iter().flat_map(|tx| &tx.inputs).any(|input| !inputs.insert(input.previous_outpoint)) {
                        continue;
                    }
                    let native = rows.map(|tx| (*tx).clone());
                    let reviewed = match gc2.as_ref() {
                        Some(packet) => super::check_original_submission_gc2(params, state, &close, &native, blue, daa, packet),
                        None => super::check_original_submission_with_packet(params, state, &close, &native, blue, daa, None, edge),
                    };
                    let Ok(Some((terms, funding, local))) = reviewed else {
                        continue;
                    };
                    if !funding.covers_registration(params, state, terms, local, &mut lookup_utxo) {
                        continue;
                    }
                    if !state.minimal_supplier_pair_free(params, funding.inputs).ok()? {
                        continue;
                    }
                    if matched.is_some() {
                        return None;
                    }
                    let conditional = if gc2.is_some()
                        && let Some(id) = state.gc2_conditional_original_id(slot_key).ok()?
                        && state.gc2_selected_service_status(id).ok()? == Some(true)
                    {
                        // During selection the new header and coinbase are still being built.
                        // Charge their full signed source-body allowance here. The candidate
                        // verifier charges the exact archived bytes of both accepted bodies.
                        let archive = gc2
                            .as_ref()?
                            .storage_policy()?
                            .source_body_bytes
                            .checked_add(super::super::winner_clock::source_body_size(&close)?)?;
                        if !state
                            .gc2_original_template_fits(params, id, reference, blue, daa, archive, &native, &mut lookup_utxo)
                            .ok()?
                        {
                            continue;
                        }
                        Some((id, reference, archive))
                    } else {
                        None
                    };
                    matched = Some(FundedOriginalTemplatePacket {
                        conditional,
                        member_ids: rows.map(Transaction::id),
                        members: rows.map(hash),
                        response: funding.inputs,
                    });
                }
            }
        }
        if matched.is_some() {
            return matched;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dag_original_template_separates_wrapped_winners_and_keeps_physical_contract() {
        use crate::palw_state_v2::PalwBondKeyV2;
        use crate::palw_tb1::fast_court_consent::{DutyRoleV1, DutyTermsV1, native_terms};
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
        let id = Hash64::from_u64_word;
        for (role, expected, tag, size) in [
            (DutyRoleV1::Miner, OriginalTemplateRole::Producer, PRODUCER_TAG, 8 + 68 + 4627),
            (
                DutyRoleV1::Supplier,
                OriginalTemplateRole::Supplier,
                FUNDED_TAG,
                crate::palw_tb1::material_supplier::FUNDED_PAYLOAD_BYTES,
            ),
        ] {
            let mut legacy = tag.to_vec();
            legacy.resize(size, 1);
            let terms = DutyTermsV1 {
                version: 1,
                network: id(1),
                profile: id(2),
                cycle_terms: id(3),
                registration: id(4),
                claim: id(5),
                role,
                actor: id(6),
                bond: PalwBondKeyV2(TransactionOutpoint::new(id(7), 0)),
                lot: 1,
                principal: 2,
                native_terms: native_terms(&legacy),
                public_window_ms: 21_600_000,
                preserve_unresolved: true,
            };
            let make = |payload| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
            let payload = terms.wrap(&legacy, &[&MLDSA87Signature::new([0; 4627])]).unwrap();
            let mut tx = make(payload);
            assert_eq!(local_original_template_role(&tx), Some(expected));
            assert_eq!(original_template_role(&tx), None);
            assert!(!FundedOriginalTemplatePacket::permits(None, &tx));
            assert!(belongs_to_original(&tx, true, id(4), id(5)));
            assert!(!belongs_to_original(&tx, false, id(4), id(5)));
            assert!(!belongs_to_original(&tx, true, id(4), id(8)));
            assert!(!belongs_to_original(&tx, true, id(8), id(5)));
            // The unsigned routing hint cannot substitute for a verified duty.
            assert!(crate::palw_tb1::fast_court_consent::verify(&PalwChainStateV2::genesis(), &tx.payload, None).is_err());
            tx.payload[24] ^= 1;
            assert!(!belongs_to_original(&tx, true, id(4), id(5)));
            tx.payload[24] ^= 1;
            tx.payload.pop();
            assert!(!belongs_to_original(&tx, true, id(4), id(5)));
            let old = make(legacy);
            assert_eq!(local_original_template_role(&old), Some(expected));
            assert!(!belongs_to_original(&old, true, id(4), id(5)));
            assert!(belongs_to_original(&old, false, id(4), id(5)));
        }
    }

    #[test]
    fn producer_shortlist_authenticates_slot_without_exhausting_supplier_search() {
        use crate::palw_state_v2::{
            PalwBondKeyV2, PalwBondStateV2, PalwBondStatusV2, PalwStateCarriageV2, PalwStateParamsV2, palw_operator_id_v2,
        };
        use crate::palw_tb1::exec_registration::{
            PRODUCER_CONSENT_DOMAIN, bonded_beneficiary, producer_consent_message, producer_consent_payload,
        };
        use libcrux_ml_dsa::ml_dsa_87;

        // Public local fixture: one shared block producer has consented to
        // eight different registered slots. Every consent has a real signature.
        let keypair = ml_dsa_87::generate_key_pair([0x63; 32]);
        let pubkey = keypair.verification_key.as_ref().to_vec();
        let bond = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(1), 0));
        let payout = Hash64::from_u64_word(2);
        let mut carriage = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        carriage.bonds.insert(
            bond,
            PalwBondStateV2 {
                operator_id: palw_operator_id_v2(&pubkey),
                pubkey,
                collateral: 1000,
                slashed: 0,
                status: PalwBondStatusV2::Active,
                registered_daa: 0,
                payout_payload: payout,
                capable_classes: Default::default(),
            },
        );
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(3), 4, 1000, 100, 1000, 0).unwrap();
        let state = carriage.into_state(&params, None).unwrap();
        let chain = [4; 64];
        let registration = [5; 64];
        let beneficiary = bonded_beneficiary(&bond, payout);
        let producers: Vec<_> = (0..MAX_ROWS_PER_ROLE as u64)
            .map(|slot| {
                let message = producer_consent_message(&chain, &registration, slot);
                let signature = ml_dsa_87::sign(&keypair.signing_key, &message, PRODUCER_CONSENT_DOMAIN, [0x64; 32]).unwrap();
                Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, producer_consent_payload(&bond, &signature))
            })
            .collect();
        let rows: Vec<_> = producers.iter().collect();
        let message = producer_consent_message(&chain, &registration, (MAX_ROWS_PER_ROLE - 1) as u64);
        let mut checks = MAX_FULL_CHECKS;
        let qualified = authenticate_producer_candidates(&rows, &state, beneficiary, &message, &mut checks).unwrap();
        assert_eq!(qualified.iter().map(|tx| tx.id()).collect::<Vec<_>>(), [producers.last().unwrap().id()]);
        assert_eq!(checks, MAX_FULL_CHECKS - MAX_ROWS_PER_ROLE);
        assert!(checks >= MAX_ROWS_PER_ROLE, "the last supplier can still be checked with eight users");

        let mut limited = MAX_ROWS_PER_ROLE - 1;
        assert!(authenticate_producer_candidates(&rows, &state, beneficiary, &message, &mut limited).is_none());
        let mut checks = MAX_FULL_CHECKS;
        assert!(authenticate_producer_candidates(&rows, &state, Hash64::default(), &message, &mut checks).unwrap().is_empty());
        let mut checks = MAX_FULL_CHECKS;
        let other_message = producer_consent_message(&chain, &[6; 64], (MAX_ROWS_PER_ROLE - 1) as u64);
        assert!(authenticate_producer_candidates(&rows, &state, beneficiary, &other_message, &mut checks).unwrap().is_empty());

        let mut corrupted = producers.last().unwrap().clone();
        *corrupted.payload.last_mut().unwrap() ^= 1;
        corrupted.finalize();
        let mut checks = MAX_FULL_CHECKS;
        assert!(authenticate_producer_candidates(&[&corrupted], &state, beneficiary, &message, &mut checks).unwrap().is_empty());
    }

    #[test]
    fn template_keeps_one_original_and_only_its_exact_auxiliaries() {
        let tx =
            |tag: &[u8], nonce: u8| Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, [tag, &[nonce]].concat());
        let group = [tx(TAG, 1), tx(b"MOE2REF2", 1), tx(PRODUCER_TAG, 1), tx(FUNDED_TAG, 1)];
        let extra = [tx(b"MOE2REF2", 2), tx(PRODUCER_TAG, 2), tx(FUNDED_TAG, 2)];
        let outpoint = |nonce| TransactionOutpoint::new(Hash64::from_u64_word(nonce), 0);
        let packet = FundedOriginalTemplatePacket {
            conditional: None,
            member_ids: group.each_ref().map(Transaction::id),
            members: group.each_ref().map(hash),
            response: [outpoint(1), outpoint(2)],
        };
        let clean: Vec<_> =
            group.iter().chain(&extra).filter(|tx| FundedOriginalTemplatePacket::permits(Some(&packet), tx)).cloned().collect();
        assert!(packet.complete(&clean));
        let mut complete = clean.clone();
        let mut complete_fees = vec![1, 2, 3, 4];
        packet.remove_if_incomplete(&mut complete, &mut complete_fees);
        assert_eq!(complete.iter().map(hash).collect::<Vec<_>>(), clean.iter().map(hash).collect::<Vec<_>>());
        assert_eq!(complete_fees, [1, 2, 3, 4]);

        let unrelated = [tx(b"OTHER001", 3), tx(b"OTHER002", 4)];
        let mut partial = vec![clean[0].clone(), unrelated[0].clone(), clean[2].clone(), unrelated[1].clone()];
        let mut partial_fees = vec![5, 6, 7, 8];
        packet.remove_if_incomplete(&mut partial, &mut partial_fees);
        assert_eq!(partial.iter().map(hash).collect::<Vec<_>>(), unrelated.each_ref().map(hash));
        assert_eq!(partial_fees, [6, 8]);

        assert_eq!(clean.iter().map(hash).collect::<Vec<_>>(), group.each_ref().map(hash));
        assert!(!packet.complete(&clean[..3]));
        assert!(!packet.complete(&group.iter().chain(&extra).cloned().collect::<Vec<_>>()));
        assert!(packet.all_members_present(&group.iter().chain(&extra).collect::<Vec<_>>()));
        assert!(!packet.all_members_present(&group[..3].iter().chain(&extra).collect::<Vec<_>>()));
        assert!(FundedOriginalTemplatePacket::permits(None, &extra[0]));
        assert!(!FundedOriginalTemplatePacket::permits(None, &extra[1]));
        assert!(!FundedOriginalTemplatePacket::permits(None, &extra[2]));
    }
}
