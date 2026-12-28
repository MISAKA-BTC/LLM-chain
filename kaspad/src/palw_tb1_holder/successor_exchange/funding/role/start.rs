//! Future carrier credit belongs to the same sponsored action as the
//! eventual send. Never create an independent "recovery" payer, UTXO,
//! signature, dispatch budget or consensus allocation.
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::{TAG, authorization::OPENING_BYTES};
use std::time::{Duration, Instant};
const NAME: &str = "epoch-start.packet";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Hold,
    Send,
}

impl Phase {
    pub(super) fn check(self, name: &str, packet: &[u8]) -> io::Result<()> {
        if self == Self::Hold && (name != NAME || !packet.starts_with(TAG) || packet.len() != TAG.len() + 64 + OPENING_BYTES) {
            return Err(invalid("only the certified epoch start can be reserved early"));
        }
        Ok(())
    }
}

impl Exchange {
    pub(super) fn prepare_start(
        &mut self,
        worker: &duty_keys::Worker,
        fees: &mut Fees,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        protected: &[TransactionOutpoint],
        epoch: &CommonVssEpoch,
    ) -> io::Result<()> {
        if !self.new_payload_admission
            || !worker.prepares_channels()
            || config.params.palw_tb1_generation.is_none_or(|rules| rules.restart.is_none())
        {
            return Ok(());
        }
        let publication = native.palw_producer_read_generation_v1();
        let daa = native.get_virtual_daa_score();
        let role = &epoch.plan.rounds[2];
        if !(role.release_from_daa..role.deadline_exclusive_daa).contains(&daa) {
            return Ok(());
        }
        let id = worker.id();
        // Only pace local probes. Neither deadline nor authority comes from wall time.
        if self.start_probes.get(&id).is_some_and(|last| last.elapsed() < Duration::from_millis(500)) {
            return Ok(());
        }
        self.start_probes.insert(id, Instant::now());
        let Some(original) = worker.start_original(native, tip, import, epoch, daa, None)? else { return Ok(()) };
        let clock = CandidateGuard::for_packet(&original.packet, publication)?;
        clock.check(native)?;
        // Storage is independent of which of the four elected seats owns
        // this carrier. One offline site cannot consume another seat's budget.
        let storage = self.start_stores.as_mut().map(|stores| stores.poll(&original, true)).transpose();
        let ordinary = ordinary_v3(worker);
        let resident = if ordinary {
            fees.ordinary_role_lane(config.params.genesis.hash, id, epoch.assignment, NAME)? == Lane::Resident
        } else {
            !fees.named_packets.contains(&(epoch.assignment, NAME.to_owned()))
        };
        if resident
            && (!fees.policy.as_ref().is_some_and(|p| p.has_continuation())
                || joint_payer::continued(NAME, epoch.epoch_number, original.seat))
        {
            let action = resident_action(config.params.genesis.hash, id, epoch.assignment, NAME)?;
            // Replay the original unsigned binding, not only its action ID:
            // a changed selected schedule must not inherit the prior hold.
            let sent = self.prepare_role_packet(
                fees,
                native,
                config,
                tip,
                import,
                spent,
                protected,
                id,
                epoch.assignment,
                NAME,
                original.packet,
                publication,
                None,
                ordinary,
                Phase::Hold,
            )?;
            debug_assert!(sent.is_none());
            if !fees.policy.as_ref().is_some_and(|p| p.has_reservation(action)) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        if let Some(None) = storage? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_start_carriers_can_enter_the_unsigned_role_hold() {
        let mut packet = TAG.to_vec();
        packet.resize(TAG.len() + 64 + OPENING_BYTES, 1);
        assert!(Phase::Hold.check(NAME, &packet).is_ok());
        assert!(Phase::Hold.check("joint-ready.packet", &packet).is_err());
        assert!(Phase::Hold.check(NAME, &packet[1..]).is_err());
        packet[0] ^= 1;
        assert!(Phase::Hold.check(NAME, &packet).is_err());
        assert!(Phase::Send.check("joint-ready.packet", b"other").is_ok());
    }

    #[test]
    fn a_future_start_and_its_dispatch_keep_the_same_finite_payer_scope() {
        let h = Hash64::from_u64_word;
        let hold = resident_action(h(1), h(2), h(3), NAME).unwrap();
        assert_eq!(hold, resident_action(h(1), h(2), h(3), "epoch-start.packet").unwrap());
        assert_ne!(hold, resident_action(h(1), h(4), h(3), NAME).unwrap());
        assert_ne!(hold, resident_action(h(1), h(2), h(4), NAME).unwrap());
        assert_ne!(hold, resident_action(h(1), h(2), h(3), "role-freeze.packet").unwrap());
    }
}
