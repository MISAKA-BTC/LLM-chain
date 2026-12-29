//! Cost of one real, fixed-width private V2 envelope, never admission.
//! The host owns the selected cut. No key, signature message, mutable
//! reservation, authorization or transaction is returned to the caller.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Seat,
    Apply,
    Request,
    Cancel,
    Finalize,
}
impl Phase {
    fn checks(self) -> u64 {
        match self {
            Self::Apply => 1,
            Self::Seat | Self::Cancel => 2,
            Self::Request | Self::Finalize => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub phase: Phase,
    pub parent: Hash64,
    pub accepting_daa: u64,
    pub input: TransactionOutpoint,
    pub payer: Hash64,
    pub nonce: u64,
    pub expires_daa: u64,
    pub fee_limit: u64,
    pub fee: u64,
    pub change: u64,
    pub storage_mass: u64,
    pub required: Resources,
}

pub(super) fn measure(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    tx: &PopulatedTransaction<'_>,
    witness: &FeeWitness<'_>,
    phase: Phase,
) -> io::Result<(Estimate, Hash64)> {
    let raw = tx.tx();
    let entry = tx.utxo(0).ok_or_else(invalid)?;
    let payer = policy.payer;
    let daa = block.accepting_daa;
    if !block.window.allows(params, block.selected.parent(), block.containing_daa, daa)
        || raw.inputs.len() != 1
        || raw.outputs.len() > 1
        || witness.expires_daa > block.window.closes_daa
        || entry.amount > MAX_SOMPI
        || entry.block_daa_score > daa
        || (entry.is_coinbase && daa - entry.block_daa_score < params.coinbase_maturity())
        || !payer.account.matches_keys(witness.keys)
    {
        return Err(invalid());
    }
    let required = check_capacity(params, policy, block, tx, phase.checks())?;
    let digest = match phase {
        Phase::Seat | Phase::Apply => witness.digest(&payer, raw, entry, daa)?,
        _ => witness.owner_digest(&payer, raw, entry, daa)?,
    };
    let change = raw.outputs.first().map_or(0, |o| o.value);
    let fee = entry.amount.checked_sub(change).ok_or_else(invalid)?;
    let estimate = Estimate {
        phase,
        parent: block.window.parent,
        accepting_daa: daa,
        input: raw.inputs[0].previous_outpoint,
        payer: payer.account.owner,
        nonce: witness.nonce,
        expires_daa: witness.expires_daa,
        fee_limit: witness.fee_limit,
        fee,
        change,
        storage_mass: raw.mass(),
        required,
    };
    Ok((estimate, digest))
}

/// Authenticated source at this parent. A proposed fee or later window
/// never supplies the original request/decision expiry.
#[cfg(any(test, feature = "private-integration-config"))]
#[derive(Clone, Copy)]
pub enum PaymentOrigin<'a> {
    Committee { state: &'a State, decision: &'a FrozenDecision<'a> },
    Owner { ledger: &'a owner::Ledger, enrollment: &'a owner::Enrollment },
}

#[cfg(any(test, feature = "private-integration-config"))]
fn committee_phase(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    template: &Transaction,
    state: &State,
    decision: &FrozenDecision<'_>,
) -> io::Result<Phase> {
    state.check_rows()?;
    let (ballot, _, _) = selected_ballot(state, params, policy, block, decision)?;
    let active = state.expired_at(block.accepting_daa);
    if state.nonce != policy.payer.next_nonce
        || decision.generation != policy.payer.crypto_generation
        || active.pending.as_ref().is_some_and(|p| p.ballot != ballot.id() || p.expires != decision.expires_daa)
    {
        return Err(invalid());
    }
    match decode(&template.payload, ballot.id())? {
        Action::Vote(seat, _) => {
            if usize::from(seat) >= decision.roster.len() || active.pending.is_some_and(|p| p.votes.contains_key(&seat)) {
                return Err(invalid());
            }
            Ok(Phase::Seat)
        }
        Action::Apply(mask) => {
            let pending = active.pending.ok_or_else(invalid)?;
            if mask.count_ones() as usize != 2 * ((decision.roster.len() - 1) / 3) + 1 {
                return Err(invalid());
            }
            for seat in (0..64u8).filter(|&seat| mask & (1u64 << seat) != 0) {
                let vote = pending.votes.get(&seat).ok_or_else(invalid)?;
                if vote.block == block.block || !block.selected.contains(vote.block)? {
                    return Err(invalid());
                }
            }
            Ok(Phase::Apply)
        }
    }
}

/// Replay an already signed original through the very same unsigned
/// estimate. Compare its resolved coin, nonce, charged mass and deadline
/// before the private writer can modify anything. This does not verify the
/// signatures or grant admission. Both are required again immediately after.
#[cfg(any(test, feature = "private-integration-config"))]
pub fn estimate_retained_payment(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    populated: &PopulatedTransaction<'_>,
    origin: PaymentOrigin<'_>,
) -> io::Result<Estimate> {
    let raw = populated.tx();
    if raw.inputs.len() != 1 || raw.outputs.len() > 1 || raw.payload.len() as u64 > PALW_STANDARD_TX_BYTES || !raw.id_is_current() {
        return Err(invalid());
    }
    let script = &raw.inputs[0].signature_script;
    let fee = match origin {
        PaymentOrigin::Committee { .. } => FeeWitness::decode(script)?,
        PaymentOrigin::Owner { .. } => owner::payment_witness(script)?,
    };
    let mut draft = raw.clone();
    draft.inputs[0].signature_script.clear();
    draft.set_mass(0);
    let estimate = estimate_before_payment(params, policy, block, &draft, fee.keys, fee.fee_limit, origin)?;
    if estimate.nonce != fee.nonce
        || estimate.expires_daa != fee.expires_daa
        || estimate.storage_mass != raw.mass()
        || block.selected.ordinary_funds(&estimate.input, estimate.accepting_daa)?.as_ref() != populated.utxo(0)
        || block.selected.parent() != estimate.parent
    {
        return Err(invalid());
    }
    Ok(estimate)
}

/// Only the payer witness slot is empty. Operation bytes must have their
/// exact encoded length. The accepting host still verifies each signature,
/// original request/decision deadline, selected nonce, locks and actual fee.
#[cfg(any(test, feature = "private-integration-config"))]
pub fn estimate_before_payment(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    template: &Transaction,
    keys: &[u8],
    fee_limit: u64,
    origin: PaymentOrigin<'_>,
) -> io::Result<Estimate> {
    let payer = policy.payer;
    let parent = block.selected.parent();
    let daa = block.accepting_daa;
    if params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash
        || !block.window.allows(params, parent, block.containing_daa, daa)
        || payer.genesis != params.genesis.hash
        || payer.network != palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(payer.genesis))
        || policy.enrolled == Hash64::default()
        || payer.plan != policy.enrolled
        || policy.restrictions()? != policy.plan.restrictions
        || payer.account != payer.pre_enrolled
        || block.selected.payer_account(payer.account.owner)? != Some(payer.account)
        || template.inputs.len() != 1
        || params.max_tx_inputs == 0
        || !template.inputs[0].signature_script.is_empty()
        || template.outputs.len() > 1
        || template.outputs.len() > params.max_tx_outputs
        || template.outputs.iter().any(|o| o.script_public_key.script().len() > params.max_script_public_key_len)
        || template.payload.len() as u64 > PALW_STANDARD_TX_BYTES
    {
        return Err(invalid());
    }
    let (phase, original_expiry) = match origin {
        PaymentOrigin::Committee { state, decision } => {
            (committee_phase(params, policy, block, template, state, decision)?, decision.expires_daa)
        }
        PaymentOrigin::Owner { ledger, enrollment } => ledger.fee_phase(params, policy, block, enrollment, template)?,
    };
    let signature_space = vec![0; SIGNATURE_BYTES];
    let witness = FeeWitness { nonce: payer.next_nonce, expires_daa: original_expiry, fee_limit, keys, signature: &signature_space };
    let mut tx = template.clone();
    if matches!(phase, Phase::Seat | Phase::Apply) {
        tx.inputs[0].signature_script = witness.encode()?;
        if !is_frame(&tx) {
            return Err(invalid());
        }
    } else {
        tx.inputs[0].signature_script = witness.encode_owner()?;
        if !owner::is_frame(&tx) || !owner::matches_expiry(&tx, original_expiry, Some(daa)) {
            return Err(invalid());
        }
    };
    tx.finalize();
    let point = tx.inputs[0].previous_outpoint;
    let coin = block.selected.ordinary_funds(&point, daa)?.ok_or_else(invalid)?;
    if coin.amount == 0 || tx.outputs.first().is_some_and(|o| o.value == 0 || o.value >= coin.amount) {
        return Err(invalid());
    }
    let populated = PopulatedTransaction::new(&tx, vec![coin]);
    // Reject an impossible fee first. Contextual storage Mass in turn
    // depends on the input and exact change, not just the envelope bytes.
    let mass = MassCalculator::new_with_consensus_params(params).calc_contextual_masses(&populated).ok_or_else(invalid)?;
    tx.set_mass(mass.storage_mass);
    let (cost, _) = measure(params, policy, block, &populated, &witness, phase)?;
    if block.selected.parent() != parent || block.selected.ordinary_funds(&point, daa)?.as_ref() != populated.utxo(0) {
        return Err(invalid());
    }
    Ok(cost)
}
