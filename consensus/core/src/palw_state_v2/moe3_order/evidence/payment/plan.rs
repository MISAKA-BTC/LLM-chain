//! Local preparation only. Holder consent and payer authorization are
//! separate. No dispatch tag, activation rule, signing key or submission.
use super::*;
use crate::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{Transaction, TransactionInput, TransactionOutput},
};

/// A transfer spends only the sponsor's fee. Never infer a right to reuse
/// the original grant input or to spend a custodian's bond.
#[derive(Clone, Copy, Debug)]
pub struct Sponsor {
    pub input: TransactionOutpoint,
    pub payer: Hash64,
    pub amount: u64,
    pub native_fee: u64,
}

fn transaction(input: TransactionOutpoint, outputs: Vec<TransactionOutput>, payload: Vec<u8>) -> Transaction {
    Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(input, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
        outputs,
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    )
}

fn output(amount: u64, recipient: Hash64) -> TransactionOutput {
    TransactionOutput::new(amount, p2pkh_mldsa87_spk(recipient.as_byte_slice()))
}

// Same body used for first assembly and transaction id reconstruction
// after acceptance. The opening block is not known at signature time.
pub(super) fn grant_transaction(request: &Request, c: &Capacity, f: &Funding) -> io::Result<Transaction> {
    let mut outputs = Vec::with_capacity(5);
    for (recipient, amount) in f.recipients.into_iter().zip(f.credits) {
        outputs.push(output(amount, recipient));
    }
    outputs.push(output(f.change(c.fee_sompi)?, f.payer));
    Ok(transaction(f.input, outputs, request.payload(c.parent, c.root)?))
}

enum Action {
    Opening(opening::Intent),
    Lease,
    Transfer(batch::CustodyBatch, Sponsor),
}

/// Borrow the selected parent throughout preparation. Recreate the plan
/// on a changed parent, including after a restart or a branch switch.
pub struct Plan<'a> {
    parent: &'a PalwChainStateV2,
    grant: Capacity,
    funding: Funding,
    action: Action,
}

struct Profile {
    rules: Hash64,
    contract: (Hash64, Hash64, Hash64),
    time: ConsensusTimeMs,
    maturity: u64,
    held: direct::funding::Holds,
}

impl Profile {
    fn read(params: &Params, parent: &PalwChainStateV2) -> io::Result<Self> {
        let daa = parent.last_point().ok_or_else(invalid)?.daa_score;
        let rules = params.palw_tb1_carriage.filter(|v| v.version == EDGE_MARKET_VERSION).ok_or_else(invalid)?;
        rules.validate()?;
        let contract = params.listing_contract_at(daa).ok_or_else(invalid)?;
        let profile = params.palw_fast_final600_at(daa).ok_or_else(invalid)?;
        let time = profile.consensus_time(parent.selected_rate_clock_ms()?.ok_or_else(invalid)?).map_err(|_| invalid())?;
        Ok(Self {
            rules: rules.id(),
            contract,
            time,
            maturity: params.coinbase_spend_maturity(),
            held: direct::funding::read(params, parent, daa)?,
        })
    }

    fn check(&self, parent: &PalwChainStateV2, c: &Capacity, input: TransactionOutpoint) -> io::Result<u64> {
        let daa = parent.last_point().ok_or_else(invalid)?.daa_score;
        if c.rules != self.rules
            || (c.network, c.genesis, c.book) != self.contract
            || daa >= c.until_daa
            || self.time.0 >= c.until_ms
            || input.transaction_id == Hash64::default()
            || crate::config::drill::palw_t12_public_genesis_txid_v1(&input.transaction_id)
            || self.held.points().contains(&input)
            || direct::fee_conflict(parent, &[input])?
        {
            return Err(invalid());
        }
        Ok(daa)
    }
}

impl<'a> Plan<'a> {
    /// Zero opening is only legal in a pre-opening consent tied to the
    /// original admission. A subsequent lease needs a paid opening first.
    pub fn reserve(
        params: &Params,
        parent: &'a PalwChainStateV2,
        view: &impl UtxoView,
        grant: Capacity,
        funding: Funding,
    ) -> io::Result<Self> {
        Self::reserve_selected(Profile::read(params, parent)?, parent, view, grant, funding)
    }

    fn reserve_selected(
        profile: Profile,
        parent: &'a PalwChainStateV2,
        view: &impl UtxoView,
        c: Capacity,
        funding: Funding,
    ) -> io::Result<Self> {
        let daa = profile.check(parent, &c, funding.input)?;
        if profile.time.0.checked_add(c.fetch_ms).and_then(|t| t.checked_add(c.handover_ms)).is_none_or(|t| t > c.until_ms) {
            return Err(invalid());
        }
        funding.check_parent(parent, &c, daa, profile.maturity, view)?;
        check_room(parent, c).map_err(|_| invalid())?;
        let action = if c.opening == Hash64::default() {
            Action::Opening(opening::Intent::prepare(parent, c)?)
        } else {
            let id = c.lease.ok_or_else(invalid)?;
            c.keys(parent)?;
            selected_capacity(parent, c.rules, c.model, c.opening, c.lane, None, fast_vss::listing::stock_per_lane())?;
            if let Some(duty) = parent.fast_cycle_lease(id)? {
                if !duty.lease.resident() || duty.released_seats != 0 {
                    return Err(invalid());
                }
                c.grant(parent, &duty.lease)?;
            }
            Action::Lease
        };
        Ok(Self { parent, grant: c, funding, action })
    }

    /// Derive the grant and its paid endpoints from selected rows. None
    /// means every currently available original has already moved.
    pub fn transfer(
        params: &Params,
        parent: &'a PalwChainStateV2,
        view: &impl UtxoView,
        model: Hash64,
        opening: Hash64,
        round: Hash64,
        fee: Sponsor,
    ) -> io::Result<Option<Self>> {
        Self::transfer_selected(Profile::read(params, parent)?, parent, view, model, opening, round, fee)
    }

    fn transfer_selected(
        profile: Profile,
        parent: &'a PalwChainStateV2,
        view: &impl UtxoView,
        model: Hash64,
        opening: Hash64,
        round: Hash64,
        fee: Sponsor,
    ) -> io::Result<Option<Self>> {
        let (cycle, _) = parent.fast_vss_round(round)?.ok_or_else(invalid)?;
        let lease = cycle.plan.lease;
        let lane = cycle.plan.listing_pair().ok_or_else(invalid)? / fast_vss::listing::PAIRS;
        let c = capacity(parent, Some(lease), model, opening, lane)?;
        let daa = profile.check(parent, &c, fee.input)?;
        let (receipt, clock) = prior_payment(parent, &c, lease)?;
        let entry = view.get(&fee.input).ok_or_else(invalid)?;
        if clock != profile.time
            || receipt.funding.input == fee.input
            || fee.payer == Hash64::default()
            || fee.native_fee == 0
            || fee.native_fee >= fee.amount
            || entry.amount != fee.amount
            || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(fee.payer)
            || entry.block_daa_score > daa
            || (entry.is_coinbase && !coinbase_spend_settled(entry.block_daa_score, daa, profile.maturity, None))
            || selected_guard(parent, lease)? != Some(c.rules)
        {
            return Err(invalid());
        }
        let Some(batch) = batch::next_batch(parent, &c, round)? else { return Ok(None) };
        Ok(Some(Self { parent, grant: c, funding: receipt.funding, action: Action::Transfer(batch, fee) }))
    }

    pub fn parent(&self) -> &PalwChainStateV2 {
        self.parent
    }
    pub fn grant(&self) -> &Capacity {
        &self.grant
    }
    pub fn batch(&self) -> Option<&batch::CustodyBatch> {
        if let Action::Transfer(b, _) = &self.action { Some(b) } else { None }
    }

    /// Compare the local holder's registered route, not a caller-chosen
    /// substitute. The store still has to reserve or retain and reread the
    /// originals before releasing this message to the role signer.
    pub fn holder_message(&self, seat: u8, owner: Hash64, endpoint: Hash64) -> io::Result<(&'static [u8], Hash64)> {
        let index = usize::from(seat);
        if self.grant.owners.get(index) != Some(&owner) || self.funding.endpoints.get(index) != Some(&endpoint) {
            return Err(invalid());
        }
        Ok(self.message())
    }
    fn message(&self) -> (&'static [u8], Hash64) {
        match self.action {
            Action::Opening(intent) => (opening::CONTEXT, intent.id()),
            Action::Lease => (CAPACITY_CONTEXT, self.grant.id()),
            Action::Transfer(batch, _) => (batch::CONTEXT, batch.id()),
        }
    }

    /// The payer reviews the exact unsigned transaction. A separate native
    /// ALL signature and an adopted dispatch rule are still required.
    pub fn unsigned(&self, signatures: Signatures) -> io::Result<(Request, Transaction)> {
        let (domain, id) = self.message();
        let c = self.grant;
        verify(&c.duty_keys(self.parent)?, &signatures, id, domain)?;
        let request = match self.action {
            Action::Opening(intent) => Request::Opening(opening::Signed { intent, signatures }, self.funding),
            Action::Lease => Request::Lease(SignedCapacity { terms: c, signatures }, self.funding),
            Action::Transfer(terms, fee) => {
                let request = Request::Transfer(batch::SignedBatch { terms, signatures });
                let payload = request.payload(self.parent.last_point().ok_or_else(invalid)?.block, self.parent.state_root())?;
                let change = fee.amount.checked_sub(fee.native_fee).ok_or_else(invalid)?;
                let tx = transaction(fee.input, vec![output(change, fee.payer)], payload);
                return Ok((request, tx));
            }
        };
        let tx = grant_transaction(&request, &self.grant, &self.funding)?;
        Ok((request, tx))
    }
}

#[cfg(test)]
impl<'a> Plan<'a> {
    // Fixture only. Production callers always resolve activation,
    // consensus time, and reserved inputs through Profile::read.
    pub(in crate::palw_state_v2::moe3_order::evidence) fn fixture(
        parent: &'a PalwChainStateV2,
        view: &impl UtxoView,
        time: ConsensusTimeMs,
        c: Capacity,
        funding: Funding,
        transfer: Option<(Hash64, Sponsor)>,
    ) -> io::Result<Self> {
        let profile =
            Profile { rules: c.rules, contract: (c.network, c.genesis, c.book), time, maturity: 10, held: Default::default() };
        match transfer {
            None => Self::reserve_selected(profile, parent, view, c, funding),
            Some((round, fee)) => Self::transfer_selected(profile, parent, view, c.model, c.opening, round, fee)?.ok_or_else(invalid),
        }
    }
}
