//! Consent for a new MAD2 listing before its block ID exists. The signers
//! commit to the selected parent and original admission. Only the accepted
//! registration (or the registered HEX64 YES itself) resolves the opening.
//! Never treat a proposal, a consent or a later live vote as a grant.
use super::*;
use crate::{
    palw_fast_final600::ConsensusTimeMs,
    palw_state_v2::{PalwDeltaEntryV2, common_admission::FIRST_DECISION, moe3_migration::ACTIVE},
    palw_tb1::mad2_admission::AdmissionProposal,
};

pub const CONTEXT: &[u8] = b"MISAKA/TB1/market-opening/v1";
const ORIGIN: &[u8] = b"MISAKA/TB1/market-opening-admission/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Intent {
    // Canonical zero in this envelope only. Never a valid Capacity on its own.
    terms: Capacity,
    origin: Hash64,
}
wire_struct!(Intent;Capacity,Hash64);

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Signed {
    pub intent: Intent,
    pub signatures: Signatures,
}
wire_struct!(Signed;Intent,Signatures);

#[derive(BorshSerialize, BorshDeserialize)]
pub(super) struct Bound {
    pub(super) signed: Signed,
    opening: Hash64,
    decision: Hash64,
}
wire_struct!(Bound;Signed,Hash64,Hash64);

fn indexed(state: &PalwChainStateV2, prefix: &[u8], id: Hash64) -> io::Result<Hash64> {
    borsh::from_slice(read(state, &[prefix, id.as_byte_slice()].concat()).ok_or_else(invalid)?)
}

fn origin(anchor: Hash64, proposal: AdmissionProposal, prior_yes: Option<Hash64>) -> Hash64 {
    hash(ORIGIN, &(anchor, proposal, prior_yes))
}

impl Intent {
    pub fn id(&self) -> Hash64 {
        hash(CONTEXT, self)
    }

    /// The native payer and retrieval-route checks need these exact terms.
    /// The zero opening keeps this value ineligible as a selected grant.
    pub fn terms(&self) -> &Capacity {
        &self.terms
    }

    /// The parent already contains either the original YES waiting for
    /// registration or a pending ballot for an already registered class.
    /// No genesis, migration or reapproval may create a second opening.
    pub fn prepare(parent: &PalwChainStateV2, terms: Capacity) -> io::Result<Self> {
        let c = terms;
        let p = parent.last_point().ok_or_else(invalid)?;
        let m = c.model;
        if c.opening != Hash64::default()
            || p.block != c.parent
            || p.daa_score >= c.until_daa
            || parent.state_root() != c.root
            || parent.model_market(&m).is_some()
            || parent.moe3_legacy_market_pending(m)
            || parent.moe3_legacy_market_migrated(m)
            || parent.read_moe3_market(m).map_err(|_| invalid())?.is_some()
            || parent.common_model_stopped(m)
        {
            return Err(invalid());
        }
        let status = parent.latest_admission_status(m, p.daa_score).ok_or_else(invalid)?;
        let anchor = status.anchor;
        let proposal = match status.decision_block {
            Some(block) => {
                let vote = parent.common_admission_decision(block).ok_or_else(invalid)?;
                if !vote.yes || vote.anchor != anchor || indexed(parent, b"o", m)? != block {
                    return Err(invalid());
                }
                vote.proposal
            }
            None => {
                if !parent.registered_hex64_opening_matches(m, anchor) {
                    return Err(invalid());
                }
                parent.common_admission_pending(anchor, p.daa_score).ok_or_else(invalid)?
            }
        };
        if proposal.model != m
            || status.decision_block == Some(Hash64::default())
            || proposal.generation != status.generation
            || proposal.generation == 0
            || p.daa_score >= proposal.deadline_exclusive
            || status.opposing_quorums.is_some()
            || indexed(parent, b"l", proposal.proposal_id)? != anchor
            || parent.retired_artifact(proposal.artifact_root)
        {
            return Err(invalid());
        }
        // Validate all non-opening terms and keys before requesting a signature.
        let provisional = Capacity { opening: anchor, ..c };
        provisional.keys(parent)?;
        if let Some(id) = c.lease {
            let duty = parent.fast_cycle_lease(id)?.ok_or_else(invalid)?;
            if !duty.lease.resident() || duty.released_seats != 0 {
                return Err(invalid());
            }
            provisional.grant(parent, &duty.lease)?;
        }
        Ok(Self { terms, origin: origin(anchor, proposal, status.decision_block) })
    }
}

impl Bound {
    /// Read immutable indexes only. Conflicts, retirement and reapproval
    /// after this edge must never erase existing custody obligations.
    fn resolve(&self, state: &PalwChainStateV2, signatures: bool) -> io::Result<Capacity> {
        let i = self.signed.intent;
        let c = Capacity { opening: self.opening, ..i.terms };
        let vote = state.common_admission_decision(self.decision).ok_or_else(invalid)?;
        let prior = (self.decision != self.opening).then_some(self.decision);
        if i.terms.opening != Hash64::default()
            || self.opening == c.parent
            || self.opening == c.genesis
            || self.decision == Hash64::default()
            || vote.anchor == Hash64::default()
            || vote.proposal.generation == 0
            || !vote.yes
            || vote.proposal.model != c.model
            || indexed(state, ACTIVE, c.model)? != self.opening
            || indexed(state, FIRST_DECISION, vote.anchor)? != self.decision
            || indexed(state, b"l", vote.proposal.proposal_id)? != vote.anchor
            || origin(vote.anchor, vote.proposal, prior) != i.origin
        {
            return Err(invalid());
        }
        c.check()?;
        if signatures {
            verify(&c.keys(state)?, &self.signed.signatures, i.id(), CONTEXT)?;
        }
        Ok(c)
    }
}

pub(super) fn opening_key(c: Capacity) -> Vec<u8> {
    let mut k = c.key();
    k[PREFIX.len()] = b'O';
    k
}

/// Both row formats use the same slot. Reject ambiguous state even if the
/// resolved terms happen to be identical. The original C wire is unchanged.
pub(super) fn lookup(state: &PalwChainStateV2, k: &[u8], signatures: bool) -> io::Result<Capacity> {
    if k.strip_prefix(PREFIX).is_none_or(|s| s.len() != 129 || !matches!(s[0], b'C' | b'O')) {
        return Err(invalid());
    }
    let mut direct = k.to_vec();
    direct[PREFIX.len()] = b'C';
    let mut bound = k.to_vec();
    bound[PREFIX.len()] = b'O';
    let c = match (read(state, &direct), read(state, &bound)) {
        (Some(raw), None) => {
            let receipt: SignedCapacity = borsh::from_slice(raw)?;
            let c = receipt.terms;
            if signatures {
                verify(&c.keys(state)?, &receipt.signatures, c.id(), CAPACITY_CONTEXT)?;
            }
            c
        }
        (None, Some(raw)) => borsh::from_slice::<Bound>(raw)?.resolve(state, signatures)?,
        _ => return Err(invalid()),
    };
    if c.key() != direct {
        return Err(invalid());
    }
    Ok(c)
}

/// The funding- and route-checked native fold supplies the original parent
/// and absolute service clock after registration, before lane allocation.
/// All writes share the opening's rollback. The capacity row alone gives
/// no right to open, spend, transfer bytes or release a service copy.
pub(super) fn install(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    params: &Params,
    point: &PalwBlockContextV2,
    clock: ConsensusTimeMs,
    signed: Signed,
) -> Result<(), PalwStateV2Error> {
    let t = signed.intent.terms;
    let rules = params.palw_tb1_carriage.filter(|r| r.version == EDGE_MARKET_VERSION).ok_or(BAD)?;
    rules.validate().map_err(|_| BAD)?;
    let contract = Some((t.network, t.genesis, t.book));
    if b.extras.tb1_edge_rules != Some(rules)
        || t.rules != rules.id()
        || params.listing_contract_at(point.daa_score) != contract
        || b.extras.t13_market_1 != contract
        || point.daa_score >= t.until_daa
        || clock.0.checked_add(t.fetch_ms).and_then(|n| n.checked_add(t.handover_ms)).is_none_or(|end| end > t.until_ms)
        || b.state.last_point() != parent.last_point()
        || Intent::prepare(parent, t).map_err(|_| BAD)? != signed.intent
    {
        return Err(BAD);
    }
    let (decision, vote) =
        b.state.effective_admission_receipt_at_cut(t.model, point.daa_score, b.extras.current_protocol_cut).ok_or(BAD)?;
    if point.daa_score >= vote.proposal.deadline_exclusive
        || b.state.common_model_stopped(t.model)
        || b.state.retired_artifact(vote.proposal.artifact_root)
        || !b.state.paid_decision_matches(params, t.model, point.daa_score, decision, &vote)
        || b.state.moe3_market(t.model).is_none()
        || indexed(&b.state, b"v", t.model).map_err(|_| BAD)? != decision
    {
        return Err(BAD);
    }
    let row = Bound { signed, opening: point.block, decision };
    let c = row.resolve(&b.state, true).map_err(|_| BAD)?;
    check_room(&b.state, c)?;
    b.write_kernel_row_encoded_v1(TABLE, &opening_key(c), Some(&row))
}

/// Both redo and undo have the child state. Match the unique parent link
/// and the original ACTIVE write in this same delta. A second grant for a
/// resident lease may share the market opening, never the obligation ID.
#[derive(Default)]
pub(super) struct Replay {
    models: std::collections::BTreeSet<Hash64>,
    obligations: std::collections::BTreeSet<Hash64>,
    parent: Option<Hash64>,
}

impl Replay {
    pub(super) fn add(&mut self, state: &PalwChainStateV2, c: Capacity) -> Result<(), PalwStateV2Error> {
        if state.last_point().is_none_or(|p| p.block != c.opening || p.daa_score >= c.until_daa)
            || self.parent.replace(c.parent).is_some_and(|previous| previous != c.parent)
            || !self.obligations.insert(c.obligation)
            || self.obligations.len() as u64 > LIMITS.max_disk_bytes / fast_vss::listing::stock_per_lane()
        {
            return Err(BAD);
        }
        self.models.insert(c.model);
        Ok(())
    }

    pub(super) fn finish(mut self, state: &PalwChainStateV2, changes: &[PalwDeltaEntryV2]) -> Result<(), PalwStateV2Error> {
        let Some(parent) = self.parent else { return Ok(()) };
        let point = state.last_point().ok_or(BAD)?;
        let mut linked = false;
        for change in changes {
            match change {
                PalwDeltaEntryV2::LastPoint { old, new } => {
                    if linked || old.as_ref().map(|v| v.block) != Some(parent) || new.as_ref() != Some(point) {
                        return Err(BAD);
                    }
                    linked = true;
                }
                PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.starts_with(ACTIVE) => {
                    let model = Hash64::from_bytes(key[ACTIVE.len()..].try_into().map_err(|_| BAD)?);
                    if self.models.remove(&model) && (old.is_some() || new.as_deref() != Some(&point.block.as_byte_slice()[..])) {
                        return Err(BAD);
                    }
                }
                _ => {}
            }
        }
        if !linked || !self.models.is_empty() {
            return Err(BAD);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
