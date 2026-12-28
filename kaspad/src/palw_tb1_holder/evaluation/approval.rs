//! A replay permit is consumed in memory. Neither an unsigned record nor an
//! earlier signature can start a submission after a restart or a reorg.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_tb1::panel_reply_carrier::{PanelReplayDuty, REPLAY_SIGNATURE_DOMAIN, encode_panel_replies, panel_reply_commitment},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature};
use misaka_palw_remote::tb1_exposure::{exec_input::evaluation_worker::claim_lock, holder_key::load_signing_seat};
use std::fs::File;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    signing_directory: PathBuf,
    receipt: Hash64,
    duty: Hash64,
}

impl Spec {
    pub(super) fn bind(&mut self, root: &Path, key: &MLDSA87VerificationKey, fees: &ReadyFees) -> io::Result<()> {
        if self.signing_directory.as_os_str().is_empty()
            || self.receipt == Hash64::default()
            || self.duty == Hash64::default()
            || fees.is_fee_payer(key)
        {
            return Err(invalid("expected independent evaluation seat, receipt and duty"));
        }
        self.signing_directory = root.join(&self.signing_directory);
        if !self.signing_directory.symlink_metadata()?.is_dir() {
            return Err(invalid("expected evaluation custody directory"));
        }
        Ok(())
    }

    pub(super) fn matches(&self, draw: &PanelReplayDuty, actor: Hash64) -> bool {
        self.receipt == draw.original_block && self.duty == Hash64::from_bytes(draw.duty) && draw.selected.as_slice() == [actor]
    }
}

pub(super) struct Permit {
    pub(super) draw: PanelReplayDuty,
    pub(super) instance: Weak<dyn ConsensusApi>,
    pub(super) tip: Hash64,
    pub(super) epoch: u64,
    pub(super) generation: u64,
}

pub(in crate::palw_tb1_holder) struct Reply {
    permit: Permit,
    daa: u64,
    _guard: File,
    pub(in crate::palw_tb1_holder) packets: [Vec<u8>; 2],
}

impl Reply {
    pub(in crate::palw_tb1_holder) fn check(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        self.permit.check(native, self.daa)
    }

    pub(in crate::palw_tb1_holder) fn verify(&self, pair: &[kaspa_consensus_core::tx::Transaction]) -> io::Result<()> {
        self.permit.draw.check_reply_group(pair, self.daa).map(|_| ())
    }
}

impl Permit {
    fn belongs_to(&self, instance: &Weak<dyn ConsensusApi>, tip: Hash64, epoch: u64) -> bool {
        self.tip == tip && self.epoch == epoch && instance.ptr_eq(&self.instance) && self.instance.strong_count() != 0
    }

    fn check(&self, native: &dyn ConsensusApi, daa: u64) -> io::Result<()> {
        current(native, self.tip, self.epoch)?;
        if native.palw_producer_read_generation_v1() != Some(self.generation)
            || native.get_virtual_daa_score() != daa
            || daa >= self.draw.deadline
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

fn unobstructed(dir: &Path, role: &Spec) -> io::Result<bool> {
    for name in [
        format!("evaluation-{}.waiting", role.duty),
        format!("evaluation-{}.candidate", role.receipt),
        format!("evaluation-{}.filing", role.receipt),
    ] {
        match dir.join(name).symlink_metadata() {
            Ok(_) => return Ok(false),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (),
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

impl Service {
    pub(in crate::palw_tb1_holder) fn approval(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        instance: &Weak<dyn ConsensusApi>,
        epoch: u64,
    ) -> io::Result<Option<Reply>> {
        let Some(role) = &self.spec.approval else { return Ok(None) };
        let Some(permit) = self.permit.lock().map_err(|_| invalid("evaluation permit lock"))?.take() else { return Ok(None) };
        let daa = native.get_virtual_daa_score();
        if !permit.belongs_to(instance, tip, epoch)
            || !params.palw_qf1_evaluation_transport_at(daa)
            || self.spec.genesis != params.genesis.hash
        {
            return Ok(None);
        }
        permit.check(native, daa)?;
        let actor = actor_id(&self.key);
        let claim = self.spec.original;
        let Some(state) = native.palw_qf1_evaluation_state(tip, claim, actor)? else { return Ok(None) };
        let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let Some(draw) = state.qf1_bound_panel_draw(chain.as_bytes(), claim, tip) else { return Ok(None) };
        if draw != permit.draw
            || !role.matches(&draw, actor)
            || state.qf1_evaluation_actor(claim) != Some(actor)
            || state.qf1_deadlines(claim).is_some()
            || state.qf1_panel_material_pending(claim)
            || state.qf1_bmr1_requires_consent(claim)
            || state.last_point().is_none_or(|point| point.daa_score > daa)
        {
            return Ok(None);
        }
        let reference = observed::reference(native, &state, tip, claim, actor)?;
        let (dir, guard) = claim_lock(&self.spec.directory, claim)?;
        if !unobstructed(&dir, role)? {
            return Ok(None);
        }
        permit.check(native, daa)?;
        let name = format!("evaluation-{}.signature", role.duty);
        let signature = match load(&dir.join(&name), MLDSA87_SIGNATURE_LEN, true) {
            Ok(bytes) => MLDSA87Signature::new(bytes.try_into().map_err(|_| invalid("invalid retained approval"))?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let expected = self.key.as_slice().try_into().map_err(|_| invalid("invalid evaluation key"))?;
                let seat = load_signing_seat(&role.signing_directory, &[expected], 0)?;
                permit.check(native, daa)?;
                let message = replay_message(&draw.duty, actor);
                let sig = crate::gc2_bootstrap::sign_leaf(&seat.signing_key, &message, REPLAY_SIGNATURE_DOMAIN, [0; 32])
                    .map_err(|_| invalid("could not sign evaluation reply"))?;
                panel_reply_commitment(&draw.duty, &draw.selected, &[(&self.key, &sig)])?;
                retain_once(&dir, &name, sig.as_slice())?;
                sig
            }
            Err(err) => return Err(err),
        };
        let replies = [(&self.key, &signature)];
        panel_reply_commitment(&draw.duty, &draw.selected, &replies)?;
        permit.check(native, daa)?;
        let packets = [encode_panel_replies(&replies), reference.encode().to_vec()];
        Ok(Some(Reply { permit, daa, _guard: guard, packets }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn duty() -> PanelReplayDuty {
        PanelReplayDuty {
            chain: [1; 64],
            original: Hash64::from_u64_word(2),
            original_block: Hash64::from_u64_word(3),
            certificate: Hash64::from_u64_word(4),
            deadline: 100,
            duty: [5; 64],
            selected: vec![Hash64::from_u64_word(6)],
        }
    }

    fn role() -> Spec {
        let draw = duty();
        Spec { signing_directory: "seat".into(), receipt: draw.original_block, duty: Hash64::from_bytes(draw.duty) }
    }

    #[test]
    fn approval_role_requires_one_pinned_receipt_duty_and_actor() {
        let spec = role();
        let draw = duty();
        let actor = draw.selected[0];
        assert!(spec.matches(&draw, actor));
        assert!(!spec.matches(&draw, draw.original));
        for changed in [
            PanelReplayDuty { original_block: draw.original, ..duty() },
            PanelReplayDuty { duty: [0; 64], ..duty() },
            PanelReplayDuty { selected: vec![actor, actor], ..duty() },
        ] {
            assert!(!spec.matches(&changed, actor));
        }
    }

    #[test]
    fn evidence_and_waiting_records_exclude_approval_even_for_broken_links() {
        let root = tempfile::tempdir().unwrap();
        let spec = role();
        let (dir, _lock) = claim_lock(root.path(), duty().original).unwrap();
        assert!(unobstructed(&dir, &spec).unwrap());
        assert!(claim_lock(root.path(), duty().original).is_err());
        for name in [
            format!("evaluation-{}.waiting", spec.duty),
            format!("evaluation-{}.candidate", spec.receipt),
            format!("evaluation-{}.filing", spec.receipt),
        ] {
            let path = dir.join(name);
            std::os::unix::fs::symlink("missing", &path).unwrap();
            assert!(!unobstructed(&dir, &spec).unwrap());
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn matching_tip_never_reuses_a_permit_across_import_or_instance_changes() {
        struct Node;
        impl ConsensusApi for Node {}
        let first: Arc<dyn ConsensusApi> = Arc::new(Node);
        let second: Arc<dyn ConsensusApi> = Arc::new(Node);
        let tip = Hash64::from_u64_word(10);
        let permit = Permit { draw: duty(), tip, epoch: 1, generation: 2, instance: Arc::downgrade(&first) };
        assert!(permit.belongs_to(&Arc::downgrade(&first), tip, 1));
        assert!(!permit.belongs_to(&Arc::downgrade(&second), tip, 1));
        assert!(!permit.belongs_to(&permit.instance, tip, 2));
        assert!(!permit.belongs_to(&permit.instance, Hash64::default(), 1));
        drop(first);
        assert!(!permit.belongs_to(&permit.instance, tip, 1));
    }
}
