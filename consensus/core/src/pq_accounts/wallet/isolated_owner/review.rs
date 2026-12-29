//! Non-serializable observations for the private integration host. An
//! application must require its concrete authenticated Host as the source.
//! Ordinary wallet and RPC responses cannot construct Observation<Host>.
pub use crate::pq_accounts::wallet::public_keys::SavedRegistration;
use crate::{
    Hash64,
    pq_accounts::{
        AccountPolicy,
        native::recovery_fee::transport_v2::owner::{Grant, OwnerRead, Status, SuccessorReceipt},
    },
};
use std::{io, marker::PhantomData};

/// Local estimate only. The SDK and wallet cannot turn it into a receipt
/// or substitute it for a fresh selected observation before payment.
pub use crate::pq_accounts::native::recovery_fee::transport_v2::{Estimate, PaymentOrigin, Phase, estimate_before_payment};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub generation: u64,
    pub tip: Hash64,
    pub root: Hash64,
    pub daa: u64,
}

/// Pin the complete public account and pre-freeze consent, including the
/// separate sponsor permission. Never accept a receipt as a new enrollment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Original {
    pub network: Hash64,
    pub genesis: Hash64,
    pub account: AccountPolicy,
    pub successor_policy: Hash64,
    pub grant: Grant,
}

pub struct Replay {
    pub original: Original,
    pub anchor_daa: u64,
    pub anchor_root: Hash64,
    pub selected: Stamp,
    pub native_generation: u64,
    pub import_epoch: u64,
    pub native_tip: Hash64,
    pub owner: OwnerRead,
    pub first: Option<SuccessorReceipt>,
    pub last: Option<SuccessorReceipt>,
    pub count: u64,
    pub fees: u64,
}

/// Implemented by the integration host under its private selection lease.
/// Bind the concrete reader into the result so a local adapter or detached
/// snapshot cannot return an observation carrying that host's type.
pub trait Source {
    fn replay_selected(&mut self, expected: Stamp) -> io::Result<Replay>;
}

pub struct Observation<H: Source> {
    page: Replay,
    registration: Option<SavedRegistration>,
    source: PhantomData<fn(&mut H)>,
}

impl<H: Source> Observation<H> {
    pub fn facts(&self) -> &Replay {
        &self.page
    }

    /// Narrow this observation to the wallet's historical record of its
    /// own pre-freeze registration. Only the host authenticates the grant
    /// and the payment history. Never compare publication counters from
    /// different databases or treat a retained EVM key as a successor.
    pub fn bind_registration(mut self, saved: SavedRegistration) -> io::Result<Self> {
        let original = self.page.original;
        if (saved.genesis, saved.network, saved.account) != (original.genesis, original.network, original.account)
            || (saved.block, saved.daa, saved.root) != (original.grant.anchor, self.page.anchor_daa, self.page.anchor_root)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.registration = Some(saved);
        Ok(self)
    }

    /// Consume the previous read, including on failure. Never carry an old
    /// eligibility flag or either endpoint of a detached payment suffix.
    pub fn refresh(self, host: &mut H, expected: Stamp) -> io::Result<Self> {
        let previous = self.page.selected;
        if expected.generation < previous.generation || (expected.generation == previous.generation && previous != expected) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let next = observe(host, expected, self.page.original)?;
        match self.registration {
            Some(saved) => next.bind_registration(saved),
            None => Ok(next),
        }
    }
}

pub fn observe<H: Source>(host: &mut H, expected: Stamp, original: Original) -> io::Result<Observation<H>> {
    let page = host.replay_selected(expected)?;
    page.validate(expected, original)?;
    Ok(Observation { page, registration: None, source: PhantomData })
}

// A request consumes one owner nonce. Its resolution consumes another
// payer operation, never another owner nonce. A previous request may have
// simply expired, so the sponsor's full sequence is checked by the replay.
fn consistent_window(owner: &OwnerRead, initial: u64) -> bool {
    let now = owner.daa;
    let (p, resolution) = match owner.status {
        Status::Idle => return owner.history.is_none() && owner.recovery_fees == 0 && owner.next_nonce == initial,
        Status::Waiting(p) if now < p.earliest => (p, None),
        Status::Eligible(p) if (p.earliest..=p.request.expires).contains(&now) => (p, None),
        Status::Expired(p) if now > p.request.expires => (p, None),
        Status::Cancelled { request, at } => (request, Some(at)),
        Status::Finalized { request, at, generation }
            if owner.original_generation.checked_add(1) == Some(generation) && at.daa >= request.earliest =>
        {
            (request, Some(at))
        }
        _ => return false,
    };
    let r = p.request;
    let at = p.accepted;
    owner.history.is_some_and(|h| h != Hash64::default())
        && owner.recovery_fees > 0
        && r.generation == owner.original_generation
        && r.nonce >= initial
        && r.nonce.checked_add(1) == Some(owner.next_nonce)
        && owner
            .next_nonce
            .checked_sub(initial)
            .and_then(|n| n.checked_add(u64::from(resolution.is_some())))
            .is_some_and(|minimum| owner.payer_nonce >= minimum)
        && ![r.binding, r.id, r.successor_key, at.block].contains(&Hash64::default())
        && at.daa <= now
        && at.daa < p.earliest
        && p.earliest <= r.expires
        && (at.block != owner.tip || at.daa == now)
        && resolution.is_none_or(|end| {
            end.block != Hash64::default()
                && (at.daa..=r.expires).contains(&end.daa)
                && end.daa <= now
                && (end.block != at.block || (at.daa == end.daa && at.index < end.index))
                && (end.block != owner.tip || end.daa == now)
                && (at.block != owner.tip || end.block == owner.tip)
        })
}

impl Replay {
    /// Validate the same projection before a local notification and again
    /// when a concrete client binds the externally retained enrollment.
    pub fn validate(&self, expected: Stamp, original: Original) -> io::Result<()> {
        let page = self;
        let owner = page.owner;
        if page.selected != expected
            || page.original != original
            || page.native_tip == Hash64::default()
            || page.anchor_root == Hash64::default()
            || page.anchor_daa > expected.daa
            || !consistent_window(&owner, original.grant.initial_nonce)
            || (owner.tip, owner.daa) != (expected.tip, expected.daa)
            || (owner.genesis, owner.owner, owner.original_generation, owner.successor_policy)
                != (original.genesis, original.account.owner, original.account.generation, original.successor_policy)
            || matches!(owner.status, Status::Finalized { .. }) != owner.credentials.is_none()
            || (owner.native_successor_active && owner.credentials.is_some())
            || !match (page.count, page.first, page.last) {
                (0, None, None) => page.fees == 0,
                (1, Some(first), Some(last)) => first == last && owner.matches_successor(&first) && page.fees == first.fee,
                (count, Some(first), Some(last)) if count > 1 => {
                    first.block != last.block
                        && first.daa <= last.daa
                        && owner.matches_successor(&first)
                        && owner.matches_successor(&last)
                        && first
                            .fee
                            .checked_add(last.fee)
                            .is_some_and(|sum| if count == 2 { sum == page.fees } else { sum <= page.fees })
                }
                _ => false,
            }
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::native::recovery_fee::transport_v2::owner::spend::Active;
    use misaka_pq_auth::account::recovery_window::{Pending, Position, Request};

    struct Fixture(Option<Replay>);
    impl Source for Fixture {
        fn replay_selected(&mut self, _: Stamp) -> io::Result<Replay> {
            self.0.take().ok_or_else(|| io::ErrorKind::WouldBlock.into())
        }
    }

    fn branch(selected: Stamp, paid: bool) -> Replay {
        let h = Hash64::from_u64_word;
        let original = Original {
            network: h(1),
            genesis: h(2),
            successor_policy: h(3),
            account: AccountPolicy { owner: h(4), generation: 8, key_commitment: h(5), require_both_for_spend: true },
            grant: Grant { anchor: h(6), consent: h(7), payment: h(8), initial_nonce: 1 },
        };
        let request = Pending {
            request: Request { id: h(9), binding: h(10), generation: 8, nonce: 1, successor_key: h(12), expires: 90 },
            accepted: Position { block: h(11), index: 1, daa: 10 },
            earliest: 20,
        };
        let at = Position { block: h(13), index: 2, daa: 22 };
        let owner = OwnerRead {
            genesis: original.genesis,
            payer: h(14),
            recovery_fees: 20,
            credentials: None,
            native_successor_active: true,
            tip: selected.tip,
            daa: selected.daa,
            owner: original.account.owner,
            original_generation: 8,
            next_nonce: 2,
            payer_nonce: 5,
            history: Some(h(16)),
            freeze: h(17),
            activation: h(18),
            successor_policy: original.successor_policy,
            crypto_generation: 4,
            status: Status::Finalized { request, at, generation: 9 },
        };
        let receipt = paid.then_some(SuccessorReceipt {
            genesis: owner.genesis,
            owner: owner.owner,
            txid: h(19),
            signed_hash: h(20),
            block: selected.tip,
            index: 2,
            daa: selected.daa,
            fee: 3,
            active: Active { history: h(16), finalized: at.block, generation: 9, key_commitment: request.request.successor_key },
        });
        Replay {
            original,
            selected,
            anchor_daa: 4,
            anchor_root: h(24),
            native_generation: 4,
            import_epoch: 8,
            native_tip: h(23),
            owner,
            first: receipt,
            last: receipt,
            count: if paid { 1 } else { 0 },
            fees: if paid { 3 } else { 0 },
        }
    }

    #[test]
    fn accepted_window_controls_the_owner_nonce_and_survives_expiry_without_spend() {
        let h = Hash64::from_u64_word;
        let stamp = Stamp { generation: 5, tip: h(27), root: h(28), daa: 30 };
        let page = branch(stamp, false);
        let mut owner = page.owner;
        let Status::Finalized { request, at, .. } = owner.status else { unreachable!() };
        assert!(consistent_window(&owner, 1));
        owner.next_nonce += 1;
        assert!(!consistent_window(&owner, 1));
        owner.next_nonce -= 1;
        owner.payer_nonce = 1;
        assert!(!consistent_window(&owner, 1));
        owner.payer_nonce = 2;
        owner.status = Status::Cancelled { request, at };
        assert!(consistent_window(&owner, 1));
        owner.status = Status::Cancelled { request, at: request.accepted };
        assert!(!consistent_window(&owner, 1));
        for (daa, status) in [
            (10, Status::Waiting(request)),
            (20, Status::Eligible(request)),
            (90, Status::Eligible(request)),
            (91, Status::Expired(request)),
        ] {
            owner.daa = daa;
            owner.status = status;
            assert!(consistent_window(&owner, 1));
            assert!(!consistent_window(&owner, 2));
        }
        owner.status = Status::Eligible(request);
        assert!(!consistent_window(&owner, 1));
        owner.status = Status::Finalized { request, at, generation: 10 };
        assert!(!consistent_window(&owner, 1));
        owner.status = Status::Finalized { request, at, generation: 9 };
        assert!(consistent_window(&owner, 1));
    }

    #[test]
    fn saved_registration_is_rechecked_before_reusing_a_successor_observation() {
        let h = Hash64::from_u64_word;
        let stamp = Stamp { generation: 5, tip: h(27), root: h(28), daa: 30 };
        let original = branch(stamp, true).original;
        let saved = SavedRegistration {
            network: original.network,
            genesis: original.genesis,
            block: original.grant.anchor,
            daa: 4,
            root: h(24),
            account: original.account,
        };
        let review = || observe(&mut Fixture(Some(branch(stamp, true))), stamp, original).unwrap();
        for wrong in [
            SavedRegistration { genesis: h(90), ..saved },
            SavedRegistration { network: h(91), ..saved },
            SavedRegistration { block: h(92), ..saved },
            SavedRegistration { root: h(93), ..saved },
            SavedRegistration { daa: 5, ..saved },
            SavedRegistration { account: AccountPolicy { generation: 9, ..original.account }, ..saved },
            SavedRegistration { account: AccountPolicy { key_commitment: h(94), ..original.account }, ..saved },
            SavedRegistration { account: AccountPolicy { require_both_for_spend: false, ..original.account }, ..saved },
        ] {
            assert!(review().bind_registration(wrong).is_err());
        }
        let seen = review().bind_registration(saved).unwrap();
        assert_eq!(seen.facts().fees, 3);
        let updated = Stamp { generation: 6, tip: h(29), root: h(30), ..stamp };
        let mut changed = branch(updated, false);
        changed.anchor_root = h(99);
        assert!(seen.refresh(&mut Fixture(Some(changed)), updated).is_err());
        let after = review().bind_registration(saved).unwrap().refresh(&mut Fixture(Some(branch(updated, false))), updated).unwrap();
        assert_eq!(after.facts().fees, 0);
        assert!(after.facts().last.is_none());
    }

    #[test]
    fn refresh_drops_detached_spend_even_if_finalization_and_daa_survive() {
        let h = Hash64::from_u64_word;
        let a = Stamp { generation: 5, tip: h(27), root: h(28), daa: 30 };
        let b = Stamp { generation: 6, tip: h(29), root: h(30), ..a };
        let page = branch(a, true);
        let pin = page.original;
        let mut host = Fixture(Some(page));
        let before = observe(&mut host, a, pin).unwrap();
        assert!(before.facts().first.is_some());
        host.0 = Some(branch(b, false));
        let after = before.refresh(&mut host, b).unwrap();
        assert!(after.facts().owner.native_successor_active);
        assert!(after.facts().last.is_none());
        assert_eq!(after.facts().fees, 0);
        assert_eq!(after.facts().owner.recovery_fees, 20);
        assert!(after.refresh(&mut host, b).is_err());
        let mut foreign = branch(b, true);
        foreign.original.grant.payment = h(88);
        assert!(observe(&mut Fixture(Some(foreign)), b, pin).is_err());
        let mut old = branch(b, true);
        old.first.as_mut().unwrap().active.generation = 8;
        old.last = old.first;
        assert!(observe(&mut Fixture(Some(old)), b, pin).is_err());
    }
}
