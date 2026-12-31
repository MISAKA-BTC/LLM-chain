//! Native common Panel operator registrations and immutable control-link history.
use super::{
    PalwBlockContextV2, PalwBondKeyV2, PalwBondStatusV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error,
    TransitionBuilder, palw_bond_headroom_v1, palw_bond_may_judge_class_v2,
};
use crate::{
    Hash64,
    config::params::Params,
    palw_fast_final600::FastFinalProfileV1,
    palw_minimal_review_v1::{
        MinimalCandidateV1, MinimalReviewPolicyV1, digest, invalid,
        operator::{self, MinimalOperatorRegistrationV1},
    },
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};
mod relations;

pub const PREFIX: &[u8] = b"MinimalOperator/v2/";
const REGISTRATION: &[u8] = b"MinimalOperator/v2/registration/";
const HEAD: &[u8] = b"MinimalOperator/v2/head/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid native minimal-review operator registration");
fn common_role_fee_caps(policy: &MinimalReviewPolicyV1) -> [u64; 2] {
    std::array::from_fn(|role| policy.role_fee_cap_sompi[role].max(policy.replacement_fee_cap_sompi[role]))
}
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn head_key(bond: PalwBondKeyV2) -> Vec<u8> {
    [HEAD, &borsh::to_vec(&bond).expect("fixed native Bond key")].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct NativeOperatorRegistrationV1 {
    pub accepted: PalwBlockContextV2,
    pub source: PalwBlockContextV2,
    pub profile: FastFinalProfileV1,
    pub body: MinimalOperatorRegistrationV1,
    pub bond_key: [u8; 2592],
    pub payout_payload: Hash64,
    pub payload: Vec<u8>,
}
impl NativeOperatorRegistrationV1 {
    pub fn id(&self) -> Hash64 {
        self.body.id()
    }
    fn validate(&self) -> io::Result<()> {
        self.profile.validate().map_err(invalid)?;
        self.body.validate()?;
        let policy = self.profile.review.ok_or_else(|| invalid("operator registration has no adopted review policy"))?;
        if self.body.profile != self.profile.id()
            || self.body.network != self.profile.network
            || self.body.review_policy != policy.id()
            || self.body.source_parent != self.source.block
            || self.body.effective_from_daa < self.source.daa_score
            || self.body.effective_from_daa > self.accepted.daa_score
            || self.accepted.daa_score < self.source.daa_score
            || self.accepted.blue_score <= self.source.blue_score
            || self.accepted.block == Hash64::default()
            || self.accepted.block == self.source.block
            || !self.profile.active_at(self.accepted.daa_score)
            || self.body.liability_sompi != policy.role_liability_sompi
            || self.body.fee_cap_sompi != common_role_fee_caps(&policy)
            || self.bond_key == [0; 2592]
            || self.payout_payload == Hash64::default()
            || operator::decode(&self.payload)? != self.body
        {
            return Err(invalid("operator registration differs from its original native profile or parent"));
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct VerifiedOperatorRegistrationV1 {
    row: NativeOperatorRegistrationV1,
}
impl VerifiedOperatorRegistrationV1 {
    pub fn registration(&self) -> &MinimalOperatorRegistrationV1 {
        &self.row.body
    }
}

fn history(state: &PalwChainStateV2, limit: Option<u32>) -> io::Result<Vec<NativeOperatorRegistrationV1>> {
    let Some(route) = &state.kernel_route else {
        return Ok(Vec::new());
    };
    let mut rows = Vec::new();
    for ((table, k), raw) in route.aux.range((TABLE, REGISTRATION.to_vec())..) {
        if *table != TABLE || !k.starts_with(REGISTRATION) {
            break;
        }
        if limit.is_some_and(|n| rows.len() >= n as usize) {
            return Err(invalid("operator registration history exceeds adopted bound"));
        }
        let row: NativeOperatorRegistrationV1 = borsh::from_slice(raw)?;
        row.validate()?;
        if *k != key(REGISTRATION, row.id()) {
            return Err(invalid("operator registration key mismatch"));
        }
        rows.push(row);
    }
    Ok(rows)
}
fn check_native_body(state: &PalwChainStateV2, body: &MinimalOperatorRegistrationV1, bond_key: &[u8; 2592]) -> io::Result<()> {
    let bond = state.bond(&body.bond).ok_or_else(|| invalid("operator registration lacks native Bond"))?;
    if bond.operator_id != body.operator_id
        || bond.pubkey.as_slice() != bond_key.as_slice()
        || body.active && !matches!(bond.status, PalwBondStatusV2::Active)
    {
        return Err(invalid("operator本人 or Bond authority differs from existing native ownership"));
    }
    for ability in &body.abilities {
        let class = state.tir_class_v1(&ability.model).ok_or_else(|| invalid("operator capability model is absent"))?;
        class.check_program_v1().map_err(invalid)?;
        let rule = digest(
            b"MISAKA/PALW/GC2/numerical-rule/v1",
            &(crate::palw_tir_class_v1::PALW_TIR_CLASS_VERSION_V1, class.graph_ir_root, class.layout_digest),
        );
        if !palw_bond_may_judge_class_v2(bond, &ability.model) || ability.execution_rule != rule {
            return Err(invalid("operator capability differs from native class or execution rule"));
        }
    }
    Ok(())
}
fn check_successor(state: &PalwChainStateV2, body: &MinimalOperatorRegistrationV1, policy: &MinimalReviewPolicyV1) -> io::Result<()> {
    let rows = history(state, Some(policy.max_operator_registrations))?;
    let operators: BTreeSet<_> = rows.iter().map(|r| r.body.operator_id).chain(std::iter::once(body.operator_id)).collect();
    if rows.len() >= policy.max_operator_registrations as usize || operators.len() > policy.max_registered_operators as usize {
        return Err(invalid("operator registry reached its explicit participant or history stock bound"));
    }
    let prior = state.minimal_operator_head(body.bond)?;
    match prior {
        None if body.generation == 1 && body.previous == Hash64::default() => {}
        Some(p)
            if body.previous == p.id()
                && p.body.operator_id == body.operator_id
                && p.body.generation.checked_add(1) == Some(body.generation) => {}
        _ => return Err(invalid("operator registration does not extend its exact native generation")),
    }
    if rows.iter().any(|r| r.id() == body.id()) {
        return Err(invalid("operator registration already accepted"));
    }
    Ok(())
}

/// Accepted Job consents also authenticate a delegated Miner owner key. Keep
/// those links monotonically, even after the original Job or operator retires.
fn bind_job_owners(state: &PalwChainStateV2, through_blue: Option<u64>, links: &mut relations::KnownControl) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in route.aux.range((TABLE, super::fast_jobs::OFFER.to_vec())..) {
        if *table != TABLE || !k.starts_with(super::fast_jobs::OFFER) {
            break;
        }
        let offer: super::fast_jobs::AcceptedJobOfferV1 = borsh::from_slice(raw)?;
        if through_blue.is_some_and(|blue| offer.accepted.blue_score > blue) {
            continue;
        }
        let Some(terms) = offer.offer.review.as_ref() else { continue };
        let snapshot = state
            .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
            .ok_or_else(|| invalid("accepted Job lost its original Miner delegation snapshot"))?;
        if offer.offer.version != 2
            || snapshot.id() != terms.candidate_snapshot
            || snapshot.miner_bond != terms.miner_bond
            || snapshot.miner_owner_key != offer.offer.job.owner
            || snapshot.parent.block != offer.offer.source_anchor
            || snapshot.job_scope != offer.offer.job.id()
            || snapshot.parent.blue_score >= offer.accepted.blue_score
        {
            return Err(invalid("accepted Job changes its original signed Miner delegation"));
        }
        links.bind_bond(snapshot.miner_bond, snapshot.miner_operator, &snapshot.miner_signing_key);
        links.bind_bond(snapshot.miner_bond, snapshot.miner_operator, &snapshot.miner_owner_key);
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Check a natively retained snapshot without substituting current Bond
    /// headroom, new generations or later known-control relationships.
    pub(crate) fn verify_retained_minimal_candidates(
        &self,
        snapshot: &crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1,
    ) -> io::Result<()> {
        snapshot.validate()?;
        let mut rows = history(self, None)?;
        rows.retain(|r| r.accepted.blue_score <= snapshot.parent.blue_score);
        if rows.len() > snapshot.policy.max_operator_registrations as usize {
            return Err(invalid("frozen candidates exceed original operator history bound"));
        }
        let mut links = relations::KnownControl::from_history(&rows);
        bind_job_owners(self, Some(snapshot.parent.blue_score), &mut links)?;
        links.bind_bond(snapshot.miner_bond, snapshot.miner_operator, &snapshot.miner_signing_key);
        links.bind_bond(snapshot.miner_bond, snapshot.miner_operator, &snapshot.miner_owner_key);
        if links.control_group(snapshot.miner_operator) != snapshot.miner_control_group {
            return Err(invalid("frozen Miner control component differs from authenticated history"));
        }
        if let Some(bond) = self.bond(&snapshot.miner_bond)
            && (bond.operator_id != snapshot.miner_operator || bond.pubkey.as_slice() != snapshot.miner_signing_key.as_slice())
        {
            return Err(invalid("frozen Miner identity differs from immutable Bond ownership"));
        }
        for row in rows.iter().filter(|r| r.body.bond == snapshot.miner_bond) {
            if row.body.operator_id != snapshot.miner_operator || row.bond_key != snapshot.miner_signing_key {
                return Err(invalid("frozen Miner identity conflicts with its original operator enrollment"));
            }
        }
        for candidate in &snapshot.candidates {
            let row = rows
                .iter()
                .find(|r| r.id() == candidate.panel_id)
                .ok_or_else(|| invalid("frozen candidate lacks its prior native operator enrollment"))?;
            operator::verify(&row.payload, &row.bond_key)?;
            let b = &row.body;
            let ability = b
                .abilities
                .iter()
                .find(|a| a.model == snapshot.model && a.execution_rule == snapshot.execution_contract)
                .ok_or_else(|| invalid("frozen candidate changes its original signed model capability"))?;
            if !b.active
                || b.effective_from_daa > snapshot.parent.daa_score
                || b.network != snapshot.network
                || b.profile != snapshot.profile
                || b.review_policy != snapshot.policy.id()
                || rows.iter().any(|later| later.body.bond == b.bond && later.body.generation > b.generation)
                || candidate.operator_id != b.operator_id
                || candidate.control_group != links.control_group(b.operator_id)
                || candidate.signing_key != b.worker_key
                || candidate.payout_payload != row.payout_payload
                || candidate.ability_commitment != ability.ability_commitment
                || candidate.responsibility_source != b.bond
                || candidate.role_mask != b.role_mask
                || candidate.liability_sompi != b.liability_sompi
                || candidate.fee_cap_sompi != b.fee_cap_sompi
            {
                return Err(invalid("frozen candidate changes native registration generation, control, key or funding terms"));
            }
        }
        Ok(())
    }

    /// Current authenticated known-control component for an existing native
    /// Bond, including every prior declaration. This never rewrites a freeze.
    pub fn minimal_operator_control_group(&self, bond: PalwBondKeyV2) -> io::Result<Option<Hash64>> {
        let Some(owner) = self.bond(&bond) else { return Ok(None) };
        let rows = history(self, None)?;
        let mut links = relations::KnownControl::from_history(&rows);
        bind_job_owners(self, None, &mut links)?;
        links.bind_bond(bond, owner.operator_id, &owner.pubkey);
        Ok(Some(links.control_group(owner.operator_id)))
    }

    pub fn minimal_operator_head(&self, bond: PalwBondKeyV2) -> io::Result<Option<NativeOperatorRegistrationV1>> {
        let Some(route) = &self.kernel_route else {
            return Ok(None);
        };
        let Some(raw) = route.aux.get(&(TABLE, head_key(bond))) else {
            return Ok(None);
        };
        let id: Hash64 = borsh::from_slice(raw)?;
        let bytes = route.aux.get(&(TABLE, key(REGISTRATION, id))).ok_or_else(|| invalid("operator generation head lost history"))?;
        let row: NativeOperatorRegistrationV1 = borsh::from_slice(bytes)?;
        row.validate()?;
        if row.id() != id || row.body.bond != bond {
            return Err(invalid("operator generation head mismatch"));
        }
        Ok(Some(row))
    }

    /// Derive the complete candidate set at the exact signed Job parent. The
    /// returned rows do not reserve collateral: selection reserves the winning
    /// pair through the ordinary BMR1 and common committed-balance writers.
    pub fn minimal_review_native_candidates(
        &self,
        params: &Params,
        model: Hash64,
        execution_rule: Hash64,
        miner_bond: PalwBondKeyV2,
        miner_owner_key: [u8; 2592],
        at: PalwBlockContextV2,
    ) -> io::Result<(Hash64, Hash64, Vec<MinimalCandidateV1>)> {
        if self.last_point() != Some(&at) {
            return Err(invalid("candidate freeze requires exact native parent state"));
        }
        let profile = params.palw_fast_final600_at(at.daa_score).ok_or_else(|| invalid("minimal operator profile inactive"))?;
        let policy = profile.review.ok_or_else(|| invalid("candidate freeze lacks adopted review policy"))?;
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err(invalid("minimal operator candidates require native ConsensusV2"));
        };
        let rows = history(self, Some(policy.max_operator_registrations))?;
        let miner = self.bond(&miner_bond).ok_or_else(|| invalid("candidate freeze lacks native Miner Bond"))?;
        let mut links = relations::KnownControl::from_history(&rows);
        bind_job_owners(self, Some(at.blue_score), &mut links)?;
        if miner_owner_key == [0; 2592] {
            return Err(invalid("candidate freeze lacks the signed Job owner key"));
        }
        links.bind_bond(miner_bond, miner.operator_id, &miner.pubkey);
        links.bind_bond(miner_bond, miner.operator_id, &miner_owner_key);
        let miner_group = links.control_group(miner.operator_id);
        let mut candidates = Vec::new();
        for row in rows
            .iter()
            .filter(|row| row.body.active && row.body.profile == profile.id() && row.body.effective_from_daa <= at.daa_score)
        {
            let b = &row.body;
            if self.minimal_operator_head(b.bond)?.is_none_or(|h| h.id() != row.id()) {
                continue;
            }
            let Some(ability) = b.abilities.iter().find(|a| a.model == model && a.execution_rule == execution_rule) else {
                continue;
            };
            let Some(bond) = self.bond(&b.bond) else {
                continue;
            };
            let control = links.control_group(b.operator_id);
            if b.operator_id == miner.operator_id
                || control == miner_group
                || !matches!(bond.status, PalwBondStatusV2::Active)
                || bond.operator_id != b.operator_id
                || bond.pubkey.as_slice() != row.bond_key.as_slice()
                || bond.payout_payload != row.payout_payload
                || !palw_bond_may_judge_class_v2(bond, &model)
                || palw_bond_headroom_v1(self, &bundle.state, &b.bond, at.daa_score, None)
                    < u128::from(*b.liability_sompi.iter().max().expect("two roles"))
            {
                continue;
            }
            let c = MinimalCandidateV1 {
                panel_id: row.id(),
                operator_id: b.operator_id,
                control_group: control,
                signing_key: b.worker_key,
                payout_payload: row.payout_payload,
                model,
                execution_contract: execution_rule,
                ability_commitment: ability.ability_commitment,
                responsibility_source: b.bond,
                role_mask: 3,
                liability_sompi: b.liability_sompi,
                fee_cap_sompi: b.fee_cap_sompi,
            };
            c.validate()?;
            candidates.push(c);
        }
        candidates.sort_by_key(|c| c.panel_id);
        let mut groups = BTreeSet::new();
        candidates.retain(|c| groups.insert(c.control_group));
        if candidates.len() > usize::from(policy.max_candidates) {
            return Err(invalid("eligible independent operators exceed the adopted per-model candidate bound"));
        }
        Ok((miner.operator_id, miner_group, candidates))
    }
}

/// Unsigned native ownership/profile/generation check for ordinary CLI signing.
/// This emits no issuer seal and reserves no role or money.
pub fn preflight(
    params: &Params,
    state: &PalwChainStateV2,
    body: &MinimalOperatorRegistrationV1,
    candidate_daa: u64,
    source_amount: Option<u64>,
) -> io::Result<serde_json::Value> {
    body.validate()?;
    let source = *state.last_point().ok_or_else(|| invalid("operator preflight lacks selected parent"))?;
    let profile = params.palw_fast_final600_at(candidate_daa).ok_or_else(|| invalid("operator profile inactive"))?;
    profile.validate().map_err(invalid)?;
    let policy = profile.review.ok_or_else(|| invalid("operator review policy inactive"))?;
    let bond = state.bond(&body.bond).ok_or_else(|| invalid("operator Bond absent"))?;
    let bond_key: [u8; 2592] = bond.pubkey.as_slice().try_into().map_err(|_| invalid("native Bond key extent differs"))?;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if body.network != network
        || profile.network != network
        || body.profile != profile.id()
        || body.review_policy != policy.id()
        || body.source_parent != source.block
        || candidate_daa < source.daa_score
        || body.effective_from_daa < source.daa_score
        || body.effective_from_daa > candidate_daa
        || body.liability_sompi != policy.role_liability_sompi
        || body.fee_cap_sompi != common_role_fee_caps(&policy)
        || source_amount.is_none_or(|n| n < bond.collateral)
        || bond.payout_payload == Hash64::default()
    {
        return Err(invalid("operator preflight differs from native parent, policy, ownership or actual Bond source"));
    }
    check_native_body(state, body, &bond_key)?;
    check_successor(state, body, &policy)?;
    Ok(serde_json::json!({"version":2,"selectedBlock":source.block,"candidateDaa":candidate_daa,
        "registration":body.id(),"network":body.network,"profile":body.profile,"reviewPolicy":body.review_policy,
        "operator":body.operator_id,"bond":format!("{}:{}",body.bond.0.transaction_id,body.bond.0.index),
        "generation":body.generation,"previous":body.previous,"effectiveFromDaa":body.effective_from_daa,
        "controlGroup":body.control_group,"workerKeyHex":faster_hex::hex_string(&body.worker_key),
        "bondKeyHex":faster_hex::hex_string(&bond_key),"payout":bond.payout_payload,
        "roleLiabilitySompi":body.liability_sompi.map(|x|x.to_string()),
        "roleFeeCapSompi":body.fee_cap_sompi.map(|x|x.to_string()),
        "canonicalBodyHex":faster_hex::hex_string(&borsh::to_vec(body)?),
        "signed":false,"admissionProven":false,"fundsReserved":false}))
}

pub fn verify_admission(
    params: &Params,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
    mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedOperatorRegistrationV1> {
    let source = *state.last_point().ok_or_else(|| invalid("operator registration lacks selected parent"))?;
    let profile = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| invalid("operator registration profile inactive"))?;
    let policy = profile.review.ok_or_else(|| invalid("operator registration lacks adopted review policy"))?;
    let body = operator::decode(payload)?;
    let bond = state.bond(&body.bond).ok_or_else(|| invalid("operator registration references absent Bond"))?;
    let bond_key: [u8; 2592] = bond.pubkey.as_slice().try_into().map_err(|_| invalid("invalid native Bond ML-DSA-87 key"))?;
    if unspent(&body.bond.0).is_none_or(|value| value < bond.collateral) {
        return Err(invalid("operator registration Bond source is spent or insufficient"));
    }
    operator::verify(payload, &bond_key)?;
    check_native_body(state, &body, &bond_key)?;
    check_successor(state, &body, &policy)?;
    let expected_network =
        crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if profile.network != expected_network {
        return Err(invalid("operator registration network mismatch"));
    }
    let row = NativeOperatorRegistrationV1 {
        accepted: point,
        source,
        profile,
        body,
        bond_key,
        payout_payload: bond.payout_payload,
        payload: payload.to_vec(),
    };
    row.validate()?;
    Ok(VerifiedOperatorRegistrationV1 { row })
}

pub(super) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    verified: &VerifiedOperatorRegistrationV1,
) -> Result<(), PalwStateV2Error> {
    let mut row = verified.row.clone();
    if row.accepted.block != point.block
        || row.accepted.daa_score != point.daa_score
        || row.accepted.blue_score != point.blue_score
        || builder.state.last_point() != Some(&row.source)
    {
        return Err(INVALID);
    }
    row.accepted = *point;
    row.validate().map_err(|_| INVALID)?;
    check_native_body(&builder.state, &row.body, &row.bond_key).map_err(|_| INVALID)?;
    if builder.state.bond(&row.body.bond).is_none_or(|b| b.payout_payload != row.payout_payload) {
        return Err(INVALID);
    }
    check_successor(&builder.state, &row.body, &row.profile.review.ok_or(INVALID)?).map_err(|_| INVALID)?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(REGISTRATION, row.id()), Some(&row))?;
    builder.write_kernel_row_encoded_v1(TABLE, &head_key(row.body.bond), Some(&row.id()))
}

pub(super) fn validate_state(state: &PalwChainStateV2) -> io::Result<()> {
    let mut rows = history(state, None)?;
    let by_id: BTreeMap<_, _> = rows.iter().map(|r| (r.id(), r)).collect();
    let mut expected_heads = BTreeMap::new();
    let mut generations = BTreeSet::new();
    let mut acceptance_blocks = BTreeSet::new();
    for row in &rows {
        if !generations.insert((row.body.bond, row.body.generation)) || !acceptance_blocks.insert(row.accepted.block) {
            return Err(invalid("operator history forks a native generation or admission block"));
        }
        operator::verify(&row.payload, &row.bond_key)?;
        if row.body.generation > 1 {
            let prior = by_id.get(&row.body.previous).ok_or_else(|| invalid("operator history lost previous generation"))?;
            if prior.body.bond != row.body.bond
                || prior.body.operator_id != row.body.operator_id
                || prior.body.generation.checked_add(1) != Some(row.body.generation)
                || prior.accepted.blue_score > row.source.blue_score
            {
                return Err(invalid("operator history generation or original native parent mismatch"));
            }
        }
        let head = expected_heads.entry(row.body.bond).or_insert(row);
        if head.body.generation < row.body.generation {
            *head = row;
        }
        if let Some(bond) = state.bond(&row.body.bond)
            && (bond.operator_id != row.body.operator_id || bond.pubkey.as_slice() != row.bond_key.as_slice())
        {
            return Err(invalid("retained operator history changes immutable Bond ownership"));
        }
    }
    if let Some(route) = &state.kernel_route {
        let mut seen_heads = BTreeSet::new();
        for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
            if *table != TABLE || !k.starts_with(PREFIX) {
                break;
            }
            if k.starts_with(HEAD) {
                let bond: PalwBondKeyV2 = borsh::from_slice(&k[HEAD.len()..])?;
                let id: Hash64 = borsh::from_slice(raw)?;
                if expected_heads.get(&bond).is_none_or(|r| r.id() != id) || !seen_heads.insert(bond) {
                    return Err(invalid("operator head differs from maximum accepted generation"));
                }
            } else if !k.starts_with(REGISTRATION) {
                return Err(invalid("unknown operator state row"));
            }
        }
        if seen_heads.len() != expected_heads.len() {
            return Err(invalid("operator history lost native generation heads"));
        }
    }
    drop(by_id);
    drop(expected_heads);
    rows.sort_by_key(|r| (r.accepted.blue_score, r.id()));
    let mut operators = BTreeSet::new();
    for (n, row) in rows.iter().enumerate() {
        operators.insert(row.body.operator_id);
        let p = row.profile.review.ok_or_else(|| invalid("operator history lacks original limits"))?;
        if n >= p.max_operator_registrations as usize || operators.len() > p.max_registered_operators as usize {
            return Err(invalid("operator history exceeded its original finite registration bounds"));
        }
    }
    Ok(())
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    let mut registration = None;
    let mut heads = Vec::new();
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = entry else {
            continue;
        };
        if !k.starts_with(PREFIX) {
            continue;
        }
        if *table != TABLE {
            return Err(INVALID);
        }
        if k.starts_with(REGISTRATION) {
            if old.is_some() {
                return Err(INVALID);
            }
            let r: NativeOperatorRegistrationV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            r.validate().map_err(|_| INVALID)?;
            if *k != key(REGISTRATION, r.id()) || r.accepted != delta.point || registration.replace(r).is_some() {
                return Err(INVALID);
            }
        } else if k.starts_with(HEAD) {
            let bond: PalwBondKeyV2 = borsh::from_slice(&k[HEAD.len()..]).map_err(|_| INVALID)?;
            let id: Hash64 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if *k != head_key(bond) || id == Hash64::default() {
                return Err(INVALID);
            }
            if old.as_ref() == new.as_ref() {
                return Err(INVALID);
            }
            let previous: Option<Hash64> = old.as_ref().map(|raw| borsh::from_slice(raw)).transpose().map_err(|_| INVALID)?;
            heads.push((bond, id, previous));
        } else {
            return Err(INVALID);
        }
    }
    match registration {
        Some(r) if heads.as_slice() == [(r.body.bond, r.id(), (r.body.generation > 1).then_some(r.body.previous))] => {}
        None if heads.is_empty() => {}
        _ => return Err(INVALID),
    }
    Ok(())
}
pub(crate) fn scan_row<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.starts_with(REGISTRATION) && k.len() == REGISTRATION.len() + 64 {
        NativeOperatorRegistrationV1::scan_native_wire_v1(r)
    } else if k.starts_with(HEAD) && borsh::from_slice::<PalwBondKeyV2>(&k[HEAD.len()..]).is_ok() {
        Hash64::scan_native_wire_v1(r)
    } else {
        Err(invalid("unknown operator native row"))
    }
}
crate::palw_native_resource_v1::native_struct!(NativeOperatorRegistrationV1;accepted,source,profile,body,bond_key,payout_payload,payload);
crate::palw_native_resource_v1::wire::wire_struct!(NativeOperatorRegistrationV1;PalwBlockContextV2,PalwBlockContextV2,
    FastFinalProfileV1,MinimalOperatorRegistrationV1,[u8;2592],Hash64,Vec<u8>);
