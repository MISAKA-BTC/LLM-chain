//! Binds the entire accepted Claim group and its contextual UTXO consumption
//! to the same parent/candidate used by the normal Court admission.
use super::*;
use crate::{
    block::Block,
    config::params::Params,
    mass::{MassCalculator, transaction_estimated_serialized_size},
    palw_state_v2::{PalwChainStateV2, Qf1TerminalUpdate},
    palw_tb1::{qf1_original_carrier::template_packet::original_template_role, winner_capacity::ServiceVector},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, Transaction, TransactionOutpoint, UtxoEntry},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClaimQuotaProof {
    pub(super) id: Hash64,
    pub(super) claim: Hash64,
    pub(super) block: Hash64,
    pub(super) g14: bool,
}
crate::palw_native_resource_v1::native_struct!(ClaimQuotaProof;id,claim,block,g14);

/// Sealed by the native candidate's committed body and contextual funding view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gc2IdleOpportunity {
    source: Hash64,
    background: [u64; 2],
}
impl Gc2IdleOpportunity {
    pub(in crate::palw_state_v2) fn at(self, block: Hash64) -> Option<[u64; 2]> {
        (self.source == block).then_some(self.background)
    }
}
crate::palw_native_resource_v1::native_struct!(Gc2IdleOpportunity;source,background);

#[derive(Default)]
struct Group {
    bytes: u64,
    compute: u64,
    transient: u64,
    storage: u64,
    utxo_bytes: u64,
    sigops: u64,
}
impl Group {
    fn charge(
        &mut self,
        tx: &Transaction,
        mass: &MassCalculator,
        lookup: &mut impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> io::Result<()> {
        fn add(a: &mut u64, b: u64) -> io::Result<()> {
            *a = a.checked_add(b).ok_or_else(|| invalid("conditional carrier budget overflow"))?;
            Ok(())
        }
        let entries = tx
            .inputs
            .iter()
            .map(|i| lookup(&i.previous_outpoint))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid("missing selected conditional source UTXO"))?;
        for (input, entry) in tx.inputs.iter().zip(&entries) {
            add(&mut self.utxo_bytes, borsh::object_length(&input.previous_outpoint)? as u64)?;
            add(&mut self.utxo_bytes, borsh::object_length(entry)? as u64)?;
        }
        for (index, output) in tx.outputs.iter().enumerate() {
            let point = TransactionOutpoint::new(tx.id(), u32::try_from(index).map_err(|_| invalid("conditional outputs overflow"))?);
            let retained = UtxoEntry::new(output.value, output.script_public_key.clone(), 0, false);
            add(&mut self.utxo_bytes, borsh::object_length(&point)? as u64)?;
            add(&mut self.utxo_bytes, borsh::object_length(&retained)? as u64)?;
        }
        let n = mass.calc_non_contextual_masses(tx);
        let c = mass
            .calc_contextual_masses(&PopulatedTransaction::new(tx, entries))
            .ok_or_else(|| invalid("undefined conditional contextual mass"))?;
        add(&mut self.bytes, transaction_estimated_serialized_size(tx))?;
        add(&mut self.compute, n.compute_mass)?;
        add(&mut self.transient, n.transient_mass)?;
        add(&mut self.storage, c.storage_mass)?;
        for input in &tx.inputs {
            add(&mut self.sigops, u64::from(input.sig_op_count))?;
        }
        if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
            use crate::palw_tb1::qf1_original_carrier::template_packet::OriginalTemplateRole as Role;
            // The native G14 responsibility adds the Panel signature and the
            // collateral owner's separate consent, in addition to the reply.
            let signed = match original_template_role(tx) {
                Some(Role::Original) => 2,
                Some(Role::Supplier | Role::Producer) => 1,
                _ if tx.payload.starts_with(b"G14LOT01") => 2,
                _ if tx.payload.starts_with(crate::palw_tb1::panel_reply_carrier::TAG) => 1,
                _ => 0,
            };
            add(&mut self.sigops, signed)?;
        }
        Ok(())
    }
    fn bandwidth(&self) -> Option<[u64; 2]> {
        Some([self.utxo_bytes.checked_add(self.bytes)?, self.bytes])
    }
    fn fits_ordinary(&self, params: &Params) -> bool {
        let r = crate::palw_gc2::shared_court_schedule::supply_for_params(params).ordinary;
        self.bytes <= r[1]
            && self.compute <= r[2]
            && self.transient <= r[3]
            && self.storage <= r[4]
            && self.bytes.checked_add(self.sigops).is_some_and(|n| n <= r[5])
    }
}
fn mass(params: &Params) -> MassCalculator {
    MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    )
}
fn member(params: &Params, tx: &Transaction, g14: bool) -> bool {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return false;
    }
    if g14 {
        tx.payload.starts_with(crate::palw_tb1::panel_reply_carrier::TAG)
            || tx.payload.starts_with(b"G14LOT01")
            || crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::is_carrier(tx)
    } else if params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) {
        // W13 still authenticates both nested consents in native admission.
        crate::palw_tb1::qf1_original_carrier::template_packet::local_original_template_role(tx).is_some()
    } else {
        original_template_role(tx).is_some()
    }
}
impl PalwChainStateV2 {
    pub fn gc2_known_conditional_slots(&self) -> bool {
        self.kernel_route().is_some_and(events::knows_slot)
    }
    pub fn gc2_conditional_last_served(&self) -> io::Result<Option<Hash64>> {
        self.kernel_route().map(events::last_served).transpose().map(Option::flatten)
    }
    pub fn gc2_has_conditional_services(&self) -> bool {
        self.kernel_route().is_some_and(events::has_live)
    }
    /// A quiet opportunity is proven by the real candidate body. Competing
    /// lifecycle service, or ordinary work above its guaranteed partition,
    /// leaves every optional quota intact.
    pub fn gc2_optional_opportunity(
        &self,
        params: &Params,
        candidate: &Block,
        lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Result<Option<Gc2IdleOpportunity>, crate::palw_native_resource_v1::NativeCoverageV1> {
        if !self.gc2_has_conditional_services() || crate::palw_tb1::qf1_original_carrier::qf1_marker(candidate).is_some() {
            return Ok(None);
        }
        let source = candidate.hash();
        match crate::palw_tb1::verify_accepted_body(candidate, source) {
            Ok(()) => (),
            Err(crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(error)) => return Err(error),
            Err(crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(())) => return Ok(None),
        }
        let Some(rows) = candidate.transactions.get(1..) else { return Ok(None) };
        Ok(self.gc2_background_bandwidth(params, rows, None, lookup).map(|background| Gc2IdleOpportunity { source, background }))
    }
    pub fn gc2_stage_background_fits(
        &self,
        params: &Params,
        candidate: &Block,
        source: Hash64,
        lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> bool {
        candidate.transactions.get(1..).is_some_and(|rows| self.gc2_background_transactions_fit(params, rows, source, lookup))
    }
    pub fn gc2_background_transactions_fit(
        &self,
        params: &Params,
        txs: &[Transaction],
        source: Hash64,
        lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> bool {
        self.gc2_background_bandwidth(params, txs, Some(source), lookup).is_some()
    }
    pub fn gc2_background_bandwidth(
        &self,
        params: &Params,
        txs: &[Transaction],
        source: Option<Hash64>,
        mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> Option<[u64; 2]> {
        let mut ordinary = Group::default();
        let calc = mass(params);
        for tx in txs.iter().filter(|tx| Some(tx.id()) != source) {
            if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
                return None;
            }
            ordinary.charge(tx, &calc, &mut lookup).ok()?;
            if !ordinary.fits_ordinary(params) {
                return None;
            }
        }
        ordinary.bandwidth()
    }
    pub fn gc2_g14_template_fits(
        &self,
        params: &Params,
        claim: Hash64,
        blue: u64,
        daa: u64,
        txs: &[Transaction],
        mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> io::Result<bool> {
        let Some(id) = self.gc2_conditional_g14_id(claim)? else { return Ok(true) };
        if self.gc2_selected_service_status(id)? != Some(true) {
            return Ok(false);
        }
        if !self.gc2_conditional_service_at(id, blue, daa, 8)? {
            return Ok(false);
        }
        let Some(rate) = self.qf1_winner_service_rate(claim).map_err(invalid)? else { return Ok(false) };
        let Some(room) = self.gc2_conditional_claim_room(id, blue, daa)? else { return Ok(false) };
        let mut group = Group::default();
        let mut ordinary = Group::default();
        let calc = mass(params);
        for tx in txs {
            let target = if member(params, tx, true) {
                &mut group
            } else if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
                return Ok(false);
            } else {
                &mut ordinary
            };
            if target.charge(tx, &calc, &mut lookup).is_err() {
                return Ok(false);
            }
        }
        Ok(ordinary.fits_ordinary(params) && fits_group(&group, &ordinary, 0, rate, room))
    }
    pub(crate) fn gc2_original_template_fits(
        &self,
        params: &Params,
        id: Hash64,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        blue: u64,
        daa: u64,
        archive: u64,
        txs: &[Transaction],
        mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> io::Result<bool> {
        let Some(rate) = self.gc2_registered_claim_rate(reference, daa)? else { return Ok(false) };
        let Some(room) = self.gc2_conditional_claim_room(id, blue, daa)? else { return Ok(false) };
        let calc = mass(params);
        let mut group = Group::default();
        let mut ordinary = Group::default();
        for tx in txs {
            let owner = if member(params, tx, false) {
                &mut group
            } else if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
                return Ok(false);
            } else {
                &mut ordinary
            };
            if owner.charge(tx, &calc, &mut lookup).is_err() {
                return Ok(false);
            }
        }
        Ok(ordinary.fits_ordinary(params) && fits_group(&group, &ordinary, archive, rate, room))
    }
    pub(crate) fn gc2_registered_claim_rate(
        &self,
        reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        daa: u64,
    ) -> io::Result<Option<ServiceVector>> {
        let live = reference.parent_reservation(self, daa).map_err(invalid)?;
        let deadline =
            live.origin.moe2_exec_expiry().and_then(|n| n.checked_sub(1)).ok_or_else(|| invalid("missing winner deadline"))?;
        self.registered_winner_service_rate(deadline, reference.reservation).map_err(invalid)
    }
    pub fn gc2_conditional_claim_proof(
        &self,
        params: &Params,
        update: &Qf1TerminalUpdate,
        candidate: &Block,
        mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    ) -> io::Result<Option<ClaimQuotaProof>> {
        if !self.gc2_known_conditional_slots() {
            return Ok(None);
        }
        let (blue, daa) = (candidate.header.blue_score, candidate.header.daa_score);
        let (id, claim, g14, rate, archive) = match update {
            Qf1TerminalUpdate::Original(original) => {
                let Some(source) = original.gc2.as_ref() else { return Ok(None) };
                let Some(id) = self.gc2_conditional_original_id(source.source.work.registration_slot_key)? else { return Ok(None) };
                if self.gc2_selected_service_status(id)? != Some(true) {
                    return Err(invalid("conditional Claim belongs to an expired reservation"));
                }
                let (reference, _, _) = original
                    .panel_intake
                    .as_ref()
                    .and_then(|i| i.winner_reservation)
                    .ok_or_else(|| invalid("conditional Original has no funded winner"))?;
                let rate = self
                    .gc2_registered_claim_rate(reference, daa)?
                    .ok_or_else(|| invalid("conditional Original missing its signed winner service vector"))?;
                let bodies = original
                    .source_bodies
                    .as_ref()
                    .ok_or_else(|| invalid("conditional Original missing its contract source bodies"))?;
                let bytes = bodies
                    .iter()
                    .try_fold(0u64, |n, (_, v)| n.checked_add(v.len() as u64))
                    .ok_or_else(|| invalid("conditional archive size overflow"))?;
                (id, source.claim(), false, rate, bytes)
            }
            Qf1TerminalUpdate::PanelApproval(approval) => {
                let claim = approval.original();
                let Some(id) = self.gc2_conditional_g14_id(claim)? else { return Ok(None) };
                if self.gc2_selected_service_status(id)? != Some(true) {
                    return Err(invalid("conditional Claim belongs to an expired reservation"));
                }
                let rate = self
                    .qf1_winner_service_rate(claim)
                    .map_err(invalid)?
                    .ok_or_else(|| invalid("conditional G14 missing the accepted winner service vector"))?;
                (id, claim, true, rate, 0)
            }
            _ => return Ok(None),
        };
        if !self.gc2_conditional_service_at(id, blue, daa, if g14 { 8 } else { 7 })? {
            return Err(invalid("conditional Claim has no eligible phase or original predecessor"));
        }
        let room =
            self.gc2_conditional_claim_room(id, blue, daa)?.ok_or_else(|| invalid("conditional Claim has no free native marker"))?;
        let calc = mass(params);
        let mut group = Group::default();
        let mut ordinary = Group::default();
        let mut count = 0usize;
        for tx in candidate.transactions.iter().skip(1) {
            if member(params, tx, g14) {
                group.charge(tx, &calc, &mut lookup)?;
                count += 1;
            } else {
                if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
                    return Err(invalid("competing conditional Claim and lifecycle service"));
                }
                ordinary.charge(tx, &calc, &mut lookup)?;
            }
        }
        let minimum = if g14 { 2 } else { 4 };
        if count < minimum || !ordinary.fits_ordinary(params) || !fits_group(&group, &ordinary, archive, rate, room) {
            return Err(invalid("conditional Original/G14 group exceeds actual capacity or its signed winner rate"));
        }
        Ok(Some(ClaimQuotaProof { id, claim, block: candidate.hash(), g14 }))
    }
}
fn fits_group(group: &Group, ordinary: &Group, archive: u64, rate: ServiceVector, room: ([u64; 6], u64, u64)) -> bool {
    // The winner's signed replay verification is already deducted by Court.
    // The additional packet reader charges each canonical byte and sigop.
    let Some(verify) = group.bytes.checked_add(group.sigops).and_then(|n| n.checked_add(archive)) else {
        return false;
    };
    // Charge both retained copies of the Original/EXEC bodies on the read
    // and write path, plus every source UTXO/created output for this packet.
    let Some(io) = archive.checked_mul(2).and_then(|a| a.checked_add(group.bytes)).and_then(|a| group.utxo_bytes.checked_add(a))
    else {
        return false;
    };
    let need = [1, group.bytes, group.compute, group.transient, group.storage, verify];
    rate.verification_units > 0
        && group.compute <= rate.compute_mass
        && group.transient <= rate.transient_mass
        && need.iter().zip(room.0).all(|(&n, r)| n <= r)
        && ordinary.bandwidth().is_some_and(|background| {
            io.checked_add(background[0]).is_some_and(|n| n <= room.1)
                && group.bytes.checked_add(background[1]).is_some_and(|n| n <= room.2)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_group_budget_checks_contextual_utxo_io_and_transport_independently() {
        let group = Group { bytes: 24, compute: 100, transient: 70, storage: 60, utxo_bytes: 90, sigops: 2 };
        let rate = ServiceVector { compute_mass: 100, transient_mass: 70, verification_units: 1000 };
        let ordinary = Group { bytes: 5, utxo_bytes: 7, ..Default::default() };
        let mut room = ([1, 24, 100, 70, 60, 66], 206, 29);
        assert!(fits_group(&group, &ordinary, 40, rate, room));
        room.1 -= 1;
        assert!(!fits_group(&group, &ordinary, 40, rate, room));
        room.1 += 1;
        room.2 -= 1;
        assert!(!fits_group(&group, &ordinary, 40, rate, room));
        room.2 += 1;
        room.0[4] -= 1;
        assert!(!fits_group(&group, &ordinary, 40, rate, room));
        room.0[4] += 1;
        room.0[5] -= 1;
        assert!(!fits_group(&group, &ordinary, 40, rate, room));
    }
}
