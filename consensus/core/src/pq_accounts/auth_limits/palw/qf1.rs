//! Native QF1 and award carriers. An archived EXEC reference is a lookup,
//! not a license to replace the signing contract of its winning Original.
use super::{KEY, SIG, Scheme, Usage, invalid, io, seats};
use crate::{
    palw_bmr1_consent::Responsibility,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_state_v2::{PalwChainStateV2, moe3_award},
    palw_tb1::{
        fast_court_consent as fast, material_supplier, panel_material as material, panel_mismatch, panel_payee,
        qf1_original_carrier as original, qf1_terminal_carrier as court, qf1_work_carrier as work, split_filing,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::BorshDeserialize;

fn duty(raw: &[u8]) -> io::Result<Option<usize>> {
    match raw.first_chunk::<8>() {
        Some(b"FOW1PR01") if raw.len() == 8 + 68 + SIG => Ok(Some(1)),
        Some(b"G14SUP01") if raw.len() == material_supplier::PAYLOAD_BYTES => Ok(Some(1)),
        Some(b"G14SUP02") if raw.len() == material_supplier::FUNDED_PAYLOAD_BYTES => Ok(Some(1)),
        Some(b"G14LOT01") if raw.len() == Responsibility::PAYLOAD_BYTES => Ok(Some(2)),
        Some(b"FOW1PR01" | b"G14SUP01" | b"G14SUP02" | b"G14LOT01") => Err(invalid()),
        _ => Ok(None),
    }
}

pub(crate) fn original_usage(tx: &Transaction) -> io::Result<Usage> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(invalid());
    }
    let signed = original::Qf1OriginalCarrier::decode(&tx.payload).map_err(|_| invalid())?;
    // O1/O2 sign a distinct message under the same owner key. The prompt
    // opening in O2 is not an additional signer.
    seats(if signed.gc2.is_some() { 2 } else { 1 })
}

pub(crate) fn direct(tx: &Transaction) -> io::Result<Option<Usage>> {
    let raw = tx.payload.as_slice();
    if crate::palw_gc2::court_v3::registration::has_releases() && crate::palw_gc2::court_v3::accepted::matches(tx) {
        let n = crate::palw_gc2::court_v3::accepted::authorization_count(raw)?;
        // The approved payer key is authenticated again with SIGHASH_ALL.
        return Scheme::MlDsa87.cost().times(1 + n as u64).map(Some);
    }
    if Moe2AwardReference::is_carrier(tx) {
        Moe2AwardReference::from_transactions(std::iter::once(tx)).map_err(|_| invalid())?;
        return Ok(Some(Usage::default()));
    }
    if let Some((role, legacy, mut tail)) = fast::parts(raw).map_err(|_| invalid())? {
        let inner = duty(legacy)?.ok_or_else(invalid)?;
        let terms = fast::DutyTermsV1::deserialize(&mut tail).map_err(|_| invalid())?;
        if terms.role != role || tail.len() != role.signatures() * SIG {
            return Err(invalid());
        }
        return seats(inner + role.signatures()).map(Some);
    }
    if let Some(n) = duty(raw)? {
        return seats(n).map(Some);
    }
    let Some((tag, body)) = raw.split_first_chunk::<8>() else { return Ok(None) };
    let n = match tag {
        original::TAG => return original_usage(tx).map(Some),
        work::TAG => {
            work::work_disclosure(std::slice::from_ref(tx)).map_err(|_| invalid())?;
            0
        }
        work::FINAL_TAG | moe3_award::TAG if body.is_empty() => 0,
        court::TAG => {
            court::Qf1TerminalCarrier::decode(raw).map_err(|_| invalid())?;
            0
        }
        court::PARAMETER_TAG if (4..=crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES).contains(&body.len()) => 0,
        split_filing::TAG if split_filing::minimum_fee(raw).is_some() => 0,
        b"QF1VREQ1" if body.len() == 64 => 0,
        panel_payee::TAG if body.len() == KEY + 68 + 64 + 2 * SIG => 2,
        panel_mismatch::TAG if body.len() == 1 + 64 + KEY + SIG => 1,
        material::REQUEST_TAG if body.len() == 8 + KEY + SIG => 1,
        material::PUBLIC_END_REQUEST_TAG if material::VerifiedMaterialRequest::public_request_shape(body).is_some() => 0,
        material::REPLY_TAG => {
            let mut packet = body.get(64..).ok_or_else(invalid)?;
            let n = u16::from_be_bytes(super::take(&mut packet, 2)?.try_into().map_err(|_| invalid())?) as usize;
            if n > material::MAX_TRACE_RECORD_BYTES {
                return Err(invalid());
            }
            super::take(&mut packet, n)?;
            if packet.len() % 64 != 0 || packet.len() / 64 > 63 {
                return Err(invalid());
            }
            0
        }
        _ => return Ok(None),
    };
    Scheme::MlDsa87.cost().times(n).map(Some)
}

/// Mirrors Qf1FilingSource::from_transaction before any lookup or signature
/// verification. A missing UTXO or wrong change cannot refund a reservation.
pub(super) fn all_payer(tx: &Transaction) -> bool {
    matches!((tx.inputs.as_slice(), tx.outputs.as_slice()), ([input], [_])
        if crate::mldsa87_primitives::all_payer_shape(&input.signature_script).is_some())
}

/// One ephemeral scan budget per template build. A refill or an
/// alternative selector supplies a new physical prefix, never a refund
/// for earlier payer attempts. The final G14 selection shares that
/// balance and runs on one frozen batch after all refills. No local
/// search order or failed probe becomes a consensus input.
#[derive(Default)]
pub struct TemplateProbes {
    extra: Usage,
    // The first inspection of each G14 carrier was reserved at selection.
    // Store only subsequent verification costs, never an auth result.
    g14: std::collections::BTreeMap<crate::TransactionId, Usage>,
}

impl TemplateProbes {
    pub fn permit(&mut self, prefix: Option<&super::super::Block>, tx: &Transaction) -> bool {
        let Some(prefix) = prefix else { return true };
        if !all_payer(tx) {
            // The payer decoder cannot reach verification in this shape.
            return true;
        }
        let cost = Scheme::MlDsa87.cost();
        let Ok(next) = self.extra.add_checked(cost) else { return false };
        if !super::super::native_static(tx).and_then(|direct| direct.add_checked(cost)).is_ok_and(|u| u.fits(super::super::TX_MAX))
            || !prefix.used().add_checked(next).is_ok_and(|u| u.fits(super::super::BLOCK_MAX))
        {
            return false;
        }
        self.extra = next;
        true
    }

    /// Use only on the immutable, already reserved batch. An alternate
    /// pairing verifies the signed reply or lot again, never its UTXO
    /// script. Both native signatures and the FastCourt wrapper count.
    pub fn permit_g14(&mut self, prefix: Option<&super::super::Block>, tx: &Transaction) -> bool {
        use crate::palw_tb1::panel_reply_carrier;
        let Some(prefix) = prefix else { return true };
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return false;
        }
        let payload = &tx.payload;
        let signed = if payload.starts_with(panel_reply_carrier::TAG) {
            super::price(payload)
        } else if payload.starts_with(b"G14LOT01") || fast::role(payload) == Some(fast::DutyRoleV1::Panel) {
            direct(tx).and_then(|cost| cost.ok_or_else(invalid))
        } else {
            return false;
        };
        let Ok(signed) = signed else { return false };
        let prior = self.g14.get(&tx.id());
        let additional = if prior.is_some() { signed } else { Usage::default() };
        let Ok(row) = prior.copied().unwrap_or_default().add_checked(additional) else { return false };
        let Ok(next) = self.extra.add_checked(additional) else { return false };
        if !super::super::native_static(tx).and_then(|direct| direct.add_checked(row)).is_ok_and(|u| u.fits(super::super::TX_MAX))
            || !prefix.used().add_checked(next).is_ok_and(|u| u.fits(super::super::BLOCK_MAX))
        {
            return false;
        }
        self.g14.insert(tx.id(), row);
        self.extra = next;
        true
    }
}

/// These three triggers can reopen the Original as well as their payer.
/// Include both in the transaction ceiling, without a second block debit.
pub(crate) fn overlapping_all(trigger: &Transaction) -> Usage {
    if matches!(trigger.payload.first_chunk::<8>(), Some(court::TAG | court::PARAMETER_TAG | split_filing::TAG)) && all_payer(trigger)
    {
        Scheme::MlDsa87.cost()
    } else {
        Usage::default()
    }
}

impl super::super::Block {
    /// Selection and final template composition run this once, after the
    /// ordinary script reservations. Delayed mergeset inputs do not repeat
    /// QF1 admission. A bare award reference never opens a payment.
    pub fn reserve_qf1_all_rechecks(
        &mut self,
        state: Option<&PalwChainStateV2>,
        txs: &[Transaction],
    ) -> Result<(), crate::TransactionId> {
        self.reserve_filing_sources(txs, |claim| state.map(|s| s.qf1_deadlines(claim).is_some()))
    }

    fn reserve_filing_sources(
        &mut self,
        txs: &[Transaction],
        timed: impl FnOnce(crate::Hash64) -> Option<bool>,
    ) -> Result<(), crate::TransactionId> {
        let Ok((source, reference)) = Moe2AwardSource::from_transactions_with_carrier(txs.iter()) else {
            return Ok(());
        };
        let unique = |tags: &[&[u8; 8]]| {
            let mut rows = txs.iter().filter(|t| {
                t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.first_chunk::<8>().is_some_and(|tag| tags.contains(&tag))
            });
            let tx = rows.next()?;
            rows.next().is_none().then_some(tx)
        };
        let mut trial = self.clone();
        let mut charge = |tx: &Transaction| -> Result<(), crate::TransactionId> {
            if all_payer(tx) {
                trial.reserve_ml_recheck(tx, 1).map_err(|_| tx.id())?;
            }
            Ok(())
        };
        for tx in [unique(&[court::TAG]), unique(&[court::PARAMETER_TAG])].into_iter().flatten() {
            charge(tx)?;
        }
        // check_pair_native_v1 only accepts the canonical, context-free
        // reference. Both payments are checked independently, even for one key.
        let mut pair = false;
        if let Some(tx) = unique(&[split_filing::TAG])
            && source.registration_context().is_none()
        {
            charge(tx)?;
            pair = true;
        }
        let tags = [material::REQUEST_TAG, material::PUBLIC_END_REQUEST_TAG, material::REPLY_TAG];
        let public = unique(&[material::PUBLIC_END_REQUEST_TAG]);
        let material = unique(&tags);
        let mut material_all = false;
        if let Some(owner) = material.or(public) {
            if timed(source.reference.claim).ok_or_else(|| owner.id())? {
                // material_payment requires uniqueness across all three tags.
                if let Some(tx) = material {
                    charge(tx)?;
                    material_all = all_payer(tx);
                    pair = true;
                }
            } else if let Some(tx) = public {
                // Legacy funding_valid only opens the indexed request.
                charge(tx)?;
                material_all = all_payer(tx);
            }
        }
        if pair {
            charge(reference)?;
        }
        // The paired reference owns its own ALL. Only the material
        // carrier and its own ALL share the Court operation ceiling.
        if let Some(tx) = material {
            let direct = super::super::native_static(tx).map_err(|_| tx.id())?;
            let extra = if material_all { Scheme::MlDsa87.cost() } else { Usage::default() };
            trial.material_source = Some(direct.add_checked(extra).map_err(|_| tx.id())?);
        }
        *self = trial;
        Ok(())
    }
}

/// The GC2CRT03 signed registration follows the ordinary GC2 wrapper. Scan
/// fixed-size rows individually, never allocating a Vec from an unauthenticated
/// count. The registration verifier still decides which actors are required.
pub(crate) fn court_approvals(context: &[u8]) -> io::Result<usize> {
    use crate::palw_gc2::court_v3::{Booking, Limits, Resources, Scope, notice::Bounds, registration, settlement::Source};
    fn rows<T: BorshDeserialize>(raw: &mut &[u8]) -> io::Result<()> {
        let n = u32::deserialize(raw)? as usize;
        if n > raw.len() {
            return Err(invalid());
        }
        for _ in 0..n {
            T::deserialize(raw)?;
        }
        Ok(())
    }
    let Some((_, mut raw)) = registration::split(context)? else { return Ok(0) };
    Scope::deserialize(&mut raw)?;
    Limits::deserialize(&mut raw)?;
    rows::<(u64, u64, Resources)>(&mut raw)?;
    <[Resources; 2]>::deserialize(&mut raw)?;
    rows::<Booking>(&mut raw)?;
    for _ in 0..4 {
        // sources, then each of three failure variants
        rows::<Source>(&mut raw)?;
    }
    Bounds::deserialize(&mut raw)?;
    super::take(&mut raw, 3 * 64)?;
    approvals(raw)
}

fn approvals(mut raw: &[u8]) -> io::Result<usize> {
    let n = u32::deserialize(&mut raw)? as usize;
    if n == 0 || n.checked_mul(64 + 4 + SIG) != Some(raw.len()) {
        return Err(invalid());
    }
    for _ in 0..n {
        super::take(&mut raw, 64)?;
        if u32::deserialize(&mut raw)? as usize != SIG {
            return Err(invalid());
        }
        super::take(&mut raw, SIG)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        palw_gc2::{court_v3::upload::Approval, original::OriginalAnnex, runtime::OriginalBinding},
        pq_accounts::auth_limits::{Block, native_static},
    };
    fn tx(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    // Structural samples only. No signing or authorization is needed to quote.
    fn funded(index: u32, payload: Vec<u8>) -> Transaction {
        use crate::tx::{ScriptPublicKey, TransactionInput, TransactionOutpoint, TransactionOutput};
        let mut script = Vec::new();
        for len in [SIG + 1, KEY] {
            script.push(0x4d);
            script.extend((len as u16).to_le_bytes());
            script.resize(script.len() + len, 0);
        }
        script[3 + SIG] = crate::hashing::sighash_type::SIG_HASH_ALL.to_u8();
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), index), script, 0, 1);
        let output = TransactionOutput::new(1, ScriptPublicKey::default());
        Transaction::new(0, vec![input], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    fn reference() -> Transaction {
        let h = Hash64::from_u64_word;
        let r = Moe2AwardReference { claim: h(2), attempt: [3; 32], close: h(4), slot: 5, reservation: h(6) };
        funded(1, r.encode().to_vec())
    }

    #[test]
    fn filing_all_is_extra_only_on_selection_and_split_rechecks_both_inputs() {
        let h = Hash64::from_u64_word;
        let terminal = court::Qf1TerminalCarrier { relation: court::Qf1TerminalRelation::End, original_block: h(7), disclosure: &[8] }
            .encode()
            .unwrap();
        let manifest = split_filing::Manifest {
            claim: h(2),
            original: h(7),
            digest: h(8),
            bytes: 20,
            parts: 1,
            relation: 4,
            position: 0,
            layer: 0,
            node: 0,
            lane: 0,
            hard_until: 100,
            payer: h(9),
            min_fee: 1,
        };
        let mut split = split_filing::TAG.to_vec();
        split.extend(borsh::to_vec(&manifest).unwrap());
        split.extend(0u32.to_le_bytes());
        split.extend([0; 20]);
        let cost = Scheme::MlDsa87.cost();
        for (payload, extra) in [(terminal, 1), (court::ParameterPiece::encode(&[1; 4]), 1), (split, 2)] {
            let pair = [funded(0, payload), reference()];
            let mut delayed = Block::default();
            for source in &pair {
                delayed.reserve_native(source).unwrap();
            }
            assert_eq!(overlapping_all(&pair[0]), cost);
            assert_eq!(delayed.used(), cost.times(2).unwrap());
            let mut selected = delayed.clone();
            selected.reserve_qf1_all_rechecks(None, &pair).unwrap();
            assert_eq!(selected.used(), cost.times(2 + extra).unwrap());
            let original = tx(original::Qf1OriginalCarrier {
                body: &[7; original::QF1_ORIGINAL_BODY_BYTES], signature: &[8; SIG], gc2: None,
            }.encode());
            selected.reserve_reopened_original(&pair[0], &original).unwrap();
            assert_eq!(selected.court_source, Some(cost.times(3).unwrap()));
            assert_eq!(selected.used(), cost.times(3 + extra).unwrap());
            delayed.reserve_qf1_all_rechecks(None, &pair[..1]).unwrap();
            delayed.reserve_qf1_all_rechecks(None, &pair[1..]).unwrap();
            assert_eq!(delayed.used(), cost.times(2).unwrap());
        }
    }

    #[test]
    fn material_all_follows_original_clock_and_never_reuses_a_reference() {
        let claim = Hash64::from_u64_word(2);
        let cost = Scheme::MlDsa87.cost();
        let public = material::PublicEndRecord::End.encode(claim, 1);
        let request = [material::REQUEST_TAG.as_slice(), &vec![0; 8 + KEY + SIG]].concat();
        let reply = [material::REPLY_TAG.as_slice(), &[0; 66]].concat();
        for (payload, embedded, legacy) in [(public, 0, 1), (request, 1, 0), (reply, 0, 0)] {
            let mut pair = [funded(0, payload), reference()];
            let mut base = Block::default();
            for t in &pair {
                base.reserve_native(t).unwrap();
            }
            assert_eq!(base.used(), cost.times(2 + embedded).unwrap());
            assert!(base.reserve_qf1_all_rechecks(None, &pair).is_err());
            for timed in [true, false, true] {
                let mut trial = base.clone();
                trial
                    .reserve_filing_sources(&pair, |c| {
                        assert_eq!(c, claim);
                        Some(timed)
                    })
                    .unwrap();
                assert_eq!(trial.used(), cost.times(2 + embedded + if timed { 2 } else { legacy }).unwrap());
                let own = 1 + embedded + if timed { 1 } else { legacy };
                assert_eq!(trial.material_source, Some(cost.times(own).unwrap()));
                let before = trial.used();
                use crate::pq_accounts::auth_limits::{rechecks::signatures, with_selected_preparation};
                let mut overflow = trial.clone();
                with_selected_preparation(Some(&mut trial), || signatures((18 - own) as usize)).unwrap().unwrap();
                assert_eq!(trial.used(), before.add_checked(cost.times(18 - own).unwrap()).unwrap());
                assert!(with_selected_preparation(Some(&mut overflow), || signatures((19 - own) as usize)).is_err());
                assert_eq!(overflow.used(), before);
            }
            pair[1].inputs[0].signature_script[3 + SIG] = 0;
            base.reserve_filing_sources(&pair, |_| Some(true)).unwrap();
            assert_eq!(base.used(), cost.times(3 + embedded).unwrap());
        }
    }

    #[test]
    fn g14_rechecks_only_the_reply_signature_and_shares_supplier_probe_capacity() {
        use crate::{palw_tb1::panel_reply_carrier as reply, pq_accounts::auth_limits::{BLOCK_MAX, TX_MAX}};
        let unit = Scheme::MlDsa87.cost();
        let response = funded(3, [reply::TAG.as_slice(), &[0; KEY + SIG]].concat());
        let payer = reference();
        let mut prefix = Block::default();
        prefix.reserve_native(&response).unwrap();
        prefix.reserve_native(&payer).unwrap();
        assert_eq!(prefix.used(), unit.times(3).unwrap());
        let mut probes = TemplateProbes::default();
        let tx_limit = TX_MAX.auth_bytes / unit.auth_bytes;
        // The input is checked only once. The response is verified on
        // every pairing, including the first prepaid inspection.
        for _ in 1..tx_limit {
            assert!(probes.permit_g14(Some(&prefix), &response));
        }
        assert_eq!(probes.extra, unit.times(tx_limit - 2).unwrap());
        assert!(!probes.permit_g14(Some(&prefix), &response));
        let mut probes = TemplateProbes::default();
        for _ in prefix.used().checks..BLOCK_MAX.auth_bytes / unit.auth_bytes - 1 {
            prefix.reserve_native(&payer).unwrap();
        }
        assert!(probes.permit(Some(&prefix), &payer));
        assert!(probes.permit_g14(Some(&prefix), &response));
        assert!(!probes.permit_g14(Some(&prefix), &response));
        assert_eq!(probes.extra, unit);
    }

    #[test]
    fn supplier_trials_carry_failed_payers_across_alternatives_and_refills() {
        let pair = [funded(0, [material::REPLY_TAG.as_slice(), &[0; 66]].concat()), reference()];
        let mut base = Block::default();
        let cost = Scheme::MlDsa87.cost();
        let limit = crate::pq_accounts::auth_limits::BLOCK_MAX.auth_bytes / cost.auth_bytes;
        for _ in 0..limit - 2 {
            base.reserve_native(&pair[1]).unwrap();
        }
        let mut probes = TemplateProbes::default();
        // A failed reference remains charged even after switching selectors.
        assert!(probes.permit(Some(&base), &pair[1]));
        let mut refill = base.clone();
        refill.reserve_native(&pair[0]).unwrap();
        assert!(!probes.permit(Some(&refill), &pair[1]));
        assert!(probes.permit(Some(&base), &pair[0]));
        assert!(!probes.permit(Some(&base), &pair[0]));
        assert!(probes.permit(None, &pair[0]));
        assert_eq!(probes.extra, cost.times(2).unwrap());
        // No speculative charge leaks into the selected body's own check.
        base.reserve_filing_sources(&pair, |_| Some(true)).unwrap();
        assert_eq!(base.used(), cost.times(limit).unwrap());
    }

    #[test]
    fn material_pair_overflow_cannot_leave_a_partial_charge() {
        let pair = [funded(0, material::PublicEndRecord::End.encode(Hash64::from_u64_word(2), 1)), reference()];
        let mut block = Block::default();
        let max = crate::pq_accounts::auth_limits::BLOCK_MAX.auth_bytes / Scheme::MlDsa87.cost().auth_bytes;
        for _ in 0..max - 2 {
            block.reserve_native(&pair[1]).unwrap();
        }
        block.clone().reserve_filing_sources(&pair, |_| Some(true)).unwrap();
        block.reserve_native(&pair[1]).unwrap();
        let before = block.used();
        assert_eq!(block.reserve_filing_sources(&pair, |_| Some(true)), Err(pair[1].id()));
        assert_eq!(block.used(), before);
    }

    #[test]
    fn public_end_metering_accepts_only_existing_coordinate_encodings() {
        let claim = Hash64::from_u64_word(2);
        let first = material::PublicOpening { tree: crate::palw_qf1::TreeKind::Trace, index: 1, tile: None };
        let second = material::PublicOpening { index: 2, ..first };
        for mut packet in [
            material::PublicOpening::encode_batch(claim, &[first]).unwrap(),
            material::PublicOpening::retained_batch(claim, &[first]).unwrap(),
            material::PublicOpening::retained_batch(claim, &[first, second]).unwrap(),
            first.supplied_packet(claim, &[0; 2]).unwrap(),
        ] {
            assert_eq!(native_static(&funded(0, packet.clone())).unwrap(), Scheme::MlDsa87.cost());
            packet[material::PUBLIC_END_REQUEST_TAG.len() + 64] = 0xff;
            assert!(native_static(&funded(0, packet)).is_err());
        }
    }
    #[test]
    fn reopened_original_prices_the_signed_version_and_rebuilds_from_bytes() {
        let h = Hash64::from_u64_word;
        let annex = OriginalAnnex {
            binding: OriginalBinding {
                version: 1,
                execution_context: h(1),
                attempt: h(2),
                work_key: h(3),
                original: h(4),
                body: h(5),
            },
            signature: &[6; SIG],
            job_tokens: None,
        };
        let trigger = tx(work::FINAL_TAG.to_vec());
        for (gc2, count) in [(None, 1), (Some(annex), 2)] {
            let original =
                tx(original::Qf1OriginalCarrier { body: &[7; original::QF1_ORIGINAL_BODY_BYTES], signature: &[8; SIG], gc2 }.encode());
            let expected = Scheme::MlDsa87.cost().times(count).unwrap();
            assert_eq!(native_static(&original).unwrap(), expected);
            let mut block = Block::default();
            block.reserve_native(&trigger).unwrap();
            assert_eq!(block.used(), Usage::default());
            let damaged = tx(original.payload[..original.payload.len() - 1].to_vec());
            assert!(block.reserve_reopened_original(&trigger, &damaged).is_err());
            assert_eq!(block.used(), Usage::default());
            let mut trial = block.clone();
            block.reserve_reopened_original(&trigger, &original).unwrap();
            assert_eq!(block.used(), expected);
            assert!(block.reserve_reopened_original(&trigger, &original).is_err());
            assert_eq!(block.used(), expected);

            // Final inherits a single source subtotal. Fill the block with
            // static charges so its first reopen tests capacity in isolation.
            let limit = crate::pq_accounts::auth_limits::BLOCK_MAX.auth_bytes / expected.auth_bytes;
            for _ in 1..limit {
                trial.reserve_native(&original).unwrap();
            }
            let mut fits = trial.clone();
            fits.reserve_reopened_original(&trigger, &original).unwrap();
            trial.reserve_native(&original).unwrap();
            let full = trial.used();
            assert_eq!(full, expected.times(limit).unwrap());
            assert_eq!(fits.used(), full);
            assert!(trial.reserve_reopened_original(&trigger, &original).is_err());
            assert_eq!(trial.used(), full);
            assert!(trial.court_source.is_none());
            assert_eq!(block.used(), expected);
        }
    }
    #[test]
    fn court_registration_charges_all_actors_and_bounds_the_length_fields() {
        let row = Approval { actor: Hash64::from_u64_word(1), signature: vec![2; SIG] };
        let mut raw = borsh::to_vec(&vec![row; 2]).unwrap();
        assert_eq!(approvals(&raw).unwrap(), 2);
        raw[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(approvals(&raw).is_err());
        raw[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(approvals(&raw).is_err());
    }
}
