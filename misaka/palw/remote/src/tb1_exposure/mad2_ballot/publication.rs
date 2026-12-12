//! Body evidence for the isolated MAD2 enrollment. The coinbase commitments
//! and their domain-separated signature meanings are unchanged.
use super::*;
use kaspa_consensus_core::{block::Block, palw_tb1::qf1_work_carrier::CertifiedQf1Work, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};

use kaspa_consensus_core::palw_tb1::mad2_proposal::TAG as PROPOSAL;
use kaspa_consensus_core::palw_tb1::mad2_quorum::{self, LEGACY_TAG as QUORUM};
const SIGNATURE_BYTES: usize = kaspa_consensus_core::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
const ROW_BYTES: usize = 4 + SIGNATURE_BYTES;

fn evidence<'b>(block: &'b Block, tag: &[u8; 8]) -> io::Result<&'b [u8]> {
    let mut carriers = block
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.strip_prefix(tag));
    let body = carriers.next().ok_or_else(|| invalid("missing MAD2 body evidence"))?;
    if carriers.next().is_some() {
        return Err(invalid("multiple MAD2 evidence carriers"));
    }
    Ok(body)
}

impl AdmissionRoster<'_> {
    pub fn sign_roster_transition(&self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        terms: &kaspa_consensus_core::palw_tb1::mad2_rotation::Terms, successor_keys: &[u8],
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        use kaspa_consensus_core::palw_tb1::mad2_rotation;
        let (epoch, _, _, until) = state.mad2_generation(terms.previous.block).ok_or_else(|| invalid("missing outgoing generation"))?;
        if state.mad2_admission_authority() != Some(terms.previous) || self.commitment(self.keys.len())? != terms.previous.marker
            || self.epoch != epoch || epoch.checked_add(1) != Some(terms.generation)
            || terms.boundary_daa >= until || !terms.valid_successor(self.network(), successor_keys)
            || state.last_point().is_none_or(|point| point.daa_score >= until)
            || self.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("rotation is outside the outgoing committee mandate"));
        }
        let lock = Sha3_512::new().chain_update(mad2_rotation::DOMAIN).chain_update(self.network())
            .chain_update(terms.previous.marker).chain_update(terms.generation.to_be_bytes()).finalize().into();
        sign_reserved(directory, lock, slot, key, terms.message(self.network(), successor_keys), mad2_rotation::DOMAIN, randomness)
    }

    pub fn roster_transition_payload(&self, terms: &kaspa_consensus_core::palw_tb1::mad2_rotation::Terms,
        successor_keys: &[u8], rows: &[AdmissionSignature<'_>]) -> io::Result<Vec<u8>> {
        use kaspa_consensus_core::palw_tb1::mad2_rotation;
        if self.commitment(self.keys.len())? != terms.previous.marker || !terms.valid_successor(self.network(), successor_keys) {
            return Err(invalid("wrong outgoing committee or successor roster"));
        }
        mad2_quorum::verify_ordered_signatures(self.keys.len(), |slot| self.keys.get(slot)?.as_slice().try_into().ok(),
            rows.iter().map(|row| (row.slot, &row.signature.as_slice()[..])), terms.message(self.network(), successor_keys),
            mad2_rotation::DOMAIN, mad2_rotation::QUORUM_DOMAIN).ok_or_else(|| invalid("invalid transition signatures"))?;
        let mut witness = Vec::new();
        self.append_yes_witness(&mut witness, terms.previous.block, rows);
        terms.payload(successor_keys, &witness)
    }

    fn retirement_cut(
        &self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment, case_id: Hash64, parent: Hash64,
    ) -> io::Result<(mad2_admission::retirement::Ballot, kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt, u64)> {
        let review = native.palw_bmr1_review_collateral(parent, case_id)?.ok_or_else(|| invalid("no active BMR1 case"))?;
        let authority = review.opening.authority;
        if review.parent != parent || authority.block != enrollment.accepting_block || authority.marker != enrollment.authorized_marker
            || authority.marker != self.commitment(enrollment.max_roster)?
        {
            return Err(invalid("retirement differs from the active case or roster"));
        }
        let ballot = mad2_admission::retirement::Ballot::from_review(self.genesis, &review)
            .ok_or_else(|| invalid("retirement sequence exhausted"))?;
        Ok((ballot, authority, review.parent_daa))
    }

    /// Sign the caller's reviewed cut only while its collateral and authority
    /// are current. Reusing a seat on the same cut requires the identical vote.
    pub fn sign_model_retirement(
        &self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment, expected: &mad2_admission::retirement::Ballot,
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let (ballot, authority, _) = self.retirement_cut(native, enrollment, expected.case_id, parent)?;
        if ballot != *expected || self.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("retirement signing cut or seat differs"));
        }
        let vote_key = Sha3_512::new().chain_update(b"MISAKA/private/BMR1/retirement-vote-key/v1")
            .chain_update(self.network()).chain_update(authority.marker).chain_update(ballot.case_id.as_bytes())
            .chain_update(parent.as_bytes()).finalize().into();
        let sig = sign_reserved(directory, vote_key, slot, key, ballot.message(self.network(), authority),
            mad2_admission::retirement::SIGN_DOMAIN, randomness)?;
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(sig)
    }

    /// Re-read the active case before assembling a MODEL_RETIRE quorum.
    pub fn model_retirement_payload(
        &self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment, case_id: Hash64,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        use mad2_admission::retirement::TAG;
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let (ballot, authority, daa) = self.retirement_cut(native, enrollment, case_id, parent)?;
        if rows.len() > self.keys.len() {
            return Err(invalid("too many retirement votes"));
        }
        let mut payload = TAG.to_vec();
        borsh::to_writer(&mut payload, &ballot)?;
        self.append_yes_witness(&mut payload, parent, rows);
        let tx = kaspa_consensus_core::tx::Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        if ballot.verify(std::slice::from_ref(&tx), self.network(), authority, daa).is_none() {
            return Err(invalid("invalid retirement quorum"));
        }
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(tx.payload)
    }

    fn append_yes_witness(&self, payload: &mut Vec<u8>, parent: Hash64, rows: &[AdmissionSignature<'_>]) {
        payload.extend_from_slice(&self.epoch.to_be_bytes());
        payload.extend_from_slice(&self.fault_budget.to_be_bytes());
        for key in self.keys {
            payload.extend_from_slice(key.as_slice());
        }
        payload.extend_from_slice(parent.as_byte_slice());
        payload.push(1);
        for row in rows {
            payload.extend_from_slice(&row.slot.to_be_bytes());
            payload.extend_from_slice(row.signature.as_slice());
        }
    }

    /// Sign a scoped stop or release on an authenticated native state carriage.
    pub fn sign_model_safety_at_cut(&self, params: &kaspa_consensus_core::config::params::Params,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, control: &mad2_admission::control::Control,
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        let scope = state.model_safety_signing_scope(control, params).ok_or_else(|| invalid("stale model safety scope"))?;
        let authority = state.mad2_admission_authority().ok_or_else(|| invalid("missing model governance enrollment"))?;
        let profile = state.model_governance_profile_at(params, state.last_point().ok_or_else(|| invalid("missing selected point"))?.daa_score).ok_or_else(|| invalid("missing model governance profile"))?;
        let assignment = control.role_assignment(profile);
        self.sign_scoped_control(params, control, assignment, control.scoped_message(self.network(), authority, assignment, scope),
            directory, slot, key, randomness)
    }

    /// A tip review needs the same conflict reservation as a direct native state read.
    pub fn sign_checked_stop(&self, params: &kaspa_consensus_core::config::params::Params,
        stop: &mad2_admission::control::stop_review::CheckedStop, directory: &std::path::Path,
        slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32]) -> io::Result<MLDSA87Signature> {
        if stop.network() != self.network() { return Err(invalid("different model stop network")); }
        self.sign_scoped_control(params, &stop.control(), stop.assignment(), stop.message().as_bytes(),
            directory, slot, key, randomness)
    }

    fn sign_scoped_control(&self, params: &kaspa_consensus_core::config::params::Params,
        control: &mad2_admission::control::Control, assignment: Hash64, message: [u8; 64],
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        self.check_governance_slot(params, assignment, slot, key)?;
        let vote_key = Sha3_512::new().chain_update(mad2_admission::control::SCOPED_VOTE_KEY).chain_update(self.network())
            .chain_update(control.model.as_bytes()).chain_update(control.sequence.to_be_bytes()).finalize().into();
        sign_reserved(directory, vote_key, slot, key, message,
            control.scoped_domain(), randomness)
    }

    fn check_governance_slot(&self, params: &kaspa_consensus_core::config::params::Params, assignment: Hash64,
        slot: u32, key: &MLDSA87KeyPair) -> io::Result<()> {
        if params.genesis.hash != self.genesis || params.net.to_string() != self.chain_id
            || self.keys.get(slot as usize).map(|key| key.as_slice()) != Some(key.verification_key.as_slice())
            || mad2_admission::control::assignment(self.epoch, self.fault_budget, self.keys.iter().map(|key| key.as_slice())) != Some(assignment)
        { return Err(invalid("signer outside model governance role or network")); }
        Ok(())
    }

    /// Validate the exact ordered quorum before fee signing.
    pub fn checked_stop_payload(&self, stop: &mad2_admission::control::stop_review::CheckedStop,
        rows: &[AdmissionSignature<'_>]) -> io::Result<(Vec<u8>, Hash64)> {
        if stop.network() != self.network() || rows.len() != self.fault_budget as usize * 2 + 1 {
            return Err(invalid("model stop network or quorum differs"));
        }
        let control = stop.control();
        let mut bytes = mad2_admission::control::SCOPED_TAG.to_vec();
        borsh::to_writer(&mut bytes, &control)?;
        borsh::to_writer(&mut bytes, &stop.scope())?;
        self.append_yes_witness(&mut bytes, control.parent, rows);
        let tx = kaspa_consensus_core::tx::Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes);
        let marker = stop.marker(&tx).ok_or_else(|| invalid("invalid MODEL_STOP signatures or scope"))?;
        Ok((tx.payload, marker))
    }

    pub fn model_safety_payload(&self, params: &kaspa_consensus_core::config::params::Params,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, control: &mad2_admission::control::Control,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        let scope = state.model_safety_signing_scope(control, params).ok_or_else(|| invalid("stale model safety scope"))?;
        let mut bytes = mad2_admission::control::SCOPED_TAG.to_vec();
        borsh::to_writer(&mut bytes, control)?;
        borsh::to_writer(&mut bytes, &scope)?;
        self.append_yes_witness(&mut bytes, control.parent, rows);
        let tx = kaspa_consensus_core::tx::Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes);
        state.common_admission_update(std::slice::from_ref(&tx), self.network(), state.last_point().unwrap().daa_score,
            params, |_, _| false).ok_or_else(|| invalid("invalid scoped model safety certificate"))?;
        Ok(tx.payload)
    }

    pub fn sign_burn_resume_at_cut(&self, params: &kaspa_consensus_core::config::params::Params,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, control: &kaspa_consensus_core::palw_model_pause_v1::carrier::Control,
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        let (authority, assignment) = control.bft_resume_terms(state, params).ok_or_else(|| invalid("stale BurnResume terms"))?;
        self.check_governance_slot(params, assignment, slot, key)?;
        let vote_key = Sha3_512::new().chain_update(mad2_quorum::BURN_RESUME_DOMAIN).chain_update(self.network())
            .chain_update(control.intent.class.as_bytes()).chain_update(control.intent.expected_generation.to_be_bytes()).finalize().into();
        sign_reserved(directory, vote_key, slot, key, mad2_quorum::burn_resume_message(authority, assignment, control.resume_message()),
            mad2_quorum::BURN_RESUME_DOMAIN, randomness)
    }

    pub fn burn_resume_payload(&self, params: &kaspa_consensus_core::config::params::Params,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, control: &kaspa_consensus_core::palw_model_pause_v1::carrier::Control,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        let (authority, assignment) = control.bft_resume_terms(state, params).ok_or_else(|| invalid("invalid BurnResume terms"))?;
        let mut witness = Vec::new();
        self.append_yes_witness(&mut witness, control.predecessor, rows);
        mad2_quorum::verify_burn_resume(&witness, self.network(), authority, assignment, control.predecessor, control.resume_message())
            .ok_or_else(|| invalid("invalid BurnResume certificate"))?;
        Ok(control.payload(&witness))
    }

    /// Persist the period vote before exposing a BFT service signature. The
    /// journal scope spans branches under the same enrolled authority.
    pub fn sign_service_plan(
        &self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment, plan: &mad2_admission::service::Plan,
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        use mad2_admission::service::PERIOD_DAA;
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let authority = native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?
            .ok_or_else(|| invalid("missing BFT service enrollment"))?;
        let daa = native.get_header(parent).map_err(io::Error::other)?.daa_score;
        if plan.parent != parent || Some(plan.period) != (daa / PERIOD_DAA).checked_add(1)
            || authority.block != enrollment.accepting_block || authority.marker != enrollment.authorized_marker
            || authority.marker != self.commitment(enrollment.max_roster)? || plan.payees.len() != self.keys.len()
            || !(1..=64).contains(&plan.payees.len()) || plan.payees.contains(&Hash64::default())
            || self.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice())
        {
            return Err(invalid("BFT service signing cut, seat or payees differ from enrollment"));
        }
        let signature = self.sign_service_at_cut(authority, parent, daa, plan, directory, slot, key, randomness)?;
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(signature)
    }

    /// Authorize a private service plan against an independently opened native
    /// enrollment. The on-chain verifier checks the parent and period once more.
    pub fn sign_service_at_cut(&self, authority: kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt,
        parent: Hash64, daa: u64, plan: &mad2_admission::service::Plan, directory: &std::path::Path, slot: u32,
        key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        use mad2_admission::service::{DOMAIN, PERIOD_DAA};
        if plan.parent != parent || Some(plan.period) != (daa / PERIOD_DAA).checked_add(1)
            || authority.marker != self.commitment(64)? || plan.payees.len() != self.keys.len()
            || plan.payees.contains(&Hash64::default())
            || self.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice())
        { return Err(invalid("service signer, enrollment, period or payout directions differ")); }
        let vote_key = Sha3_512::new().chain_update(b"MISAKA/private/MOE3/BFT-period-vote-key/v1")
            .chain_update(self.network()).chain_update(authority.marker).chain_update(authority.block.as_byte_slice())
            .chain_update(plan.period.to_be_bytes()).finalize().into();
        sign_reserved(directory, vote_key, slot, key, plan.message(self.network(), authority), DOMAIN, randomness)
    }

    /// Publish payout directions for the next BFT service period, bound to
    /// this enrollment and the same selected parent used by every signer.
    pub fn service_plan_payload(&self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment,
        plan: &mad2_admission::service::Plan, rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let authority = native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?
            .ok_or_else(|| invalid("missing BFT service enrollment"))?;
        if plan.parent != parent || plan.payees.len() != self.keys.len() || rows.len() > self.keys.len()
            || authority.block != enrollment.accepting_block || authority.marker != enrollment.authorized_marker
            || authority.marker != self.commitment(enrollment.max_roster)?
        { return Err(invalid("BFT service plan differs from enrollment")); }
        let daa = native.get_header(parent).map_err(io::Error::other)?.daa_score;
        let payload = self.service_payload_at_cut(authority, parent, daa, plan, rows)?;
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(payload)
    }

    pub fn service_payload_at_cut(&self, authority: kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt,
        parent: Hash64, daa: u64, plan: &mad2_admission::service::Plan, rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        use mad2_admission::service;
        if rows.len() > self.keys.len() { return Err(invalid("too many service signers")); }
        let mut bytes = service::TAG.to_vec();
        borsh::to_writer(&mut bytes, plan)?;
        self.append_yes_witness(&mut bytes, parent, rows);
        let tx = kaspa_consensus_core::tx::Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes);
        service::Plan::verify(std::slice::from_ref(&tx), self.network(), authority, parent, daa)
            .ok_or_else(|| invalid("invalid BFT service authorization"))?;
        Ok(tx.payload)
    }

    /// Persist the assigned member's model review vote at this selected parent.
    pub fn sign_model_review(
        &self, native: &dyn ConsensusApi, enrollment: &AdmissionEnrollment, terms: &mad2_admission::review::Terms,
        directory: &std::path::Path, slot: u32, key: &MLDSA87KeyPair, randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let authority = match terms.action {
            mad2_admission::review::Action::Open => native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?
                .ok_or_else(|| invalid("missing review authority"))?,
            mad2_admission::review::Action::Reject { .. } => native.palw_bmr1_review_collateral(parent, terms.case_id)?
                .ok_or_else(|| invalid("missing frozen review authority"))?.opening.authority,
        };
        if terms.parent != parent || terms.deadline <= native.get_header(parent).map_err(io::Error::other)?.daa_score
            || authority.block != enrollment.accepting_block || authority.marker != enrollment.authorized_marker
            || authority.marker != self.commitment(enrollment.max_roster)?
            || self.keys.get(slot as usize).map(|k|k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("retirement review cut, deadline or signer differs"));
        }
        let vote_key = Sha3_512::new().chain_update(b"MISAKA/private/BMR1/model-review-vote-key/v1")
            .chain_update(self.network()).chain_update(authority.marker).chain_update(terms.model.as_byte_slice())
            .chain_update(terms.sequence.to_be_bytes()).chain_update(parent.as_byte_slice()).finalize().into();
        let signature = sign_reserved(directory, vote_key, slot, key, terms.message(self.network(),authority),
            terms.action.domain(), randomness)?;
        if native.get_sink()!=parent || stable_import_epoch(native)?!=epoch { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(signature)
    }

    /// Assemble the separate case-control quorum against the current native enrollment.
    pub fn retirement_review_payload(
        &self,
        native: &dyn ConsensusApi,
        enrollment: &AdmissionEnrollment,
        terms: &mad2_admission::review::Terms,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vec<u8>> {
        let epoch = stable_import_epoch(native)?;
        let parent = native.get_sink();
        let authority = match terms.action {
            mad2_admission::review::Action::Open => native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?
                .ok_or_else(|| invalid("missing review authority"))?,
            mad2_admission::review::Action::Reject { .. } => native.palw_bmr1_review_collateral(parent, terms.case_id)?
                .ok_or_else(|| invalid("missing frozen review authority"))?.opening.authority,
        };
        if terms.parent != parent || authority.block != enrollment.accepting_block
            || authority.marker != enrollment.authorized_marker || authority.marker != self.commitment(enrollment.max_roster)?
        {
            return Err(invalid("review differs from the current enrollment or parent"));
        }
        if rows.len() < self.keys.len() - self.fault_budget as usize || rows.len() > self.keys.len() {
            return Err(invalid("invalid review quorum size"));
        }
        let mut payload = mad2_admission::review::TAG.to_vec();
        borsh::to_writer(&mut payload, terms)?;
        let message = terms.message(self.network(), authority);
        let mut previous = None;
        for row in rows {
            let key = self.keys.get(row.slot as usize).ok_or_else(|| invalid("review slot outside assigned roster"))?;
            if previous.is_some_and(|slot| slot >= row.slot) || ml_dsa_87::portable::verify(key, &message, terms.action.domain(), row.signature).is_err() {
                return Err(invalid("invalid review signature or slot order"));
            }
            previous = Some(row.slot);
        }
        self.append_yes_witness(&mut payload, parent, rows);
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(payload)
    }
}

impl OpenProposal<'_> {
    pub fn member_vote_payload(&self, vote: Vote, row: AdmissionSignature<'_>) -> io::Result<Vec<u8>> {
        if !self.common { return Err(invalid("public member notice needs a common opening")); }
        let key = self.roster.keys.get(row.slot as usize).ok_or_else(|| invalid("unknown member slot"))?;
        ml_dsa_87::portable::verify(key, &self.ballot(vote), self.sign_domain(), row.signature).map_err(|_| invalid("invalid member vote"))?;
        let mut bytes = mad2_admission::MEMBER_TAG.to_vec();
        bytes.extend_from_slice(&self.roster.epoch.to_be_bytes());
        bytes.extend_from_slice(&self.roster.fault_budget.to_be_bytes());
        for key in self.roster.keys { bytes.extend_from_slice(key.as_slice()); }
        self.write_quorum_rows(&mut bytes, vote, std::slice::from_ref(&row));
        Ok(bytes)
    }

    pub fn assigned_quorum_payload(&self, vote: Vote, rows: &[AdmissionSignature<'_>]) -> io::Result<Vec<u8>> {
        self.quorum_marker(vote, rows)?;
        let mut payload = if self.common { mad2_admission::QUORUM_TAG } else { mad2_quorum::TAG }.to_vec();
        payload.extend_from_slice(&self.roster.epoch.to_be_bytes());
        payload.extend_from_slice(&self.roster.fault_budget.to_be_bytes());
        for key in self.roster.keys {
            payload.extend_from_slice(key.as_slice());
        }
        self.write_quorum_rows(&mut payload, vote, rows);
        Ok(payload)
    }

    /// Producer-side coinbase marker and corresponding lifecycle payload.
    pub fn quorum_publication(&self, vote: Vote, rows: &[AdmissionSignature<'_>]) -> io::Result<([u8; 64], Vec<u8>)> {
        if self.common { return Err(invalid("common ballots require the assigned quorum carrier")); }
        let marker = self.quorum_marker(vote, rows)?;
        let mut payload = QUORUM.to_vec();
        self.write_quorum_rows(&mut payload, vote, rows);
        Ok((marker, payload))
    }

    fn write_quorum_rows(&self, payload: &mut Vec<u8>, vote: Vote, rows: &[AdmissionSignature<'_>]) {
        payload.extend_from_slice(self.anchor.as_byte_slice());
        payload.push(vote as u8);
        for row in rows {
            payload.extend_from_slice(&row.slot.to_be_bytes());
            payload.extend_from_slice(row.signature.as_slice());
        }
    }
}

/// A verified historical vote for the supplied work at one parent. Current
/// policy, generation, active stops and the decision to grant effects belong
/// to the admission transition.
#[derive(Debug, PartialEq, Eq)]
pub struct PublishedAdmissionVote {
    parent: Hash64,
    anchor: Hash64,
    accepted: Hash64,
    proposal: Proposal,
    decision: Vote,
}

impl PublishedAdmissionVote {
    pub fn parent(&self) -> Hash64 {
        self.parent
    }
    pub fn anchor(&self) -> Hash64 {
        self.anchor
    }
    pub fn accepted(&self) -> Hash64 {
        self.accepted
    }
    pub fn proposal(&self) -> &Proposal {
        &self.proposal
    }
    pub fn decision(&self) -> Vote {
        self.decision
    }
}

/// Select the latest decided generation for this verified work directly from
/// native state, including a later NO. Stops and claim effects are separate.
pub fn read_latest_qf1_work_vote(
    native: &dyn ConsensusApi,
    work: &CertifiedQf1Work<'_>,
) -> io::Result<Option<PublishedAdmissionVote>> {
    let (parent, model, disclosure) = work.registered_readout();
    latest_vote(native, parent, model, disclosure)
}

/// Look up the branch decision before a draw, using the registration owner's
/// signed model identity. A YES alone grants no claim or reservation rights.
pub fn read_exec_registration_vote(
    native: &dyn ConsensusApi,
    parent: Hash64,
    context: &[u8],
    signature: &MLDSA87Signature,
    disclosure: &[u8],
) -> io::Result<Option<PublishedAdmissionVote>> {
    use kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration;
    let (registration, _) = ExecRegistration::verify(context, signature).map_err(|_| invalid("invalid signed EXEC registration"))?;
    let model = ReadoutRegistration::from_exec(&registration).map_err(invalid)?;
    latest_vote(native, parent, &model, disclosure)
}

fn latest_vote(
    native: &dyn ConsensusApi,
    parent: Hash64,
    model: &ReadoutRegistration,
    disclosure: &[u8],
) -> io::Result<Option<PublishedAdmissionVote>> {
    let epoch = stable_import_epoch(native)?;
    let head = native.palw_mad2_latest_additional_ballot(parent, model, disclosure);
    if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(head.map_err(io::Error::other)?.map(|(accepted, vote)| PublishedAdmissionVote {
        parent,
        accepted,
        proposal: vote.proposal,
        anchor: vote.anchor,
        decision: if vote.yes { Vote::Yes } else { Vote::No },
    }))
}

/// Read the verified native ballot at the work's selected parent. Older
/// isolated networks authenticate the quorum from its original block bodies.
pub fn read_native_qf1_work_vote(
    native: &dyn ConsensusApi,
    chain_id: &str,
    genesis: Hash64,
    work: &CertifiedQf1Work<'_>,
    accepted: Hash64,
) -> io::Result<PublishedAdmissionVote> {
    let epoch = stable_import_epoch(native)?;
    let (parent, model, disclosure) = work.registered_readout();
    let network = palw_network_domain_v2_for(chain_id.as_bytes(), Some(genesis)).as_bytes();
    let Some(vote) = native.palw_mad2_verified_ballot(parent, network, accepted).map_err(io::Error::other)? else {
        return read_witnessed_qf1_work_vote(native, chain_id, genesis, work, accepted);
    };
    let proposal = vote.proposal;
    if proposal.requested != ModelClass::Additional
        || proposal.origin != ModelClass::Additional
        || model.descriptor != proposal.descriptor
        || native.palw_additional_qf1_kernel_contract(parent, model, disclosure).map_err(io::Error::other)? != proposal.kernel_contract
    {
        return Err(invalid("retained MAD2 ballot differs from registered work"));
    }
    if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(PublishedAdmissionVote {
        parent,
        anchor: vote.anchor,
        accepted,
        proposal,
        decision: if vote.yes { Vote::Yes } else { Vote::No },
    })
}

fn read_witnessed_qf1_work_vote(
    native: &dyn ConsensusApi,
    chain_id: &str,
    genesis: Hash64,
    work: &CertifiedQf1Work<'_>,
    accepted: Hash64,
) -> io::Result<PublishedAdmissionVote> {
    use kaspa_consensus_core::palw_tb1::panel_reply_carrier::PANEL_REPLY_KEY_BYTES;
    let block = native.get_block(accepted).map_err(io::Error::other)?;
    let witness =
        mad2_quorum::Witness::decode(evidence(&block, mad2_quorum::TAG)?).ok_or_else(|| invalid("invalid MAD2 roster witness"))?;
    let keys = witness
        .keys
        .chunks_exact(PANEL_REPLY_KEY_BYTES)
        .map(|key| MLDSA87VerificationKey::new(key.try_into().expect("fixed ML-DSA-87 key")))
        .collect::<Vec<_>>();
    let roster = AdmissionRoster { chain_id, genesis, epoch: witness.epoch, keys: &keys, fault_budget: witness.f };
    read_assigned_qf1_work_vote(native, &roster, work, accepted)
}

/// Read a vote using the enrollment selected by the private genesis assignment.
/// The caller supplies public key preimages, not an authority block or marker.
pub fn read_assigned_qf1_work_vote(
    native: &dyn ConsensusApi,
    roster: &AdmissionRoster<'_>,
    work: &CertifiedQf1Work<'_>,
    accepted: Hash64,
) -> io::Result<PublishedAdmissionVote> {
    let (parent, _, _) = work.registered_readout();
    let authority =
        native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?.ok_or_else(|| invalid("no native MAD2 assignment"))?;
    let enrollment =
        AdmissionEnrollment { accepting_block: authority.block, authorized_marker: authority.marker, max_roster: roster.keys.len() };
    read_published_qf1_work_vote(native, roster, &enrollment, work, accepted)
}

pub fn read_published_qf1_work_vote(
    native: &dyn ConsensusApi,
    roster: &AdmissionRoster<'_>,
    enrollment: &AdmissionEnrollment,
    work: &CertifiedQf1Work<'_>,
    accepted: Hash64,
) -> io::Result<PublishedAdmissionVote> {
    let epoch = stable_import_epoch(native)?;
    let (parent, model, disclosure) = work.registered_readout();
    if native.get_sink() != parent {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if !native.is_chain_ancestor_of(accepted, parent).map_err(io::Error::other)? {
        return Err(invalid("MAD2 acceptance outside selected history"));
    }
    let block = native.get_block(accepted).map_err(io::Error::other)?;
    let assigned = block
        .transactions
        .iter()
        .any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(mad2_quorum::TAG));
    let quorum = if assigned {
        if native.palw_mad2_admission_authority(parent).map_err(io::Error::other)?.is_none() {
            return Err(invalid("witnessed quorum requires a native MAD2 authority"));
        }
        if block.transactions.iter().any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(QUORUM)) {
            return Err(invalid("mixed MAD2 quorum encodings"));
        }
        let witness =
            mad2_quorum::Witness::decode(evidence(&block, mad2_quorum::TAG)?).ok_or_else(|| invalid("invalid MAD2 roster witness"))?;
        if witness.epoch != roster.epoch
            || witness.f != roster.fault_budget
            || !witness.keys.iter().copied().eq(roster.keys.iter().flat_map(|key| key.as_slice().iter().copied()))
        {
            return Err(invalid("MAD2 witness differs from assigned keys"));
        }
        witness.quorum
    } else {
        evidence(&block, QUORUM)?
    };
    let (anchor, body) = quorum.split_first_chunk().ok_or_else(|| invalid("short MAD2 quorum anchor"))?;
    let anchor = Hash64::from_bytes(*anchor);
    let (decision, sigs) = body.split_first().ok_or_else(|| invalid("missing MAD2 decision"))?;
    let decision = match decision {
        0 => Vote::No,
        1 => Vote::Yes,
        _ => return Err(invalid("invalid MAD2 decision")),
    };
    if anchor == accepted || !native.is_chain_ancestor_of(anchor, accepted).map_err(io::Error::other)? {
        return Err(invalid("MAD2 proposal outside accepted history"));
    }
    let opening = native.get_block(anchor).map_err(io::Error::other)?;
    let proposal: Proposal = borsh::from_slice(evidence(&opening, PROPOSAL)?)?;
    let opened = OpenProposal::read_registered_qf1(native, roster, enrollment, &proposal, anchor, model, disclosure)?;
    let chunks = sigs.chunks_exact(ROW_BYTES);
    if !chunks.remainder().is_empty()
        || chunks.len() < roster.keys.len() - roster.fault_budget as usize
        || chunks.len() > roster.keys.len()
    {
        return Err(invalid("invalid MAD2 signature payload length"));
    }
    let signatures = chunks
        .map(|row| {
            let (slot, signature) = row.split_first_chunk().expect("fixed MAD2 row");
            (u32::from_be_bytes(*slot), MLDSA87Signature::new(signature.try_into().expect("fixed ML-DSA-87 signature")))
        })
        .collect::<Vec<_>>();
    let rows = signatures.iter().map(|(slot, signature)| AdmissionSignature { slot: *slot, signature }).collect::<Vec<_>>();
    opened.read_qf1_work_quorum(native, work, accepted, decision, &rows)?;
    if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(PublishedAdmissionVote { parent, anchor, accepted, proposal, decision })
}
