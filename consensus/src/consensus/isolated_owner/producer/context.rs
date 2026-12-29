//! Private custody only. A retained comparison image is never a source of
//! eligibility, credential health, policy, calendar space or selected order.
use super::*;
use kaspa_consensus_core::{muhash::MuHashExtensions, utxo::utxo_collection::UtxoCollection};

/// Old, already registered hosts have exactly the original proof. They
/// continue to require independent originals. Never append inferred facts
/// to an old registration or silently repair a damaged comparison image.
pub(super) fn registration_image(
    proof: &[u8],
    scheme: kaspa_muhash::MuHashScheme,
    funding: &UtxoCollection,
    policy: (Hash64, u64),
) -> io::Result<Vec<u8>> {
    let mut set = kaspa_muhash::MuHash::new_with_scheme(scheme);
    for (point, entry) in funding {
        set.add_utxo(point, entry);
    }
    borsh::to_vec(&(b"origin-2", proof, funding.len() as u64, set.finalize(), policy))
}

fn limits(window: Window, reserved: Reservations) -> io::Result<Vec<u8>> {
    borsh::to_vec(&(
        (window.genesis, window.params_id, window.parent, window.opens_daa, window.closes_daa),
        (reserved.used, reserved.tb1, reserved.court, reserved.gc2, reserved.storage_mass),
    ))
}

pub(super) fn pin(
    store: &mut SourceBatch,
    page: &Accepted<'_>,
    opening: bool,
    orders: (&[Hash64], &[Hash64]),
    allow_new: bool,
) -> io::Result<()> {
    let key = [PREFIX, b"context/", page.header.hash.as_byte_slice()].concat();
    let payer = page.policy.payer;
    let decision = page.walk.and_then(|w| w.decision).map(|d| d.transcript().map(|t| t.0).map_err(|_| conflict())).transpose()?;
    let origin = (
        (page.parent.parent(), page.parent.policy, page.parent.successor),
        (page.after.policy, page.after.successor),
        (page.policy.enrolled, page.policy.restrictions()?, payer.crypto_generation, payer.next_nonce),
        (opening, page.walk.map(|w| w.median), decision),
        limits(page.window, page.reserved)?,
        orders,
    );
    take(&mut store.remaining, borsh::object_length(&origin)? as u64)?;
    store.immutable(&key, &borsh::to_vec(&origin)?, allow_new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        pq_accounts::native::recovery_fee::transport_capacity::Resources,
        tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
    };

    #[test]
    fn enrolled_funding_is_order_independent_but_cannot_swap_coin_or_policy() {
        let h = Hash64::from_u64_word;
        let point = |n| TransactionOutpoint::new(h(n), 0);
        let coin = |v| UtxoEntry::new(v, ScriptPublicKey::new(0, vec![2].into()), 6, false);
        let first = UtxoCollection::from([(point(1), coin(2)), (point(3), coin(4))]);
        let mut second = UtxoCollection::from([(point(3), coin(4)), (point(1), coin(2))]);
        let image = |set: &UtxoCollection, generation| {
            registration_image(b"proof", kaspa_muhash::MuHashScheme::Shake256V2, set, (h(7), generation)).unwrap()
        };
        assert_eq!(image(&first, 2), image(&second, 2));
        assert_ne!(image(&first, 2), image(&second, 3));
        second.remove(&point(1));
        second.insert(point(2), coin(2));
        assert_ne!(image(&first, 2), image(&second, 2));
    }

    #[test]
    fn a_larger_window_or_a_different_reservation_lane_is_not_the_same_source() {
        let h = Hash64::from_u64_word;
        let w = Window { genesis: h(1), params_id: Default::default(), parent: h(3), opens_daa: 10, closes_daa: 12 };
        let r = Reservations {
            used: Resources([1; 6]),
            tb1: Resources([2; 6]),
            court: Resources([3; 6]),
            gc2: Resources([4; 6]),
            storage_mass: 5,
        };
        let original = limits(w, r).unwrap();
        assert_ne!(original, limits(Window { closes_daa: 13, ..w }, r).unwrap());
        assert_ne!(original, limits(Window { parent: h(4), ..w }, r).unwrap());
        assert_ne!(original, limits(w, Reservations { court: r.tb1, tb1: r.court, ..r }).unwrap());
        assert_ne!(original, limits(w, Reservations { storage_mass: 4, ..r }).unwrap());
    }
}
