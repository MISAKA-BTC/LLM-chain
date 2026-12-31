//! Candidate-branch validation of the dual-signed allocations in an EXEC close.
use super::{
    exec_close_carrier::ExecCloseCarrier, exec_registration::ExecRegistrationProfile, freeze::Tb1MiningClosure,
    qualification::QualifiedExecPanel,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    config::params::Params,
    header::Header,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    palw_model_market_v1::moe2::settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    palw_state_proof_v1::state_root_of_pinned_header_v1,
    palw_state_v2::{Moe2ExecCloseV1, PalwBlockContextV2, PalwChainStateV2},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub const BALLOT_PROGRAM_TAG: &[u8; 8] = b"FOW1MP01";

/// One public program per signed descriptor in this close, shared across slots.
pub fn ballot_program_payload(
    descriptor: Hash64,
    layout: &crate::palw_tir_class_v1::PalwTirLayoutV1,
    metadata: &crate::palw_qf1::ReadoutMetadata,
) -> Result<Vec<u8>, &'static str> {
    let mut bytes = BALLOT_PROGRAM_TAG.to_vec();
    bytes.extend_from_slice(descriptor.as_byte_slice());
    super::qf1_work_carrier::write_program_disclosure(&mut bytes, layout, metadata)?;
    Ok(bytes)
}

fn exec_disclosure_count(config: &Params, daa: u64, profiles: impl Iterator<Item = ExecRegistrationProfile>) -> io::Result<usize> {
    let mut intent_count = 0;
    for profile in profiles {
        let allowed = match profile {
            ExecRegistrationProfile::RegisteredPaidHex64 { .. } => {
                super::mad2_admission::registration::registered_hex64_active(config, daa)
            }
            ExecRegistrationProfile::Qf1BallotIntent { .. } => config.private_mad2_exec_intent(),
            ExecRegistrationProfile::PrivatePaidQf1 { .. } => {
                config.private_mad2_exec_intent()
                    || (config.palw_current_protocol_active_at(daa) && config.palw_paid_qf1_active_at(daa))
            }
            _ => continue,
        };
        if !allowed {
            return Err(invalid("EXEC registration profile outside its activation rules"));
        }
        intent_count += 1;
    }
    Ok(intent_count)
}

fn ballot_programs(block: &Block, max_entries: usize) -> io::Result<BTreeMap<Hash64, &[u8]>> {
    use crate::{palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
    let mut programs = BTreeMap::new();
    for payload in block
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.strip_prefix(BALLOT_PROGRAM_TAG))
    {
        let (descriptor, wire) = payload.split_first_chunk().ok_or_else(|| invalid("short EXEC ballot disclosure"))?;
        if programs.len() >= max_entries
            || wire.len() > MAX_PROGRAM_DISCLOSURE_BYTES
            || programs.insert(Hash64::from_bytes(*descriptor), wire).is_some()
        {
            return Err(invalid("invalid EXEC ballot disclosure set"));
        }
    }
    Ok(programs)
}

#[derive(Clone, Copy)]
pub struct Moe2ExecCloseRules {
    pub chain: [u8; 64],
    pub private_from: u64,
    pub max_block_mass: u64,
}

impl Moe2ExecCloseRules {
    pub fn from_params(config: &Params) -> Option<Self> {
        Some(Self {
            chain: palw_network_domain_v2_for(config.net.to_string().as_bytes(), Some(config.genesis.hash)).as_bytes(),
            private_from: config
                .private_moe2_registration_from()
                .or_else(|| config.palw_full_protocol_v1_fence().map(|f| f.daa_score()))?,
            max_block_mass: config.max_block_mass,
        })
    }
}

/// Authenticated close of the allocation batch. This receipt creates no mining entitlement.
#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Moe2ExecCloseReceipt {
    pub(crate) block: Hash64,
    pub(crate) selected_parent: Hash64,
    pub preparation: Hash64,
    pub freeze_id: [u8; 64],
}

impl Moe2ExecCloseReceipt {
    pub fn selected_parent(&self) -> Hash64 {
        self.selected_parent
    }

    pub fn preparation_for(&self, close: Hash64) -> Option<Hash64> {
        (self.block == close).then_some(self.preparation)
    }
}

/// Fixed-size opening of the accepted EXEC freeze, together with its existing preparation and receipt.
#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ExecCloseRoots {
    pub(super) consumer_set: [u8; 64],
    pub(super) policy: [u8; 64],
}

pub struct VerifiedMoe2ExecClose {
    hex64_decisions: BTreeMap<Hash64, Hash64>,
    roots: ExecCloseRoots,
    close: Moe2ExecCloseV1,
    preparation: Hash64,
    mining_eligibility: Result<(), &'static str>,
    freeze_id: [u8; 64],
}

impl VerifiedMoe2ExecClose {
    pub fn receipt(&self) -> Moe2ExecCloseReceipt {
        Moe2ExecCloseReceipt {
            block: self.close.block,
            selected_parent: self.close.selected_parent,
            preparation: self.preparation,
            freeze_id: self.freeze_id,
        }
    }

    pub fn take_hex64_decisions(&mut self) -> BTreeMap<Hash64, Hash64> {
        std::mem::take(&mut self.hex64_decisions)
    }

    pub fn roots(&self) -> ExecCloseRoots {
        self.roots.clone()
    }

    pub fn quoted_slots(&self) -> &[Moe2ExecSlot] {
        &self.close.slots
    }

    pub fn block(&self) -> Hash64 {
        self.close.block
    }

    pub fn preparation(&self) -> Hash64 {
        self.preparation
    }

    pub fn freeze_id(&self) -> [u8; 64] {
        self.freeze_id
    }

    pub fn into_mining_reservation(self) -> io::Result<Moe2ExecCloseV1> {
        self.mining_eligibility.map_err(invalid)?;
        Ok(self.close)
    }
}

/// Validate the in-flight candidate's body with the selected parent already
/// resolved by the block owner. The callback checks the candidate coinbase
/// marker. Historical reads are confined to the branch before the close.
#[allow(clippy::too_many_arguments)]
pub fn verify_moe2_exec_close_candidate(
    native: &dyn ConsensusApi,
    config: &Params,
    point: &PalwBlockContextV2,
    block: &Block,
    selected_parent: Hash64,
    coinbase_commits_to: impl FnOnce(&Tb1MiningClosure, &[u8; 64]) -> io::Result<bool>,
    rounds: &QualifiedExecPanel,
    parent: &PalwChainStateV2,
    preparation_state: &PalwChainStateV2,
    max_records: usize,
    max_job_tokens: usize,
) -> io::Result<VerifiedMoe2ExecClose> {
    let rules = Moe2ExecCloseRules::from_params(config).ok_or_else(|| invalid("MOE2 private budget unavailable"))?;
    verify_exec_close_with_rules(
        native,
        config,
        rules,
        point,
        block,
        selected_parent,
        coinbase_commits_to,
        rounds,
        parent,
        preparation_state,
        max_records,
        max_job_tokens,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn verify_exec_close_with_rules(
    native: &dyn ConsensusApi,
    config: &Params,
    rules: Moe2ExecCloseRules,
    point: &PalwBlockContextV2,
    block: &Block,
    selected_parent: Hash64,
    coinbase_commits_to: impl FnOnce(&Tb1MiningClosure, &[u8; 64]) -> io::Result<bool>,
    rounds: &QualifiedExecPanel,
    parent: &PalwChainStateV2,
    preparation_state: &PalwChainStateV2,
    max_records: usize,
    max_job_tokens: usize,
) -> io::Result<VerifiedMoe2ExecClose> {
    let close = point.block;
    if block.hash() != close || (block.header.daa_score, block.header.blue_score) != (point.daa_score, point.blue_score) {
        return Err(invalid("MOE2 reservation differs from close position"));
    }
    let private_from = check_close_parent_with_rules(config, rules, &block.header, close, selected_parent, parent, rounds)?;
    let byte_cap = usize::try_from(rules.max_block_mass).map_err(|_| invalid("EXEC carrier budget overflow"))?;
    let evidence_error = |why| io::Error::new(io::ErrorKind::InvalidData, format!("invalid EXEC close carrier: {why:?}"));
    let carrier = ExecCloseCarrier::from_block(block, max_records, byte_cap).map_err(evidence_error)?;
    if !carrier.supports_contexts_at(config, point.daa_score) {
        return Err(invalid("EXEC context outside its activation rules"));
    }
    let closure = &carrier.closure;
    if carrier.qualified_rounds.as_bytes() != rounds.commitment()
        || closure.round.id() != rounds.exec().id()
        || closure.qual_root != rounds.exec_qual()
    {
        return Err(invalid("EXEC close carrier differs from its preparation"));
    }
    let freeze_id = closure.commitment(selected_parent);
    if !coinbase_commits_to(closure, &freeze_id)? {
        return Err(invalid("TB1 close block does not commit to the supplied closure"));
    }
    let preparation = native.get_header(carrier.preparation).map_err(io::Error::other)?;
    let prepared_epoch = parent.tb1_common_prepared_epoch(carrier.preparation)?;
    let selected = prepared_epoch.as_ref().is_some_and(|epoch| epoch.has_selected_joint());
    if preparation.hash != carrier.preparation
        || preparation.daa_score >= closure.round.release_from_daa
        || (!selected && !closure.round.registration_open_at(preparation.blue_score, preparation.daa_score))
        || !native.is_chain_ancestor_of(carrier.preparation, selected_parent).map_err(io::Error::other)?
        || !native
            .palw_coinbase_commits_to(closure.round.chain_id, carrier.preparation, &rounds.commitment())
            .map_err(io::Error::other)?
    {
        return Err(invalid("missing joint qualification before EXEC close"));
    }
    let preparation_parent = native.get_ghostdag_data(carrier.preparation).map_err(io::Error::other)?.selected_parent;
    let preparation_root = state_root_of_pinned_header_v1(&preparation, carrier.preparation).map_err(io::Error::other)?;
    if preparation_state.last_point().map(|p| p.block) != Some(preparation_parent)
        || !commits_to_state(config, preparation_state, preparation_root)
    {
        return Err(invalid("MOE2 preparation state differs from its committed parent"));
    }
    if let Some(epoch) = prepared_epoch.as_ref().filter(|_| selected) {
        super::common_role::handover::generation::edge_contract::anchor::paid_close::check(
            config,
            parent,
            native,
            epoch,
            carrier.preparation,
            selected_parent,
            point.blue_score,
            point.daa_score,
            None,
        )?;
    } else if !closure.round.accepts_exec_close_at(point.blue_score, point.daa_score) {
        return Err(invalid("EXEC close outside its original schedule"));
    }
    let rows = carrier
        .verify_records(selected_parent, freeze_id, |quote| {
            preparation_state.bond(&quote.funding_bond).map(|bond| bond.pubkey.as_slice())
        })
        .map_err(evidence_error)?;

    // Legacy EXEC has no authority to adopt a pre-funded native Job or bind
    // its independent V2 randomness. Its previously closed fast branch must
    // remain closed when the new native implementation becomes available.
    if rows.values().any(|row| row.fast_final.is_some()) {
        return Err(invalid("minimal Job requires the native FFEXE002 close"));
    }

    if rows.values().any(|row| row.ticket_qualified_panel) {
        // Local QF1 submissions can also enter the same indexed PANEL close.
        let competing = rows
            .values()
            .filter(|row| {
                matches!(
                    row.profile,
                    ExecRegistrationProfile::RegisteredPaidHex64 { .. }
                        | ExecRegistrationProfile::PrivatePaidQf1 { .. }
                        | ExecRegistrationProfile::Qf1Local { .. }
                )
            })
            .count();
        let policy = super::panel_policy::public_panel_policy(config, point.daa_score)?;
        super::panel_policy::check_registration_capacity(&policy, config.palw_tb1_panel_policy_at(point.daa_score), competing)?;
    }
    let mut slots = Vec::new();
    let mut shared_court_slots = std::collections::BTreeSet::new();
    let mut winner_slots = BTreeMap::new();
    let mut preceding_stock: Option<(u64, u64)> = None;
    let mut gc2_panel_reservations = BTreeMap::new();
    let mut winner_service_windows = BTreeMap::new();
    let mut winner_periodic_stages = BTreeMap::new();
    let mut winner_marker_calendars = BTreeMap::new();
    let mut mining_eligibility = Ok(());
    let intent_count = exec_disclosure_count(config, point.daa_score, rows.values().map(|row| row.profile))?;
    let programs = if intent_count > 0 { ballot_programs(block, intent_count)? } else { BTreeMap::new() };
    let mut checked_intents = BTreeSet::new();
    let mut hex64_decisions = BTreeMap::new();
    let mut checked_paid_models = BTreeMap::new();
    let original_capacity_id = prepared_epoch.as_ref().and_then(|epoch| epoch.capacity_policy);
    let recovered_schedule = if let Some(epoch) = prepared_epoch.as_ref() {
        let pinned = parent
            .tb1_prepared_mining_pair(carrier.preparation, selected_parent)?
            .ok_or_else(|| invalid("missing common PREPARED roots"))?;
        if !config.palw_tb1_common_roles_active_at(preparation.daa_score)
            || pinned.commitment() != rounds.commitment()
            || epoch.plan.rounds[0].freeze_policy.as_bytes() != closure.policy_root
        {
            return Err(invalid("common EXEC close differs from its reserved PREPARED pair or freeze policy"));
        }
        if !selected {
            super::common_role::handover::generation::receipt::check_paid(config, parent, epoch, point.blue_score, point.daa_score)?;
        }
        true
    } else if config.palw_t12_initial_recovery_active_at(preparation.daa_score) {
        let before = preparation_state.tb1_initial_recovery()?;
        let after = parent.tb1_initial_recovery()?;
        let names_successor = before.iter().chain(after.iter()).any(|receipt| {
            [rounds.exec(), rounds.panel()].iter().any(|round| round.schedule_id == receipt.statement.successor.as_bytes())
        });
        if names_successor {
            let (Some(at_preparation), Some(at_close)) = (before, after) else {
                return Err(invalid("missing successor receipt at preparation or EXEC close"));
            };
            if at_preparation.block != at_close.block
                || !at_preparation.matches_paid_rounds(rounds, &closure.policy_root)
                || !at_close.matches_paid_rounds(rounds, &closure.policy_root)
            {
                return Err(invalid("EXEC/PANEL round pair differs from the authorized successor"));
            }
            if !parent.tb1_qualified_at_preparation(&at_close, carrier.preparation, preparation_state, rounds)? {
                return Err(invalid("successor EXEC preparation lacks both selected Ready cuts"));
            }
        }
        names_successor
    } else {
        false
    };
    let winner_only = config.palw_ticket_qualified_panel_active_at(point.daa_score);
    let close_bytes = winner_only.then(|| super::winner_clock::source_body_size(block)).flatten();
    for (slot, row) in rows {
        let post_final_policy = config.palw_post_final_policy_at(point.daa_score);
        let expected_award = post_final_policy
            .and_then(|policy| policy.deferred_award)
            .filter(|policy| {
                policy.from_daa <= point.daa_score && matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })
            })
            .map(|policy| {
                let court = row.court_policy.ok_or_else(|| invalid("deferred award requires a signed Court clock"))?;
                let post_final = row.post_final.ok_or_else(|| invalid("deferred award requires signed post-Final terms"))?;
                let deadline = row.quote.ok_or_else(|| invalid("deferred award requires funded quote"))?.deadline;
                policy.signed_terms(config, point.daa_score, court, post_final, deadline, original_capacity_id).map_err(invalid)
            })
            .transpose()?;
        if !row.accepts_mining_policy(winner_only, post_final_policy, expected_award) {
            return Err(invalid("signed paid mining policy differs from its registration boundary"));
        }
        if row.policy.as_bytes() != closure.policy_root
            || !(row.open_daa..row.deadline_exclusive_daa).contains(&point.daa_score)
            || rounds.panel().release_from_daa >= row.deadline_exclusive_daa
            || row.job_tokens as usize > max_job_tokens
            || !native.is_chain_ancestor_of(carrier.preparation, row.registration_anchor).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(row.registration_anchor, selected_parent).map_err(io::Error::other)?
        {
            return Err(invalid("EXEC input outside its registration history or policy"));
        }
        if let Some(terms) = row.gc2_terms {
            let profile = config
                .isolated_gc2_profile_at(point.daa_score)
                .ok_or_else(|| invalid("GC2 EXEC requires the independently installed active profile"))?;
            terms
                .check_new_registration(profile, &row, point.daa_score)
                .map_err(|_| invalid("GC2 EXEC differs from its signed profile or reservation activation"))?;
            if !matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })
                || !row.ticket_qualified_panel
                || row.court_policy.is_none()
                || row.quote.is_none()
            {
                return Err(invalid("GC2 EXEC requires a funded registered decoder and winner Court contract"));
            }
        }
        let Some(quote) = row.quote else { continue };
        let frozen_offer = if let Some(cycle) = row.fast_final {
            let offer =
                parent.fast_cycle_offer_for_terms(&cycle)?.ok_or_else(|| invalid("paid EXEC lacks its accepted frozen Job offer"))?;
            let before = preparation_state
                .fast_cycle_offer(offer.id())?
                .ok_or_else(|| invalid("paid EXEC Job was not accepted before preparation"))?;
            if before != offer || !matches!(offer.phase, crate::palw_state_v2::fast_jobs::JobPhaseV1::Queued) {
                return Err(invalid("paid EXEC changes its prior reserved Job offer"));
            }
            let lease =
                parent.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("paid EXEC frozen Job has no original lease"))?;
            offer.offer.validate(&lease.profile)?;
            offer.offer.job.check_registration(&row, config, point.daa_score)?;
            let economics = if offer.offer.job.economics.is_some() {
                Some(
                    *parent
                        .verify_retained_fast_job_economics(
                            &offer.offer.job,
                            offer.offer.source_anchor,
                            offer.accepted,
                            &lease.profile,
                        )?
                        .terms(),
                )
            } else {
                None
            };
            Some((offer, economics))
        } else {
            None
        };
        if let Some(terms) = row.post_final {
            let (_, ask) =
                quote.budget_ask_at(config, parent, point.daa_score).map_err(|_| invalid("post-Final funding unavailable"))?;
            if point.daa_score > terms.last_final_daa
                || rounds.panel().release_from_daa > terms.last_final_daa
                || ask.liability_sompi < u128::from(terms.miner_liability_sompi)
            {
                return Err(invalid("post-Final registration lacks a timely PANEL or funded Miner liability"));
            }
        }
        if row.ticket_qualified_panel {
            let is_p2 = row.gc2_terms.is_some();
            let opening_daa = if is_p2 && config.isolated_court_schedule_active_at(point.daa_score) {
                // Its ancestry has already been established. Bind the signed opening DAA
                // to this actual selected header before using it to choose contract terms.
                let header = native.get_header(row.registration_anchor).map_err(io::Error::other)?;
                if (config.isolated_court_schedule_active_at(header.daa_score)
                    || config.isolated_court_schedule_active_at(row.open_daa))
                    && row.open_daa != header.daa_score
                {
                    return Err(invalid("P2 signed opening DAA differs from its selected anchor"));
                }
                header.daa_score
            } else {
                row.open_daa
            };
            if is_p2 {
                if let Some(capacity) = config.isolated_gc2_profile().and_then(|p| p.capacity_at(opening_daa)) {
                    let round = rounds.exec();
                    if round.role_epoch <= capacity.rules.predecessor_generation
                        || (round.role_epoch == capacity.rules.predecessor_generation + 1
                            && round.schedule_id != capacity.rules.first_assignment.as_bytes())
                        || parent.gc2_capacity()? != Some(capacity)
                        || !native.palw_gc2_checked_ancestor_v1(capacity.adoption_anchor.block, row.registration_anchor)?
                    {
                        return Err(invalid("new Court capacity requires its adopted successor and authenticated opening"));
                    }
                }
            }
            if is_p2 && crate::palw_gc2::shared_court_schedule::selected(config, opening_daa) {
                if !crate::palw_gc2::shared_court_schedule::on_held_history(config, native, row.registration_anchor)? {
                    return Err(invalid("shared Court signed Original is outside adopted R11 history"));
                }
                shared_court_slots.insert(slot);
            }
            let terms = super::winner_clock::registration_terms_for_opening(
                config,
                point.daa_score,
                opening_daa,
                is_p2,
                row.deadline_exclusive_daa,
                quote.deadline,
            )
            .map_err(invalid)?;
            if row.split_filing_policy != config.palw_split_filing_policy_at(point.daa_score)
                || row.local_evidence_policy != config.palw_local_evidence_policy_at(point.daa_score)
                || row.court_policy != terms
                || terms.is_some_and(|policy| close_bytes.is_none_or(|size| size > policy.source_body_bytes))
            {
                return Err(invalid("winner contract differs from adopted Court terms or source body capacity"));
            }
        }
        let cut = config.palw_current_protocol_cut();
        if config.palw_current_protocol_active_at(point.daa_score)
            && (!parent.model_mining_authorized_at_cut(row.class_id, point.daa_score, cut)
                || !preparation_state.model_mining_authorized_at_cut(row.class_id, preparation.daa_score, cut))
        {
            return Err(invalid("EXEC registration lacks current model authorization"));
        }
        if !(quote.valid_from..=quote.deadline).contains(&point.daa_score) {
            return Err(invalid("MOE2 quote outside original window at EXEC close"));
        }
        // A resident Job reserves its quote before fresh VSS preparation.
        // Its authenticated frozen offer remains the quote's source; legacy
        // registrations continue to bind directly to the preparation parent.
        let quote_source = frozen_offer.as_ref().map_or(preparation_parent, |(offer, _)| offer.offer.source_anchor);
        check_quote_window(&quote, quote_source, preparation.daa_score)?;
        let class = preparation_state.class(&quote.model).ok_or_else(|| invalid("missing MOE2 registered class"))?;
        check_registered_quote(&quote, class.artifact_root, class.registered_daa)?;
        if let ExecRegistrationProfile::Qf1BallotIntent { accepted, descriptor, .. } = row.profile
            && checked_intents.insert((accepted, descriptor, row.class_id, row.model_root, row.tokenizer, row.max_leaves))
        {
            let program = programs.get(&descriptor).ok_or_else(|| invalid("missing EXEC ballot program"))?;
            let model = crate::palw_qf1::readout_court::ReadoutRegistration::from_exec(&row).map_err(invalid)?;
            let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &config.palw_consensus_mode else {
                return Err(invalid("EXEC mining intent requires native model rules"));
            };
            for (branch, daa) in [(preparation_state, preparation.daa_score), (parent, point.daa_score)] {
                if crate::palw_model_pause_v1::blocks_new_effect(branch, &bundle.state, model.class, daa) {
                    return Err(invalid("EXEC mining intent targets a burn-paused additional model"));
                }
                let latest = model.latest_additional_ballot_at(branch, config, program, daa).map_err(invalid)?;
                if !latest.is_some_and(|(head, vote)| head == accepted && vote.yes) {
                    return Err(invalid("EXEC mining intent requires the signed current YES at preparation and close"));
                }
            }
        }
        slots.push(Moe2ExecSlot { registration: row.key, slot, close, close_daa: point.daa_score, quote });
        // A close reserves the full authenticated batch. Every quoted slot must
        // independently authorize mining under its signed execution profile.
        let eligibility = match row.profile {
            ExecRegistrationProfile::PrivatePaidQf1 { accepted, descriptor, .. }
            | ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } => {
                use crate::palw_qf1::{private_paid, readout_court::ReadoutRegistration};
                use crate::palw_tb1::mad2_admission::registration::active_kernel;
                let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &config.palw_consensus_mode else {
                    return Err(invalid("private paid execution requires the native Court"));
                };
                let hex64 = matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. });
                if hex64 && !recovered_schedule {
                    return Err(invalid("registered HEX64 requires the authorized successor schedule"));
                }
                if !recovered_schedule
                    && (row.class_id.to_string() != private_paid::CLASS
                        || row.model_root.to_string() != private_paid::INVENTORY
                        || descriptor.to_string() != private_paid::DESCRIPTOR
                        || row.tokenizer.to_string() != private_paid::TOKENIZER)
                {
                    return Err(invalid("legacy EXEC registration differs from its fixed instance"));
                }
                let frozen_economics = frozen_offer.as_ref().and_then(|(_, economics)| *economics);
                let (snapshot, target) = if let Some(economics) = frozen_economics {
                    // This trial retains its pre-EXEC target across retargets.
                    // A caller-supplied accounting hash cannot replace the
                    // native frozen offer, original BFT decision or snapshot.
                    (economics.target_snapshot, economics.target33())
                } else {
                    config
                        .palw_paid_registration_target(point.daa_score)
                        .ok_or_else(|| invalid("no adopted target for paid EXEC registration"))?
                };
                if row.max_leaves > bundle.court.max_step_leaf_count()
                    || row.target != target
                    || (row.ticket_qualified_panel && row.difficulty != snapshot)
                    || quote.plan != crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms
                    || quote.limits.max_reward == 0
                    || quote.deadline < row.deadline_exclusive_daa
                {
                    return Err(invalid("paid EXEC resource bound, difficulty snapshot or funding window differs"));
                }
                // Share validation only across identical signed model openings.
                let terms = (
                    (
                        accepted,
                        descriptor,
                        row.class_id,
                        row.model_root,
                        row.tokenizer,
                        row.max_leaves,
                        hex64,
                        row.vocab,
                        row.max_positions,
                        row.job_tokens,
                        row.decode_tokens,
                        row.ticket_qualified_panel,
                    ),
                    row.gc2_terms.map(|_| row.key),
                );
                let material = if let Some(verified) = checked_paid_models.get(&terms) {
                    *verified
                } else {
                    let mut material = None;
                    let program = programs.get(&descriptor).ok_or_else(|| invalid("missing paid QF1 checker disclosure"))?;
                    let model = ReadoutRegistration::from_exec(&row).map_err(invalid)?;
                    for (state, daa) in [(preparation_state, preparation.daa_score), (parent, point.daa_score)] {
                        let (decision_block, decision) = state
                            .effective_admission_receipt_at_cut(row.class_id, daa, cut)
                            .ok_or_else(|| invalid("missing effective signed common vote"))?;
                        if crate::palw_model_pause_v1::blocks_new_effect(state, &bundle.state, row.class_id, daa)
                            || !decision.yes
                            || decision_block != accepted
                            || !state.model_mining_authorized_at_cut(row.class_id, daa, config.palw_current_protocol_cut())
                            || state.moe3_market(row.class_id).is_none()
                            || decision.proposal.model != row.class_id
                            || decision.proposal.descriptor != descriptor
                            || decision.proposal.artifact_root != row.model_root
                            || active_kernel(config, daa) != Some(decision.proposal.kernel_contract)
                        {
                            return Err(invalid("paid QF1 requires the active registered common YES and its checker"));
                        }
                        if recovered_schedule && (decision.proposal.readout.final_norm == u16::MAX) != hex64 {
                            return Err(invalid("paid EXEC context codec differs from the registered checker"));
                        }
                        if hex64 {
                            let class = state.tir_class_v1(&model.class).ok_or_else(|| invalid("missing HEX64 class"))?;
                            // GC2 recomputes signed runtime terms from the real program and
                            // layout. Admit all cloning/decoder scratch before either open.
                            let gc2_disclosure = if row.gc2_terms.is_some() {
                                Some(
                                    crate::palw_tb1::mad2_admission::registration::split_hex64_program(program)
                                        .ok_or_else(|| invalid("GC2 registered decoder disclosure is malformed"))?,
                                )
                            } else {
                                None
                            };
                            let mut gc2_workspace = if let Some((layout, _, _)) = gc2_disclosure {
                                crate::palw_gc2::runtime::reserve_input_workspace(&class.program, layout, row.job_tokens)
                                    .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?
                            } else {
                                None
                            };
                            let registered = crate::palw_tb1::mad2_admission::registration::open_registered_hex64(
                                &decision.proposal,
                                state,
                                program,
                                config,
                                daa,
                            )
                            .ok_or_else(|| invalid("missing paid HEX64 disclosure"))?;
                            let runtime = if let Some((layout, base, frame)) = gc2_disclosure {
                                use crate::palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1};
                                let profile =
                                    config.isolated_gc2_profile().ok_or_else(|| invalid("GC2 runtime profile is unavailable"))?;
                                let fence = config
                                    .palw_tir_v1_fence()
                                    .filter(|f| f.activation.is_active(daa))
                                    .ok_or_else(|| invalid("GC2 registered TIR rules are inactive"))?;
                                if class.prim_set_id != fence.prim_set_id || class.check_program_v1().is_err() {
                                    return Err(invalid("GC2 class program differs from the active registered primitive set"));
                                }
                                let opened_class = PalwTirClassV1 {
                                    version: PALW_TIR_CLASS_VERSION_V1,
                                    program: class.program.as_ref().clone(),
                                    layout: borsh::from_slice(layout)
                                        .map_err(|_| invalid("GC2 registered layout opening is malformed"))?,
                                    tokenizer_id: class.tokenizer_id,
                                };
                                if opened_class.layout_digest() != class.layout_digest {
                                    return Err(invalid("GC2 registered layout opening differs from its native class record"));
                                }
                                let runtime = crate::palw_gc2::runtime::Runtime::from_verified_registration(
                                    profile,
                                    &row,
                                    &opened_class,
                                    base,
                                    frame,
                                )
                                .map_err(|_| {
                                    invalid("GC2 signed numerical/runtime/input terms differ from the actual registered program")
                                })?;
                                if let Some(owner) = &mut gc2_workspace {
                                    owner.materialized_v1();
                                }
                                Some(runtime)
                            } else {
                                None
                            };
                            let decoder = runtime.as_ref().map_or(&registered, |runtime| runtime.decoder());
                            if model.tokenizer != class.tokenizer_id
                                || row.max_leaves < decoder.required_trace_capacity(row.job_tokens, row.ticket_qualified_panel)
                                || !decoder.accepts_exec(row.vocab, row.max_positions, row.job_tokens, row.decode_tokens)
                            {
                                return Err(invalid("paid HEX64 disclosure differs from active registered decision"));
                            }
                            if row.ticket_qualified_panel {
                                let class = state.tir_class_v1(&row.class_id).ok_or_else(|| invalid("missing winner TIR program"))?;
                                material = Some(
                                    super::winner_capacity::check_registered_winner(
                                        config,
                                        decoder,
                                        row.job_tokens,
                                        program,
                                        &class.program,
                                        row.court_policy,
                                        row.local_evidence_policy,
                                        row.split_filing_policy,
                                    )
                                    .map_err(invalid)?,
                                );
                            }
                            hex64_decisions.insert(accepted, descriptor);
                            continue;
                        }
                        let record = state.tir_class_v1(&model.class).ok_or_else(|| invalid("missing registered QF1 program"))?;
                        let (_, _, tail) = model.open_program(record, program).map_err(invalid)?;
                        if !tail.is_empty() {
                            return Err(invalid("trailing paid QF1 checker disclosure"));
                        }
                    }
                    checked_paid_models.insert(terms, material);
                    material
                };
                if let Some((mut bytes, direct)) = material {
                    if let Some(policy) = row.court_policy {
                        let window = policy
                            .hard_deadline_window(point.daa_score, row.deadline_exclusive_daa, quote.deadline)
                            .ok_or_else(|| invalid("winner Court service window exceeds the signed horizons"))?;
                        if row.gc2_terms.is_some() {
                            super::winner_capacity::check_supplier_original_mass_gc2(
                                config,
                                row.context_bytes,
                                row.job_tokens,
                                point.daa_score,
                            )
                            .map_err(invalid)?;
                        } else {
                            super::winner_capacity::check_supplier_original_mass(config, row.context_bytes, point.daa_score)
                                .map_err(invalid)?;
                        }
                        let mut demand = if row.gc2_terms.is_some() {
                            super::winner_capacity::winner_service_rate_gc2(
                                config,
                                row.context_bytes,
                                row.job_tokens,
                                row.max_leaves,
                                policy,
                                direct,
                                row.split_filing_policy,
                            )
                        } else {
                            super::winner_capacity::winner_service_rate(
                                config,
                                row.context_bytes,
                                row.job_tokens,
                                row.max_leaves,
                                policy,
                                direct,
                                row.split_filing_policy,
                            )
                        }
                        .map_err(invalid)?;
                        if row.deferred_award.is_some()
                            && config
                                .palw_tb1_stage_capacity_policy()
                                .is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id)
                        {
                            demand.include_shared_worker_groups(config, row.context_bytes, row.job_tokens).map_err(invalid)?;
                        }
                        if row.gc2_terms.is_some() {
                            let quote_slot = slots.last().ok_or_else(|| invalid("missing signed P2 EXEC slot"))?;
                            let program = programs.get(&descriptor).ok_or_else(|| invalid("missing P2 registered program"))?;
                            if let Some(booking) = crate::palw_state_v2::gc2_panel_v2::prepare_exec_reservation_v2(
                                config,
                                parent,
                                point,
                                quote_slot,
                                &row,
                                program,
                                rounds.exec(),
                                bytes,
                                demand,
                                window.0,
                                window.1,
                            )? {
                                bytes = booking.material_bytes();
                                demand = booking.service();
                                gc2_panel_reservations.insert(slot, booking);
                            }
                        }
                        winner_service_windows.insert(slot, (window.0, window.1, demand));
                        if row.deferred_award.is_some() {
                            let shared = config
                                .palw_post_final_policy_at(point.daa_score)
                                .and_then(|p| p.deferred_award)
                                .filter(|p| p.from_daa <= point.daa_score)
                                .ok_or_else(|| invalid("shared Court calendar is inactive"))?;
                            if config
                                .palw_tb1_stage_capacity_policy()
                                .is_some_and(|p| p.original_window && Some(p.id()) == original_capacity_id)
                            {
                                let stages = super::winner_capacity::PeriodicCourtStages::from_signed(
                                    policy,
                                    row.local_evidence_policy.ok_or_else(|| invalid("missing local Court bounds"))?,
                                    row.split_filing_policy.ok_or_else(|| invalid("missing split Court bounds"))?,
                                    row.post_final.ok_or_else(|| invalid("missing post-Final Court terms"))?,
                                )
                                .map_err(invalid)?;
                                winner_periodic_stages.insert(slot, stages);
                            }
                            winner_marker_calendars.insert(slot, shared.marker_calendar(config, policy).map_err(invalid)?);
                        }
                    } else {
                        if row.gc2_terms.is_some() {
                            super::winner_capacity::winner_contract_stage_masses_gc2(
                                config,
                                row.context_bytes,
                                row.job_tokens,
                                row.max_leaves,
                                false,
                            )
                        } else {
                            super::winner_capacity::winner_contract_stage_masses(
                                config,
                                row.context_bytes,
                                row.job_tokens,
                                row.max_leaves,
                                false,
                            )
                        }
                        .map_err(invalid)?;
                    }
                    if row.gc2_terms.is_some()
                        && config.isolated_gc2_profile_at(point.daa_score).is_some_and(|p| p.manifest().version == 2)
                        && !gc2_panel_reservations.contains_key(&slot)
                    {
                        return Err(invalid("P2 original lacks protected pre-EXEC stock and service"));
                    }
                    let bytes = if gc2_panel_reservations.contains_key(&slot) {
                        bytes
                    } else {
                        crate::palw_gc2::registration::with_fault_stock(bytes, row.gc2_terms).map_err(invalid)?
                    };
                    // A pending old opening can survive the fork, but its batch may
                    // only use the stock authorized by its own signed resource terms.
                    if config.isolated_court_schedule_active_at(point.daa_score)
                        && let Some(clock) = row.court_policy
                        && Some(clock) == config.palw_winner_court_clock
                    {
                        let (subtotal, _) = preceding_stock.unwrap_or((0, clock.network_stock_bytes));
                        preceding_stock = Some((
                            subtotal.checked_add(bytes).ok_or_else(|| invalid("pre-fence Court stock overflows"))?,
                            clock.network_stock_bytes,
                        ));
                    }
                    winner_slots.insert(slot, bytes);
                }
                Ok(())
            }
            ExecRegistrationProfile::Qf1Local { .. } => Err("local QF1 inference cannot reserve a mining reward"),
            ExecRegistrationProfile::Qf1BallotIntent { .. } => Err("QF1 mining intent remains on REVIEW_HOLD"),
            ExecRegistrationProfile::TirByte3 => Err("TIR input has no admitted FOW1 mining profile"),
        };
        mining_eligibility = mining_eligibility.and(eligibility);
    }
    // Older evaluation closes may retain their receipt without funding. A batch
    // promising winner intake must book all its mining slots before EXEC release.
    if !winner_slots.is_empty() {
        mining_eligibility.map_err(invalid)?;
    }
    let planned_court_close_bound = if winner_periodic_stages.is_empty() {
        None
    } else {
        config.palw_prospective_court_close_bound(parent, point.blue_score, point.daa_score)?
    };
    Ok(VerifiedMoe2ExecClose {
        hex64_decisions,
        roots: ExecCloseRoots { consumer_set: closure.consumer_set_root, policy: closure.policy_root },
        preparation: carrier.preparation,
        close: Moe2ExecCloseV1 {
            selected_parent,
            parent_state_root: parent.state_root(),
            block: close,
            blue_score: point.blue_score,
            daa_score: point.daa_score,
            private_from,
            timed_winner_contracts: config.palw_winner_court_clock.is_some_and(|policy| point.daa_score >= policy.from_daa),
            gc2_panel_reservations,
            shared_court_slots,
            winner_service_windows,
            winner_marker_calendars,
            winner_periodic_stages,
            planned_court_close_bound,
            winner_slots,
            preceding_stock,
            slots,
        },
        mining_eligibility,
        freeze_id,
    })
}

// Use the form selected at the committed state's own DAA, including across a
// fence between preparation and close. A missing required leaf cannot open a header.
fn commits_to_state(config: &Params, state: &PalwChainStateV2, root: Hash64) -> bool {
    PalwCommittedOpeningV2::of(state, config).is_some_and(|opening| opening.committed_root() == root)
}

pub fn check_close_parent(
    config: &Params,
    header: &Header,
    close: Hash64,
    selected_parent: Hash64,
    state: &PalwChainStateV2,
    rounds: &QualifiedExecPanel,
) -> io::Result<u64> {
    let rules = Moe2ExecCloseRules::from_params(config).ok_or_else(|| invalid("MOE2 private budget unavailable"))?;
    check_close_parent_with_rules(config, rules, header, close, selected_parent, state, rounds)
}

fn check_close_parent_with_rules(
    config: &Params,
    rules: Moe2ExecCloseRules,
    header: &Header,
    close: Hash64,
    selected_parent: Hash64,
    state: &PalwChainStateV2,
    rounds: &QualifiedExecPanel,
) -> io::Result<u64> {
    if rules.chain != rounds.exec().chain_id
        || header.daa_score < rules.private_from
        || state.last_point().map(|p| p.block) != Some(selected_parent)
        || !commits_to_state(config, state, state_root_of_pinned_header_v1(header, close).map_err(io::Error::other)?)
    {
        return Err(invalid("MOE2 capacity requires the original network and close parent state"));
    }
    Ok(rules.private_from)
}

pub fn check_quote_window(quote: &Moe2PreDrawQuote, parent: Hash64, daa: u64) -> io::Result<()> {
    if parent != quote.quote_anchor {
        return Err(invalid("MOE2 quote differs from signed slot or preparation parent"));
    }
    if !(quote.valid_from..=quote.deadline).contains(&daa) {
        return Err(invalid("MOE2 quote outside original window at preparation"));
    }
    Ok(())
}

pub fn check_registered_quote(quote: &Moe2PreDrawQuote, artifact: Hash64, registered_daa: u64) -> io::Result<()> {
    if artifact != quote.artifact_root || quote.valid_from < registered_daa {
        return Err(invalid("MOE2 quote differs from registered model at preparation"));
    }
    Ok(())
}

#[cfg(test)]
mod disclosure_tests {
    use super::*;
    use crate::config::params::{ForkActivation, palw_t12_shipped_params};

    #[test]
    fn registered_disclosure_requires_both_public_activation_boundaries() {
        let mut params = palw_t12_shipped_params();
        let cut = params.palw_full_protocol_v1_fence().unwrap().daa_score() + 10_000;
        let h = Hash64::from_bytes([7; 64]);
        let profile = ExecRegistrationProfile::RegisteredPaidHex64 { accepted: h, descriptor: h, source: h };
        params.palw_t12_initial_recovery_v1 = Some(ForkActivation::new(cut));
        params.palw_current_protocol_v1 = None;
        assert!(exec_disclosure_count(&params, cut, [profile].into_iter()).is_err());
        params.palw_current_protocol_v1 = Some(ForkActivation::new(cut + 1));
        assert!(exec_disclosure_count(&params, cut, [profile].into_iter()).is_err());
        assert_eq!(exec_disclosure_count(&params, cut + 1, [profile].into_iter()).unwrap(), 1);
        params.palw_t12_initial_recovery_v1 = None;
        assert!(exec_disclosure_count(&params, cut + 1, [profile].into_iter()).is_err());
    }

    #[test]
    fn public_paid_disclosure_respects_cut_and_excludes_ballot_intent() {
        let mut params = palw_t12_shipped_params();
        let cut = params.palw_full_protocol_v1_fence().unwrap().daa_score() + 10_000;
        let h = Hash64::from_bytes([7; 64]);
        let paid = ExecRegistrationProfile::PrivatePaidQf1 { accepted: h, descriptor: h, source: h };
        let intent = ExecRegistrationProfile::Qf1BallotIntent { accepted: h, descriptor: h, source: h };
        assert!(exec_disclosure_count(&params, cut, [paid].into_iter()).is_err());
        params.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
        assert!(exec_disclosure_count(&params, cut - 1, [paid].into_iter()).is_err());
        assert_eq!(exec_disclosure_count(&params, cut, [paid, paid].into_iter()).unwrap(), 2);
        assert!(exec_disclosure_count(&params, cut, [paid, intent].into_iter()).is_err());
    }
}
