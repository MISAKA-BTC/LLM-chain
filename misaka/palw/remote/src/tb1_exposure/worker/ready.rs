//! Produce Ready from the selected transcript and the enrolled local VSS data.
use super::*;
use crate::tb1_exposure::vss_link::{BootstrapVssLink, Phase};
use kaspa_consensus_core::palw_tb1::{
    qualification::{Tb1Ready, Tb1Roster},
    ready_carrier::encode_ready,
    signatures::{READY_CONTEXT, ready_message},
    vss_holder::VssHolder,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87VerificationKey};

impl BootstrapReleaseDuty {
    /// Read back this enrolled holder's durable Ready only while its VSS cut
    /// is on the selected branch and a child can still carry it.
    pub fn current_ready(
        &mut self,
        native: &dyn ConsensusApi,
        plan: &Tb1BootstrapPlan,
        dealer: u32,
        storage: &[u8; 32],
        outbox: &ReleaseOutbox,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(&Some(end)) = self.ready_ends.get(dealer as usize) else { return Ok(None) };
        self.journal.observe_branch(native)?;
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let head = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?;
        if head.blue_score < plan.consistent_blue
            || head.blue_score >= plan.ready_blue
            || !native.is_chain_ancestor_of(end, tip).map_err(Tb1CustodyError::NativeRead)?
        {
            return Ok(None);
        }
        let id = self.round.id();
        let slot = self.journal.slot;
        let packet = outbox.read_ready(&id, slot, dealer, 8192)?;
        let row = kaspa_consensus_core::palw_tb1::ready_carrier::verify_ready_packet(&packet, &id, slot, dealer, &self.journal.key)
            .ok_or_else(|| invalid("invalid TB1 Ready in publisher outbox"))?;
        if row.end.end_anchor != end.as_bytes() {
            return Err(invalid("TB1 Ready outbox cut differs from selected VSS end"));
        }
        self.journal.recover_ready_share(&row, storage)?;
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(Tb1CustodyError::ViewChanged { tip }.into());
        }
        Ok(Some(packet))
    }

    /// Each dealer can finish independently. A failed handoff remains pending.
    pub fn poll_ready(
        &mut self,
        native: &dyn ConsensusApi,
        plan: &Tb1BootstrapPlan,
        params: &Params,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        mut deliver: impl FnMut(&[u8; 64], u32, u32, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let tip = native.get_sink();
        let mut head = native.get_header(tip).map_err(Tb1CustodyError::NativeRead)?;
        if head.blue_score < plan.consistent_blue || head.blue_score >= plan.ready_blue {
            return Ok(());
        }
        self.journal.observe_branch(native)?;
        if kaspa_consensus_core::palw_tb1::bootstrap::holder_plan_at(params, head.daa_score) != Some(plan.id()) {
            return Err(invalid("TB1 Ready plan differs from genesis"));
        }
        let epoch = stable_import_epoch(native)?;
        let mut end = None;
        while head.blue_score > plan.exchange_blue {
            if head.blue_score == plan.consistent_blue {
                end = Some(head.hash);
            }
            let parent = native.get_ghostdag_data(head.hash).map_err(Tb1CustodyError::NativeRead)?.selected_parent;
            let prior = native.get_header(parent).map_err(Tb1CustodyError::NativeRead)?;
            if prior.blue_score >= head.blue_score {
                return Err(invalid("nondecreasing TB1 Ready history"));
            }
            head = prior;
        }
        let Some(end) = end.filter(|_| head.blue_score == plan.exchange_blue) else { return Ok(()) };
        let round = &self.round;
        let slot = self.journal.slot;
        let keys = plan.holder_keys.map(MLDSA87VerificationKey::new);
        let coords = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        let mut first_error = None;
        for (i, sent) in self.ready_ends.iter_mut().enumerate() {
            if *sent == Some(end) {
                continue;
            }
            let dealer = i as u32;
            let packet =
                match self.journal.stored_ready_packet(native, plan, params, key, storage, round, roster, dealer, head.hash, end) {
                    Ok(Some(packet)) => packet,
                    Ok(None) => continue,
                    Err(e) => {
                        first_error.get_or_insert(e);
                        continue;
                    }
                };
            self.journal.check_halt()?;
            self.journal.check_journal_path()?;
            if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
                return Err(Tb1CustodyError::ViewChanged { tip }.into());
            }
            match deliver(&round.id(), slot, dealer, &packet) {
                Ok(()) => *sent = Some(end),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

impl Tb1ExposureJournal {
    #[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
    fn stored_ready_packet(
        &mut self,
        native: &dyn ConsensusApi,
        plan: &Tb1BootstrapPlan,
        params: &Params,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        round: &Tb1MiningRound,
        roster: Tb1Roster<'_>,
        dealer: u32,
        exchange: Hash64,
        end: Hash64,
    ) -> io::Result<Option<Vec<u8>>> {
        let slot = self.slot;
        let (row, col) = self.stored_dealer_input(params, plan, round.purpose, dealer, key, storage)?;
        let mut holder = VssHolder::new(roster, round.id(), dealer, slot, &row, &col)?;
        for peer in (0..roster.holder_keys.len() as u32).filter(|&peer| peer != slot) {
            BootstrapVssLink::new(params, plan, round.purpose, dealer, peer, slot, Phase::CrossCheck)?.reopen_cross_check(
                self,
                key,
                storage,
                &mut holder,
            )?;
        }
        let Some(ready) = self.retain_vss_ready(native, &holder, round, end, plan, exchange, storage)? else {
            return Ok(None);
        };
        let msg = ready_message(&ready, params.max_block_mass as usize).ok_or_else(|| invalid("invalid TB1 Ready message"))?;
        let mut entropy = [0; 32];
        SystemRandom::new().fill(&mut entropy).map_err(|_| io::Error::other("TB1 Ready entropy unavailable"))?;
        let sig = ml_dsa_87::sign(&key.signing_key, &msg, READY_CONTEXT, entropy).map_err(|_| invalid("TB1 Ready signing failed"))?;
        let packet =
            encode_ready(&Tb1Ready { signature: sig.as_slice(), ..ready }).ok_or_else(|| invalid("invalid TB1 Ready carrier"))?;
        Ok(Some(packet))
    }
}
