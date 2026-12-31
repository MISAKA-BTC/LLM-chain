//! One-time testnet-12 recovery into the common duty system when no predecessor ROLE seed exists.
mod g1;

/// Calendar validation only. Does not restore the one-use recovery right.
pub(crate) fn review_edge_calendar(terms: &CommonRecovery, params: &Params, blue: u64) -> Result<(), &'static str> {
    let rules = params.palw_tb1_generation.ok_or("missing T12 clock rules")?;
    if !rules.public_edge_contract(params)
        || terms.valid_from_daa < rules.activation_daa
        || terms.valid_from_daa.checked_add(776).is_none()
    {
        return Err("unsupported T12 calendar");
    }
    g1::check(terms, params, blue)
}

use super::{
    bootstrap::Tb1BootstrapPlan,
    common_role::{CommonRoleSeat, CommonRoleTerms, funded_common_candidates},
    rebootstrap::RecoveryPlan,
    signatures,
};
use crate::{Hash, Hash64, config::params::Params, palw_state_v2::PalwChainStateV2, tx::TransactionOutpoint};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_256, Sha3_512};

pub const TAG: &[u8; 8] = b"TB1RCV02";
pub const DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/common-duty-rebootstrap/v2";
pub const KEY_BOUND_TAG: &[u8; 8] = b"TB1RCV03";
pub const KEY_BOUND_DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/common-duty-rebootstrap/v3";
pub const KEY_BOUND_BODY_LEN: usize = BODY_LEN + 4 * 64;
pub const MAX_PREVIEW_BYTES: usize = 65_536;
pub const BODY_LEN: usize = 248 + 512 + 164 + 4 * 132;

/// Signature identity for the common recovery generation. Unscheduled profiles
/// cannot produce a value suitable for preview, signer approval or acceptance.
pub fn authorized_ruleset(params: &Params) -> Option<Hash> {
    let recovery = params.palw_common_recovery_cut()?;
    let common = params.palw_tb1_common_roles_cut()?;
    if common != recovery || params.palw_current_protocol_cut() != Some(recovery) {
        return None;
    }
    let (base, policy) = params.palw_tb1_recovery_signing_profile()?;
    Some(recovery_ruleset(base, recovery, common, policy.id()))
}

fn recovery_ruleset(base: Hash, recovery: u64, common: u64, policy: Hash64) -> Hash {
    Hash::from_bytes(
        Sha3_256::new()
            .chain_update(b"MISAKA/TB1/testnet12/common-recovery-ruleset/v2")
            .chain_update(base.as_bytes())
            .chain_update(recovery.to_le_bytes())
            .chain_update(common.to_le_bytes())
            .chain_update(policy.as_byte_slice())
            .finalize()
            .into(),
    )
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct CommonRecovery {
    pub genesis: Hash64,
    pub ruleset: Hash,
    pub predecessor: Hash64,
    pub generation: u64,
    pub stable_anchor: Hash64,
    pub valid_from_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub plan: RecoveryPlan,
    pub terms: CommonRoleTerms,
    pub seats: [CommonRoleSeat; 4],
}

fn digest(domain: &[u8], bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
}

impl CommonRecovery {
    pub fn assignment(&self) -> Hash64 {
        digest(DOMAIN, &borsh::to_vec(self).expect("fixed common recovery"))
    }

    pub fn roster(seats: &[CommonRoleSeat; 4]) -> Hash64 {
        digest(b"MISAKA/TB1/common-duty/first-cohort/v2", &borsh::to_vec(seats).expect("fixed seats"))
    }

    pub fn schedule(plan: &RecoveryPlan) -> Hash64 {
        digest(b"MISAKA/TB1/common-duty/first-schedule/v2", &borsh::to_vec(plan).expect("fixed schedule"))
    }

    fn check_cohort(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> Result<(), &'static str> {
        let candidates = funded_common_candidates(params, state, self.terms.exposure_sompi, self.terms.max_candidates, unspent)?;
        if self
            .seats
            .iter()
            .any(|s| candidates.binary_search_by_key(&s.operator, |c| c.operator).ok().is_none_or(|i| candidates[i] != *s))
        {
            return Err("first cohort lacks funded common role eligibility");
        }
        Ok(())
    }

    fn check_terms(&self, original: &Tb1BootstrapPlan, params: &Params, daa: u64, blue: u64) -> Result<(), &'static str> {
        let ruleset = authorized_ruleset(params).ok_or("missing authorized common recovery schedule or capacity policy")?;
        self.plan.commitments()?;
        if params.net.network_type() == crate::network::NetworkType::Mainnet {
            let chain =
                crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            original.rounds(chain.as_bytes()).map_err(|_| "invalid committed predecessor plan or roster")?;
        }
        if !params.palw_common_recovery_active_at(self.valid_from_daa)
            || !params.palw_tb1_common_roles_active_at(self.valid_from_daa)
            || self.genesis != params.genesis.hash
            || self.ruleset != ruleset
            || self.generation != 1
            || Some(self.predecessor) != params.palw_tb1_bootstrap_plan_at(daa)
            || original.id() != self.predecessor
            || self.stable_anchor == Hash64::default()
            || !(self.valid_from_daa..self.deadline_exclusive_daa).contains(&daa)
            || self.valid_from_daa < original.rounds[0][1]
            || self.terms.service_from_daa < self.deadline_exclusive_daa
            || self.terms.service_from_daa >= self.terms.service_until_exclusive
            || self.terms.service_until_exclusive > self.terms.evidence_until_exclusive
            || self.terms.exposure_sompi == 0
            || self.terms.max_candidates < 4
            || self.plan.suite != self.terms.next_suite
            || self.plan.roster != Self::roster(&self.seats)
            || self.terms.next_schedule != Self::schedule(&self.plan)
            || self.seats.windows(2).any(|s| s[0].operator >= s[1].operator)
            || self.plan.rounds.iter().any(|r| {
                r.vss_and_freeze_blue[0].saturating_sub(blue) < 2
                    || r.release_from_daa <= self.terms.service_from_daa
                    || r.deadline_exclusive_daa > self.terms.service_until_exclusive
            })
        {
            return Err("invalid or expired common-duty recovery terms");
        }
        g1::check(self, params, blue)?;
        self.terms.check_release_storage_at(params, daa)
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct CommonRecoveryReceipt {
    pub block: Hash64,
    pub parent: Hash64,
    pub terms: CommonRecovery,
}

/// Returned only after the predecessor quorum has signed the exact plan and seat keys.
#[derive(Clone)]
pub struct KeyBoundRecovery {
    pub(crate) certificate: Vec<u8>,
    pub keys: [Hash64; 4],
    pub authority: Hash64,
}

pub fn verify_key_bound_certificate(
    payload: &[u8],
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    blue: u64,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<(CommonRecovery, KeyBoundRecovery), &'static str> {
    let (terms, auth) = read_key_bound(payload, params, daa, blue)?;
    terms.check_cohort(params, state, unspent)?;
    Ok((terms, auth))
}

pub fn review_body(packet: &[u8], params: &Params) -> Result<(&'static [u8], usize), &'static str> {
    let profile = params.palw_tb1_stage_capacity_policy().ok_or("missing recovery profile")?;
    let (domain, size) = if profile.authenticated_handover {
        if !profile.short_freeze {
            return Err("invalid handover profile");
        }
        (KEY_BOUND_DOMAIN, KEY_BOUND_BODY_LEN)
    } else {
        (DOMAIN, BODY_LEN)
    };
    if packet.len() != size + 10520 {
        return Err("wrong recovery preview width");
    }
    if size == KEY_BOUND_BODY_LEN {
        let keys: [Hash64; 4] = borsh::from_slice(&packet[BODY_LEN..size]).map_err(|_| "invalid seat commitments")?;
        if keys.contains(&Hash64::default()) {
            return Err("empty successor key commitment");
        }
    }
    Ok((domain, size))
}

pub fn approval_id(domain: &[u8], body: &[u8]) -> Hash64 {
    digest(domain, body)
}

fn read_key_bound(payload: &[u8], params: &Params, daa: u64, blue: u64) -> Result<(CommonRecovery, KeyBoundRecovery), &'static str> {
    if !params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.short_freeze && p.authenticated_handover)
        || !params.palw_common_recovery_active_at(daa)
        || !params.palw_tb1_common_roles_active_at(daa)
    {
        return Err("key-bound recovery inactive");
    }
    let (packet, rest) = payload
        .strip_prefix(KEY_BOUND_TAG)
        .and_then(|p| p.split_at_checked(KEY_BOUND_BODY_LEN + 10520))
        .ok_or("short key-bound recovery")?;
    let (domain, size) = review_body(packet, params)?;
    let (body, manifest) = packet.split_at(size);
    let (terms_bytes, key_bytes) = body.split_at(BODY_LEN);
    let terms: CommonRecovery = borsh::from_slice(terms_bytes).map_err(|_| "invalid key-bound terms")?;
    let keys = borsh::from_slice(key_bytes).map_err(|_| "invalid successor key commitments")?;
    let (&count, votes) = rest.split_first().ok_or("missing predecessor quorum")?;
    if !(3..=4).contains(&count) || votes.len() != usize::from(count) * 4628 {
        return Err("invalid predecessor quorum");
    }
    let original: Tb1BootstrapPlan = borsh::from_slice(manifest).map_err(|_| "invalid predecessor manifest")?;
    terms.check_terms(&original, params, daa, blue)?;
    check_fresh_custody(blue, terms.plan.rounds.each_ref().map(|r| r.vss_and_freeze_blue[0]))?;
    verify_authorizations_in_domain(&original.holder_keys, body, votes, domain)?;
    Ok((terms, KeyBoundRecovery { certificate: payload.to_vec(), keys, authority: approval_id(domain, body) }))
}

/// Each of the four owner bindings occupies a separate selected child of the
/// recovery block. The worker can first provision fresh VSS custody after the
/// last binding, strictly before every purpose's first exchange cutoff.
fn check_fresh_custody(recovery_blue: u64, first_cuts: [u64; 3]) -> Result<(), &'static str> {
    if recovery_blue.checked_add(4).is_some_and(|bound| first_cuts.into_iter().all(|cut| bound < cut)) {
        Ok(())
    } else {
        Err("insufficient selected blocks for four successor bindings before initial VSS exchange")
    }
}

/// The local signing node also confirms that the signed anchor is finalized on this branch.
pub fn preview_request(
    packet: &[u8],
    params: &Params,
    state: &PalwChainStateV2,
    candidate_clock: Option<(u64, u64)>,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<(CommonRecovery, Hash64), &'static str> {
    let point = state.last_point().ok_or("missing selected parent")?;
    let (daa, blue) = (point.daa_score, point.blue_score);
    if packet.len() > MAX_PREVIEW_BYTES || !params.palw_tb1_common_roles_active_at(daa) || !params.palw_common_recovery_active_at(daa)
    {
        return Err("common-duty recovery preview unavailable");
    }
    let (domain, size) = review_body(packet, params)?;
    let (body, manifest) = packet.split_at(size);
    let terms: CommonRecovery = borsh::from_slice(&body[..BODY_LEN]).map_err(|_| "invalid common recovery request")?;
    let original: Tb1BootstrapPlan = borsh::from_slice(manifest).map_err(|_| "invalid original plan")?;
    if state.tb1_initial_recovery().map_err(|_| "invalid dedicated recovery state")?.is_some()
        || state.tb1_common_initial_recovery().map_err(|_| "invalid common recovery state")?.is_some()
        || params.palw_tb1_bootstrap_plan_at(daa) != Some(terms.predecessor)
        || state.tb1_bootstrap_prepared_block(point.block, terms.predecessor).map_err(|_| "unknown preparation state")?.is_some()
    {
        return Err("wrong selection point, predecessor or used generation");
    }
    // The reviewed state belongs to the selected tip; only a descendant can carry the certificate.
    let earliest_blue = blue.checked_add(1).ok_or("no possible recovery child blue score")?;
    let (inclusion_daa, inclusion_blue) = candidate_clock.unwrap_or((daa.max(terms.valid_from_daa), earliest_blue));
    if inclusion_daa < daa || inclusion_blue < earliest_blue {
        return Err("recovery template clock precedes its parent");
    }
    if params.palw_tb1_bootstrap_plan_at(inclusion_daa) != Some(terms.predecessor) {
        return Err("wrong TB1 predecessor at recovery inclusion");
    }
    if domain == KEY_BOUND_DOMAIN {
        // The operator CLI reads the recovery duty through the next header's parent opening.
        let binding_parent = inclusion_blue.checked_add(1).ok_or("no recovery duty visibility window")?;
        check_fresh_custody(binding_parent, terms.plan.rounds.each_ref().map(|r| r.vss_and_freeze_blue[0]))?;
    }
    terms.check_terms(&original, params, inclusion_daa, inclusion_blue)?;
    terms.check_cohort(params, state, unspent)?;
    if super::stage_capacity::Allocation::check(
        params,
        state,
        terms.assignment(),
        &terms.plan,
        inclusion_blue,
        inclusion_daa,
        terms.terms.evidence_until_exclusive,
    )
    .map_err(|_| "invalid TB1 capacity ledger")?
    .is_none()
    {
        return Err("common TB1 staged capacity unavailable");
    }
    Ok((terms, approval_id(domain, body)))
}

pub fn verify_certificate(
    payload: &[u8],
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    blue: u64,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<CommonRecovery, &'static str> {
    if !params.palw_tb1_common_roles_active_at(daa) || !params.palw_common_recovery_active_at(daa) {
        return Err("common-duty recovery inactive");
    }
    let terms = read_signed(payload, params, daa, blue)?;
    terms.check_cohort(params, state, unspent)?;
    Ok(terms)
}

/// Check the exact signed statement, original authority manifest, quorum and inclusion window.
fn read_signed(payload: &[u8], params: &Params, daa: u64, blue: u64) -> Result<CommonRecovery, &'static str> {
    if params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.authenticated_handover) {
        return Err("new profile requires key-bound recovery");
    }
    let (body, rest) = payload.strip_prefix(TAG).and_then(|p| p.split_first_chunk::<BODY_LEN>()).ok_or("short common recovery")?;
    let (manifest, rest) = rest.split_first_chunk::<10520>().ok_or("missing original plan")?;
    let (&count, rest) = rest.split_first().ok_or("missing recovery quorum")?;
    if !(3..=4).contains(&count) {
        return Err("invalid common recovery quorum");
    }
    let (votes, witness) = rest.split_at_checked(usize::from(count) * 4628).ok_or("short recovery quorum")?;
    if !witness.is_empty() {
        return Err("unexpected trailing all-bond recovery bytes");
    }
    let original: Tb1BootstrapPlan = borsh::from_slice(manifest).map_err(|_| "invalid original plan")?;
    let terms: CommonRecovery = borsh::from_slice(body).map_err(|_| "invalid common recovery")?;
    terms.check_terms(&original, params, daa, blue)?;
    verify_authorizations(&original.holder_keys, body, votes)?;
    Ok(terms)
}

pub const MAX_FUNDING_CARRIER_BYTES: usize = MAX_PREVIEW_BYTES + 8 + 1 + 4 * 4628;

/// Verify the original seats' signatures and return exactly the reviewed v3 packet.
pub fn key_bound_signed_preview<'a>(
    payload: &'a [u8],
    params: &Params,
    daa: u64,
    blue: u64,
) -> Result<(Hash64, &'a [u8]), &'static str> {
    let (_, auth) = read_key_bound(payload, params, daa, blue)?;
    Ok((auth.authority, &payload[KEY_BOUND_TAG.len()..KEY_BOUND_TAG.len() + KEY_BOUND_BODY_LEN + 10520]))
}

/// Use the original signed bytes as the local node's preview input, excluding only the vote rows.
pub fn signed_preview(payload: &[u8], params: &Params, daa: u64, blue: u64, expected: Hash64) -> Result<Vec<u8>, &'static str> {
    if payload.len() > MAX_FUNDING_CARRIER_BYTES {
        return Err("oversize common recovery carrier");
    }
    if payload.starts_with(KEY_BOUND_TAG) {
        let (authority, packet) = key_bound_signed_preview(payload, params, daa, blue)?;
        if authority != expected {
            return Err("carrier differs from key-bound recovery approval");
        }
        return Ok(packet.to_vec());
    }
    let terms = read_signed(payload, params, daa, blue)?;
    if terms.assignment() != expected {
        return Err("carrier differs from approved common recovery");
    }
    Ok(payload[TAG.len()..TAG.len() + BODY_LEN + 10520].to_vec())
}

/// The first cohort is the only generation that uses the original four authority keys.
fn verify_authorizations(keys: &[[u8; 2592]; 4], body: &[u8], votes: &[u8]) -> Result<(), &'static str> {
    verify_authorizations_in_domain(keys, body, votes, DOMAIN)
}

fn verify_authorizations_in_domain(keys: &[[u8; 2592]; 4], body: &[u8], votes: &[u8], domain: &[u8]) -> Result<(), &'static str> {
    if votes.len() != 3 * 4628 && votes.len() != 4 * 4628 {
        return Err("invalid recovery vote count");
    }
    let mut previous = None;
    for vote in votes.chunks_exact(4628) {
        let seat = vote[0];
        if previous.is_some_and(|p| seat <= p) {
            return Err("unordered common recovery seats");
        }
        let key = keys.get(usize::from(seat)).ok_or("unknown original authority seat")?;
        if !signatures::verify(&MLDSA87VerificationKey::new(*key), &vote[1..], body, domain) {
            return Err("invalid common recovery signature");
        }
        previous = Some(seat);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
    #[test]
    fn initial_review_leaves_four_binding_blocks_before_every_exchange_cut() {
        assert!(check_fresh_custody(94, [100, 101, 99]).is_ok());
        assert!(check_fresh_custody(95, [100, 101, 99]).is_err());
        assert!(check_fresh_custody(u64::MAX - 3, [u64::MAX; 3]).is_err());
    }

    #[test]
    fn recovery_schedule_binds_both_cuts_and_policy() {
        let base = Hash::from_bytes([0xcc; 32]);
        let policy = Hash64::from_bytes([0xab; 64]);
        assert_eq!(
            recovery_ruleset(base, 150, 150, policy).to_string(),
            "65da830e0f47c860424dedd11534222c257cb82418141e087e49e271dd302b53"
        );
        let digest = recovery_ruleset(base, 150, 123, policy);
        assert_eq!(digest.to_string(), "bec8fb0a4474dac9c9e3fdf707f39c5129fc2ec318e4f74224cf0f75ec72981d");
        assert_ne!(digest, base);
        assert_ne!(digest, recovery_ruleset(base, 151, 123, policy));
        assert_ne!(digest, recovery_ruleset(base, 150, 124, policy));
        assert_ne!(digest, recovery_ruleset(base, 150, 123, Hash64::from_bytes([0xba; 64])));
    }

    #[test]
    fn old_domain_and_repeated_seats_do_not_authorize_a_common_cohort() {
        let keys = [1u8, 2, 3, 4].map(|s| generate_key_pair([s; 32]));
        let public = keys.each_ref().map(|key| key.verification_key.as_slice().try_into().unwrap());
        let message = [7; BODY_LEN];
        let votes = |context: &[u8], seats: &[u8]| {
            let mut out = Vec::new();
            for &seat in seats {
                out.push(seat);
                out.extend_from_slice(sign(&keys[usize::from(seat)].signing_key, &message, context, [0; 32]).unwrap().as_slice());
            }
            out
        };
        assert!(verify_authorizations(&public, &message, &votes(DOMAIN, &[0, 2, 3])).is_ok());
        assert!(verify_authorizations(&public, &message, &votes(super::super::rebootstrap::DOMAIN, &[0, 2, 3])).is_err());
        assert!(verify_authorizations(&public, &message, &votes(DOMAIN, &[0, 2, 2])).is_err());
        assert!(verify_authorizations(&public, &[8; BODY_LEN], &votes(DOMAIN, &[0, 2, 3])).is_err());
    }
}
