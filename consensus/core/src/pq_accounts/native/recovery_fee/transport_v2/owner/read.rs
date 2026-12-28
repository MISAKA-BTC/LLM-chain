//! Read-only projection for a single selected view. No wire authorization,
//! registration witnesses, signatures or spending authority are exported.
use super::*;
use crate::header::Header;
pub use window::Status;

/// Waiting and Eligible are timer states, not proof of live credentials.
/// Compare both the request id and its accepting position after a reorg.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerRead {
    pub tip: Hash64,
    pub daa: u64,
    pub owner: Hash64,
    pub original_generation: u64,
    pub next_nonce: u64,
    pub payer_nonce: u64,
    pub history: Option<Hash64>,
    pub freeze: Hash64,
    pub activation: Hash64,
    pub successor_policy: Hash64,
    pub crypto_generation: u64,
    pub status: Status,
}

/// Observation of an accepted native transfer, separate from the recovery
/// fee and finalization. Never use a receipt as a spending credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuccessorReceipt {
    pub txid: Hash64,
    pub signed_hash: Hash64,
    pub block: Hash64,
    pub index: u32,
    pub daa: u64,
    pub fee: u64,
    pub active: spend::Active,
}

impl SuccessorReceipt {
    /// A sibling can keep the finalization while dropping the payment.
    /// Absence of the necessary history must propagate as an error.
    pub fn retained(&self, selected: &dyn Selected) -> io::Result<bool> {
        let tip = selected.parent();
        if tip == Hash64::default() || self.block == Hash64::default() {
            return Err(invalid());
        }
        let retained = self.block == tip || selected.contains(self.block)?;
        if tip != selected.parent() {
            return Err(invalid());
        }
        Ok(retained)
    }
}

/// Detached from the receipt and UTXO collections. Only a replayed Ledger
/// may construct this private projection. A caller pinning the selected
/// view can also observe expiry on descendants with no new paid action.
#[derive(Clone, Copy)]
pub struct OwnerObservation {
    owner: window::State,
    payer_nonce: u64,
    history: Option<Hash64>,
    last: Hash64,
    freeze: Hash64,
    activation: Hash64,
    policy: Hash64,
    generation: u64,
    activation_daa: u64,
}

impl Ledger {
    pub fn observation(&self) -> io::Result<OwnerObservation> {
        let activation = self.transport.successor().ok_or_else(invalid)?;
        Ok(OwnerObservation {
            owner: self.owner,
            payer_nonce: self.payer_nonce(),
            history: self.history(),
            last: self.transport.last_block.ok_or_else(invalid)?,
            freeze: self.transport.freeze().ok_or_else(invalid)?.id,
            activation: activation.id,
            policy: activation.policy,
            generation: activation.generation,
            activation_daa: activation.activation_daa,
        })
    }

    pub fn read_owner_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<OwnerRead> {
        self.observation()?.read_owner_at(header, selected)
    }
}

impl OwnerObservation {
    /// The caller holds the same selected guard across authenticated replay
    /// and this read. A mere ancestor match is not permission to reuse an
    /// old observation after new effects have been accepted.
    pub fn read_owner_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<OwnerRead> {
        if header.hash == Hash64::default()
            || selected.parent() != header.hash
            || header.daa_score < self.activation_daa
            || (self.last != header.hash && !selected.contains(self.last)?)
            || selected.policy_generation()? != (self.policy, self.generation)
        {
            return Err(invalid());
        }
        let status = self.owner.status_at(header.daa_score).map_err(|_| invalid())?;
        let last = match status {
            Status::Idle => None,
            Status::Waiting(p) | Status::Eligible(p) | Status::Expired(p) => Some(p.accepted),
            Status::Cancelled { at, .. } | Status::Finalized { at, .. } => Some(at),
        };
        if last.is_some() != self.history.is_some()
            || last.is_some_and(|at| at.block != self.last || at.block == header.hash && at.daa != header.daa_score)
            || selected.parent() != header.hash
        {
            return Err(invalid());
        }
        Ok(OwnerRead {
            tip: header.hash,
            daa: header.daa_score,
            owner: self.owner.original().owner,
            original_generation: self.owner.original().generation,
            next_nonce: self.owner.next_nonce(),
            payer_nonce: self.payer_nonce,
            history: self.history,
            freeze: self.freeze,
            activation: self.activation,
            successor_policy: self.policy,
            crypto_generation: self.generation,
            status,
        })
    }
}

/// A change to the status of the same application (including expiry on a
/// quiet block) does not by itself retract an accepted transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retraction {
    Application(window::Position),
    Resolution(window::Position),
}

impl OwnerRead {
    /// Compare the *previous* view with newly selected ancestry. On any branch
    /// change still read a fresh view for nonce, eligibility and the timer.
    /// Unavailable ancestry is an error and must not produce a retraction.
    pub fn retraction(&self, current: &dyn Selected) -> io::Result<Option<Retraction>> {
        let tip = current.parent();
        if tip == Hash64::default() {
            return Err(invalid());
        }
        let outcome = retraction(self.status, |id| if id == tip { Ok(true) } else { current.contains(id) })?;
        if current.parent() != tip {
            return Err(invalid());
        }
        Ok(outcome)
    }
}

fn retraction(status: Status, mut contains: impl FnMut(Hash64) -> io::Result<bool>) -> io::Result<Option<Retraction>> {
    let (pending, resolution) = match status {
        Status::Idle => return Ok(None),
        Status::Waiting(p) | Status::Eligible(p) | Status::Expired(p) => (p, None),
        Status::Cancelled { request, at } | Status::Finalized { request, at, .. } => (request, Some(at)),
    };
    if !contains(pending.accepted.block)? {
        return Ok(Some(Retraction::Application(pending.accepted)));
    }
    if let Some(at) = resolution
        && !contains(at.block)?
    {
        return Ok(Some(Retraction::Resolution(at)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorg_with_or_without_the_request_is_not_timer_expiry() {
        let h = Hash64::from_u64_word;
        let accepted = window::Position { block: h(2), index: 1, daa: 44 };
        let at = window::Position { block: h(3), index: 2, daa: 50 };
        let request = window::Pending {
            request: window::Request { id: h(1), binding: h(8), generation: 4, nonce: 7, successor_key: h(9), expires: 54 },
            accepted,
            earliest: 50,
        };
        for status in [Status::Cancelled { request, at }, Status::Finalized { request, at, generation: 5 }] {
            assert_eq!(retraction(status, |_| Ok(false)).unwrap(), Some(Retraction::Application(accepted)));
            assert_eq!(retraction(status, |id| Ok(id == accepted.block)).unwrap(), Some(Retraction::Resolution(at)));
            assert!(retraction(status, |id| if id == accepted.block { Ok(true) } else { Err(invalid()) }).is_err());
        }
        assert_eq!(retraction(Status::Expired(request), |_| Ok(true)).unwrap(), None);
    }
}
