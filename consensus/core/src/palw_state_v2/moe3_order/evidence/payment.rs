//! Accepted native spend adapter for RFC-0018 custody. No transaction tag
//! or dispatch rule is assigned here. The native caller owns the accepted
//! transaction, selected parent, original UTXO view, work budget and rollback.
//! An isolated signature, local disk receipt or fee quote cannot call a writer.
use super::*;
use crate::{
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    dns_finality::coinbase_spend_settled,
    mldsa87_primitives::{authenticated_first_payer, p2pkh_mldsa87_payload},
    palw_fast_final600::ConsensusTimeMs,
    palw_tb1::direct,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, ValidatedTransaction},
    utxo::utxo_view::UtxoView,
};

const FUNDING: &[u8] = b"MISAKA/TB1/market-funding/v1";
const ROUTE: &[u8] = b"MISAKA/TB1/market-retrieval/v1";

/// Exact payment chosen before consent. There are no implied amounts,
/// default recipients, fee multipliers or rights to spend another input.
/// The holder signatures cover this preimage through Capacity.funding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Funding {
    pub input: TransactionOutpoint,
    pub payer: Hash64,
    pub amount: u64,
    pub recipients: [Hash64; 4],
    pub credits: [u64; 4],
    pub native_fee: u64,
    pub endpoints: [Hash64; 4],
}
wire_struct!(Funding;TransactionOutpoint,Hash64,u64,[Hash64;4],[u64;4],u64,[Hash64;4]);

impl Funding {
    pub fn id(&self) -> Hash64 {
        hash(FUNDING, self)
    }

    fn change(&self, maximum: u64) -> io::Result<u64> {
        if self.payer == Hash64::default()
            || self.input.transaction_id == Hash64::default()
            || self.native_fee == 0
            || self.credits.contains(&0)
        {
            return Err(invalid());
        }
        for ids in [self.recipients, self.endpoints] {
            if ids.iter().enumerate().any(|(i, id)| *id == Hash64::default() || ids[..i].contains(id)) {
                return Err(invalid());
            }
        }
        let total = self.credits.iter().try_fold(self.native_fee, |n, fee| n.checked_add(*fee)).ok_or_else(invalid)?;
        if total > maximum || total >= self.amount {
            return Err(invalid());
        }
        Ok(self.amount - total)
    }

    /// Bind each independently supplied retrieval endpoint to its selected
    /// operator, bond and duty keys. This authenticates the route designation,
    /// not reachability. A holder still tests availability before consenting.
    pub fn routes(&self, state: &PalwChainStateV2, c: &Capacity) -> io::Result<[Hash64; 4]> {
        self.change(c.fee_sompi)?;
        let mut routes = [Hash64::default(); 4];
        for (i, route) in routes.iter_mut().enumerate() {
            let binding = state.tb1_common_duty_keys(c.assignment, i as u8)?.ok_or_else(invalid)?;
            if binding.network != c.network || binding.operator != c.owners[i] || binding.channels.contains(&self.endpoints[i]) {
                return Err(invalid());
            }
            *route = hash(ROUTE, &(c.genesis, c.rules, c.book, c.obligation, binding.successor_key_commitment(), self.endpoints[i]));
        }
        Ok(routes)
    }

    // Transaction IDs exclude the payer witness and mass. All remaining
    // fields, including the four duty signatures, are retained by C/O + P.
    // Reconstruct the original ID, never a newly authorized transaction.
    fn transaction_id(&self, state: &PalwChainStateV2, c: &Capacity) -> io::Result<Hash64> {
        use crate::{
            mldsa87_primitives::p2pkh_mldsa87_spk,
            tx::{Transaction, TransactionInput, TransactionOutput},
        };
        let request = match (read(state, &c.key()), read(state, &opening::opening_key(*c))) {
            (Some(raw), None) => Request::Lease(borsh::from_slice(raw)?, *self),
            (None, Some(raw)) => Request::Opening(borsh::from_slice::<opening::Bound>(raw)?.signed, *self),
            _ => return Err(invalid()),
        };
        let mut outputs = Vec::with_capacity(5);
        for (address, amount) in self.recipients.iter().zip(self.credits) {
            outputs.push(TransactionOutput::new(amount, p2pkh_mldsa87_spk(address.as_byte_slice())));
        }
        outputs.push(TransactionOutput::new(self.change(c.fee_sompi)?, p2pkh_mldsa87_spk(self.payer.as_byte_slice())));
        Ok(Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(self.input, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            outputs,
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            request.payload(c.parent, c.root)?,
        )
        .id())
    }

    fn selected(&self, state: &PalwChainStateV2, c: &Capacity) -> io::Result<()> {
        if self.id() != c.funding || self.routes(state, c)? != c.routes {
            return Err(invalid());
        }
        Ok(())
    }

    /// Evaluate against the original selected view before applying any
    /// input in this group. Never take a market order deposit, duty bond,
    /// reserved service input or a future change output as funding.
    pub fn check_parent(
        &self,
        state: &PalwChainStateV2,
        c: &Capacity,
        daa: u64,
        maturity: u64,
        view: &impl UtxoView,
    ) -> io::Result<()> {
        self.selected(state, c)?;
        let entry = view.get(&self.input).ok_or_else(invalid)?;
        if entry.amount != self.amount
            || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(self.payer)
            || entry.block_daa_score > daa
            || (entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, maturity, None))
            || state.last_point().is_none_or(|p| p.block != c.parent || p.daa_score > daa)
            || state.state_root() != c.root
            || daa >= c.until_daa
            || direct::fee_conflict(state, &[self.input])?
        {
            return Err(invalid());
        }
        let duty = state.tb1_common_service_duty(c.assignment).map_err(|_| invalid())?.ok_or_else(invalid)?;
        for (i, (operator, bond)) in duty.seats.iter().enumerate() {
            let binding = state.tb1_common_duty_keys(c.assignment, i as u8)?.ok_or_else(invalid)?;
            let owner = state.bond(bond).ok_or_else(invalid)?;
            if operator != &c.owners[i]
                || binding.bond != *bond
                || owner.operator_id != *operator
                || owner.payout_payload != self.recipients[i]
                || !state.tb1_mining_duty_backed(c.assignment, i, daa, |id| view.get(id).map(|e| e.amount)).map_err(|_| invalid())?
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

/// Retain the signed payment preimage separately from the original C/O
/// codecs. Authentication on replay uses the original duty keys, never a
/// later payout address, current fee, local connectivity or a spent UTXO.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Receipt {
    funding: Funding,
    grant: Hash64,
    transaction: Hash64,
    model: Hash64,
    opening: Hash64,
    lane: u16,
    lease: Option<Hash64>,
    accepted: fast_vss::PhaseCutV1,
}
wire_struct!(Receipt;Funding,Hash64,Hash64,Hash64,Hash64,u16,Option<Hash64>,fast_vss::PhaseCutV1);

fn key(c: &Capacity) -> Vec<u8> {
    index(b'P', c.lease, c.id())
}

impl Receipt {
    fn check(&self, state: &PalwChainStateV2, c: &Capacity) -> io::Result<()> {
        if self.grant != c.id()
            || self.model != c.model
            || self.opening != c.opening
            || self.lease != c.lease
            || self.lane != c.lane
            || self.transaction == Hash64::default()
            || self.accepted.block == Hash64::default()
            || self.accepted.block == c.parent
            || self.accepted.daa_score >= c.until_daa
            || self.accepted.clock_ms.checked_add(c.fetch_ms).and_then(|v| v.checked_add(c.handover_ms)).is_none_or(|v| v > c.until_ms)
        {
            return Err(invalid());
        }
        self.funding.selected(state, c)
    }
}

fn selected_receipt(state: &PalwChainStateV2, c: &Capacity) -> io::Result<Receipt> {
    let receipt: Receipt = borsh::from_slice(read(state, &key(c)).ok_or_else(invalid)?)?;
    receipt.check(state, c)?;
    if receipt.funding.transaction_id(state, c)? != receipt.transaction {
        return Err(invalid());
    }
    Ok(receipt)
}

pub fn selected(state: &PalwChainStateV2, c: &Capacity) -> io::Result<Funding> {
    Ok(selected_receipt(state, c)?.funding)
}

pub(super) fn restore(
    state: &PalwChainStateV2,
    k: &[u8],
    raw: &[u8],
    prior: Option<Hash64>,
    spent: &mut std::collections::BTreeSet<(Hash64, u32)>,
) -> Result<(), PalwStateV2Error> {
    let r: Receipt = borsh::from_slice(raw).map_err(|_| BAD)?;
    let c = capacity(state, r.lease, r.model, r.opening, r.lane).map_err(|_| BAD)?;
    if key(&c) != k
        || read(state, k) != Some(raw)
        || r.funding.transaction_id(state, &c).map_err(|_| BAD)? != r.transaction
        || !spent.insert((r.funding.input.transaction_id, r.funding.input.index))
        || prior.is_some_and(|id| id != c.id())
        || prior.is_some()
            && state.last_point().is_none_or(|p| {
                (p.block, p.daa_score, p.blue_score) != (r.accepted.block, r.accepted.daa_score, r.accepted.blue_score)
            })
    {
        return Err(BAD);
    }
    r.check(state, &c).map_err(|_| BAD)
}

fn verify_spend(
    tx: &ValidatedTransaction<'_>,
    payload: &[u8],
    daa: u64,
    maturity: u64,
    funding: Option<(&Funding, u64)>,
) -> io::Result<TransactionOutpoint> {
    let body = tx.tx;
    let ([input], [entry]) = (body.inputs.as_slice(), tx.entries.as_slice()) else { return Err(invalid()) };
    if body.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || body.version != TX_VERSION
        || body.gas != 0
        || body.lock_time != 0
        || !body.id_is_current()
        || body.payload != payload
        || input.sequence != MAX_TX_IN_SEQUENCE_NUM
        || input.sig_op_count != 1
        || input.previous_outpoint.transaction_id == Hash64::default()
        || crate::config::drill::palw_t12_public_genesis_txid_v1(&input.previous_outpoint.transaction_id)
        || tx.calculated_fee == 0
        || entry.block_daa_score > daa
        || (entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, maturity, None))
    {
        return Err(invalid());
    }
    let (change, payments) = body.outputs.split_last().ok_or_else(invalid)?;
    if change.script_public_key != entry.script_public_key || change.value == 0 {
        return Err(invalid());
    }
    if let Some((f, cap)) = funding {
        if input.previous_outpoint != f.input
            || entry.amount != f.amount
            || tx.calculated_fee != f.native_fee
            || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(f.payer)
            || change.value != f.change(cap)?
            || payments.len() != 4
            || payments
                .iter()
                .enumerate()
                .any(|(i, out)| out.value != f.credits[i] || p2pkh_mldsa87_payload(&out.script_public_key) != Some(f.recipients[i]))
        {
            return Err(invalid());
        }
    } else if !payments.is_empty() || entry.amount.checked_sub(change.value) != Some(tx.calculated_fee) {
        return Err(invalid());
    }
    authenticated_first_payer(tx).ok_or_else(invalid)?;
    Ok(input.previous_outpoint)
}

/// An explicitly selected W12 carrier. Its native input signature covers
/// the exact request and all outputs. No attempt is made to classify an
/// untagged transaction or to borrow an existing order or court tag.
pub enum Request {
    Opening(opening::Signed, Funding),
    Lease(SignedCapacity, Funding),
    Transfer(batch::SignedBatch),
}

impl Request {
    pub fn payload(&self, parent: Hash64, root: Hash64) -> io::Result<Vec<u8>> {
        match self {
            Self::Opening(signed, funding) => borsh::to_vec(&(opening::CONTEXT, parent, root, signed, funding)),
            Self::Lease(signed, funding) => borsh::to_vec(&(CAPACITY_CONTEXT, parent, root, signed, funding)),
            Self::Transfer(signed) => borsh::to_vec(&(batch::CONTEXT, parent, root, signed)),
        }
    }

    fn target(
        &self,
        parent: &PalwChainStateV2,
        point: &PalwBlockContextV2,
        clock: ConsensusTimeMs,
    ) -> io::Result<(Capacity, Option<&Funding>)> {
        match self {
            Self::Opening(signed, funding) => Ok((Capacity { opening: point.block, ..*signed.intent.terms() }, Some(funding))),
            Self::Lease(signed, funding) => {
                let c = signed.terms;
                if c.lease.is_none() {
                    return Err(invalid());
                }
                // A later lease cannot authorize its own listing.
                selected_capacity(parent, c.rules, c.model, c.opening, c.lane, None, fast_vss::listing::stock_per_lane())?;
                Ok((c, Some(funding)))
            }
            Self::Transfer(signed) => {
                let t = signed.terms;
                let c = capacity(parent, Some(t.lease), t.model, t.opening, t.lane)?;
                let paid = selected_receipt(parent, &c)?.accepted;
                let tip = parent.last_point().ok_or_else(invalid)?;
                let elapsed = parent.selected_rate_clock_ms()?.ok_or_else(invalid)?;
                let tip_time = parent.fast_cycle_lease(t.lease)?.ok_or_else(invalid)?.elapsed_clock(elapsed)?;
                // Payment must already be on the selected branch. A cut at
                // the tip has exactly its coordinates. Earlier cuts may
                // share its DAA, but cannot share its Blue score.
                let selected = if paid.block == tip.block {
                    paid.blue_score == tip.blue_score && paid.daa_score == tip.daa_score && paid.clock_ms == tip_time.0
                } else {
                    paid.blue_score < tip.blue_score && paid.daa_score <= tip.daa_score && paid.clock_ms <= tip_time.0
                };
                if !selected
                    || paid.block == point.block
                    || tip_time.0 > clock.0
                    || c.id() != t.grant
                    || t.originals(parent, &c)?.is_empty()
                {
                    return Err(invalid());
                }
                Ok((c, None))
            }
        }
    }
}

/// Invoke inside the native rollback domain. The caller has already
/// validated carrier selection, reserved the full group and applied the
/// ordinary UTXO transaction. This method never mutates UTXOs itself.
pub(in crate::palw_state_v2) fn apply(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    params: &Params,
    point: &PalwBlockContextV2,
    clock: ConsensusTimeMs,
    original: &impl UtxoView,
    tx: &ValidatedTransaction<'_>,
    request: Request,
) -> Result<(), PalwStateV2Error> {
    let contract = params.listing_contract_at(point.daa_score).ok_or(BAD)?;
    let holds = direct::funding::read(params, parent, point.daa_score).map_err(|_| BAD)?;
    apply_selected(b, parent, params, point, clock, original, tx, request, contract, &holds)
}

// Only the native adapter above resolves activation and initial duty holds.
// Keep the selected fold private. A worker cannot supply its own profile.
fn apply_selected(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    params: &Params,
    point: &PalwBlockContextV2,
    clock: ConsensusTimeMs,
    original: &impl UtxoView,
    tx: &ValidatedTransaction<'_>,
    request: Request,
    contract: (Hash64, Hash64, Hash64),
    holds: &direct::funding::Holds,
) -> Result<(), PalwStateV2Error> {
    let p = parent.last_point().ok_or(BAD)?;
    let rules = params.palw_tb1_carriage.filter(|r| r.version == EDGE_MARKET_VERSION).ok_or(BAD)?;
    rules.validate().map_err(|_| BAD)?;
    let (c, funding) = request.target(parent, point, clock).map_err(|_| BAD)?;
    if p.block == point.block
        || p.daa_score > point.daa_score
        || p.blue_score >= point.blue_score
        || b.state.last_point() != Some(p)
        || b.extras.tb1_edge_rules != Some(rules)
        || c.rules != rules.id()
        || b.extras.t13_market_1 != Some(contract)
        || contract != (c.network, c.genesis, c.book)
        || point.daa_score >= c.until_daa
        || clock.0 >= c.until_ms
    {
        return Err(BAD);
    }
    let payload = request.payload(p.block, parent.state_root()).map_err(|_| BAD)?;
    let input = verify_spend(tx, &payload, point.daa_score, params.coinbase_spend_maturity(), funding.map(|f| (f, c.fee_sompi)))
        .map_err(|_| BAD)?;
    if original.get(&input).as_ref() != tx.entries.first()
        || direct::fee_conflict(parent, &[input]).map_err(|_| BAD)?
        || holds.points().contains(&input)
    {
        return Err(BAD);
    }
    let Some(&funding) = funding else {
        let Request::Transfer(signed) = request else { return Err(BAD) };
        // Compare the entire immutable receipt, including its accepted
        // cut and transaction. Equal amounts alone do not identify a spend.
        if selected_receipt(&b.state, &c).map_err(|_| BAD)? != selected_receipt(parent, &c).map_err(|_| BAD)? {
            return Err(BAD);
        }
        return batch::install_batch(b, point, clock, &signed);
    };
    funding.check_parent(parent, &c, point.daa_score, params.coinbase_spend_maturity(), original).map_err(|_| BAD)?;
    let receipt = Receipt {
        funding,
        grant: c.id(),
        transaction: tx.tx.id(),
        model: c.model,
        opening: c.opening,
        lane: c.lane,
        lease: c.lease,
        accepted: fast_vss::PhaseCutV1 {
            block: point.block,
            daa_score: point.daa_score,
            blue_score: point.blue_score,
            clock_ms: clock.0,
        },
    };
    receipt.check(&b.state, &c).map_err(|_| BAD)?;
    if read(&b.state, &key(&c)).is_some() {
        return Err(BAD);
    }
    match request {
        Request::Opening(signed, _) => opening::install(b, parent, params, point, clock, signed)?,
        Request::Lease(signed, _) => install_capacity(b, parent, params, point, &signed)?,
        Request::Transfer(_) => return Err(BAD),
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(&c), Some(&receipt))
}

#[cfg(test)]
mod tests;
