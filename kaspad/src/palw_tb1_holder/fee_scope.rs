//! In-process exclusion for pre-authorized ROLE key inputs. A directory
//! lease cannot see another directory. This index never authorizes spending:
//! ownership, journal and selected UTXO checks still run at every use.
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{LazyLock, Mutex},
};

mod debits;
mod host;
pub(super) use debits::{reservation_home, Append, Debits, Group, Attachments, Image};

type Point = TransactionOutpoint;
#[derive(Default)]
struct Index {
    users: HashMap<(Hash64, Point), Users>,
    // A read of wallet facts must not walk all the node's payment plans.
    exclusive: HashMap<Hash64, HashSet<Point>>,
}
static LIVE: LazyLock<Mutex<Index>> = LazyLock::new(Default::default);

enum Users {
    Key,
    Ordinary(usize),
}

/// Each instance is owned by one live adapter, never copied or persisted.
/// A fresh instance must acquire its own inputs before an older one drops.
pub(super) struct Lease {
    genesis: Hash64,
    inputs: HashSet<Point>,
}

fn conflict() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "holder payment source overlaps an exclusive ROLE key input")
}

/// Read-only early veto before expensive inference or quoting. The final
/// acquisition still checks the whole group under the same lock.
pub(super) fn key_in_use(genesis: Hash64, point: Point) -> bool {
    LIVE.lock().map_or(true, |live| matches!(live.users.get(&(genesis, point)), Some(Users::Key)))
}

/// Copy only the public outpoint identifiers. No labels, lease identifiers,
/// candidate schedules, role identities or journal data cross the RPC boundary.
pub(super) fn exclusive(genesis: Hash64) -> io::Result<Vec<Point>> {
    let live = LIVE.lock().map_err(|_| io::Error::other("holder payment index poisoned"))?;
    let Some(keys) = live.exclusive.get(&genesis) else { return Ok(Vec::new()) };
    let mut points = Vec::new();
    points.try_reserve_exact(keys.len()).map_err(io::Error::other)?;
    points.extend(keys.iter().copied());
    Ok(points)
}

impl Lease {
    pub(super) fn ordinary(genesis: Hash64, inputs: impl IntoIterator<Item = Point>) -> io::Result<Self> {
        Self::open(genesis, inputs, std::iter::empty())
    }

    pub(super) fn open(
        genesis: Hash64,
        inputs: impl IntoIterator<Item = Point>,
        dedicated: impl IntoIterator<Item = Point>,
    ) -> io::Result<Self> {
        let inputs = inputs.into_iter().collect::<HashSet<_>>();
        let mut keys = HashSet::new();
        for point in dedicated {
            if !inputs.contains(&point) || !keys.insert(point) {
                return Err(conflict());
            }
        }
        let mut lease = Self { genesis, inputs: HashSet::new() };
        lease.insert(inputs, &keys)?;
        Ok(lease)
    }

    pub(super) fn extend_for(&mut self, genesis: Hash64, inputs: impl IntoIterator<Item = Point>) -> io::Result<()> {
        if self.genesis != genesis {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "holder payment network changed"));
        }
        self.extend(inputs)
    }

    pub(super) fn contains(&self, genesis: Hash64, point: Point) -> bool {
        self.genesis == genesis && self.inputs.contains(&point)
    }

    // Also cover newly earned service income and change. Inputs already
    // owned by this adapter still require its per-action authorization.
    pub(super) fn extend(&mut self, inputs: impl IntoIterator<Item = Point>) -> io::Result<()> {
        let fresh = inputs.into_iter().filter(|p| !self.inputs.contains(p)).collect();
        self.insert(fresh, &HashSet::new())
    }

    fn insert(&mut self, fresh: HashSet<Point>, keys: &HashSet<Point>) -> io::Result<()> {
        if fresh.is_empty() {
            return Ok(());
        }
        self.inputs.try_reserve(fresh.len()).map_err(io::Error::other)?;
        let mut live = LIVE.lock().map_err(|_| io::Error::other("holder payment index poisoned"))?;
        for &point in &fresh {
            match live.users.get(&(self.genesis, point)) {
                None => (),
                Some(Users::Ordinary(count)) if !keys.contains(&point) && *count < usize::MAX => (),
                _ => return Err(conflict()),
            }
        }
        // Reserve first. No I/O, callbacks or fallible per-row checks under
        // this lock after the first modification.
        live.users.try_reserve(fresh.len()).map_err(io::Error::other)?;
        if !keys.is_empty() {
            live.exclusive.try_reserve(1).map_err(io::Error::other)?;
            let index = live.exclusive.entry(self.genesis).or_default();
            index.try_reserve(keys.len()).map_err(io::Error::other)?;
            index.extend(keys.iter().copied());
        }
        for point in fresh {
            live.users
                .entry((self.genesis, point))
                .and_modify(|users| {
                    if let Users::Ordinary(count) = users {
                        *count += 1;
                    }
                })
                .or_insert(if keys.contains(&point) { Users::Key } else { Users::Ordinary(1) });
            self.inputs.insert(point);
        }
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.inputs.is_empty() {
            return;
        }
        let Ok(mut live) = LIVE.lock() else { return };
        for point in self.inputs.drain() {
            let key = (self.genesis, point);
            match live.users.get_mut(&key) {
                Some(Users::Ordinary(count)) if *count > 1 => *count -= 1,
                Some(Users::Key) => {
                    live.users.remove(&key);
                    if let Some(keys) = live.exclusive.get_mut(&self.genesis) {
                        keys.remove(&point);
                        if keys.is_empty() {
                            live.exclusive.remove(&self.genesis);
                        }
                    }
                }
                Some(Users::Ordinary(_)) => {
                    live.users.remove(&key);
                }
                None => (),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(id: u8) -> Hash64 {
        Hash64::from_bytes([id; 64])
    }
    fn p(i: u32) -> Point {
        Point::new(network(227), i)
    }

    #[test]
    fn rpc_and_panel_guard_the_full_input_until_submission_returns() {
        use crate::palw_tb1_holder::{hold_panel_inputs, hold_rpc_inputs};
        use kaspa_consensus_core::tx::{Transaction, TransactionInput};
        let g = network(235);
        let tx = Transaction::new(
            0,
            [p(0), p(1)].map(|point| TransactionInput::new(point, vec![], 0, 0)).to_vec(),
            vec![],
            0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let in_flight = hold_rpc_inputs(g, &tx).unwrap();
        assert!(Lease::open(g, [p(1)], [p(1)]).is_err());
        drop(in_flight);
        let key = Lease::open(g, [p(1)], [p(1)]).unwrap();
        assert!(hold_rpc_inputs(g, &tx).is_err());
        assert!(hold_panel_inputs(g, [p(1)]).is_err());
        assert!(Lease::open(g, [p(0)], [p(0)]).is_ok());
        drop(key);
        let panel = hold_panel_inputs(g, [p(1)]).unwrap();
        assert!(Lease::open(g, [p(1)], [p(1)]).is_err());
        drop(panel);
        assert!(hold_rpc_inputs(g, &tx).is_ok());
    }

    #[test]
    fn wallet_snapshot_tracks_live_keys_only_across_same_tip_reloads() {
        let g = network(233);
        let other = network(234);
        let _payments = Lease::ordinary(g, [p(0), p(1)]).unwrap();
        let _other = Lease::open(other, [p(2)], [p(2)]).unwrap();
        assert!(exclusive(g).unwrap().is_empty());
        let first = Lease::open(g, [p(1), p(2)], [p(2)]).unwrap();
        assert_eq!(exclusive(g).unwrap(), [p(2)]);
        assert!(Lease::open(g, [p(0), p(3)], [p(0), p(3)]).is_err());
        assert_eq!(exclusive(g).unwrap(), [p(2)]);
        let second = Lease::open(g, [p(3)], [p(3)]).unwrap();
        drop(first);
        assert_eq!(exclusive(g).unwrap(), [p(3)]);
        drop(second);
        assert!(exclusive(g).unwrap().is_empty());
        assert_eq!(exclusive(other).unwrap(), [p(2)]);
    }

    #[test]
    fn independent_directories_cannot_share_a_key_in_either_order() {
        let g = network(228);
        let key = || Lease::open(g, [p(1), p(2)], [p(2)]);
        let one = Lease::ordinary(g, [p(2), p(2)]).unwrap();
        let two = Lease::ordinary(g, [p(2)]).unwrap();
        assert!(key().is_err());
        drop(one);
        assert!(key().is_err());
        drop(two);
        let active = key().unwrap();
        assert!(key_in_use(g, p(2)));
        assert!(!key_in_use(g, p(1)));
        assert!(!key_in_use(network(229), p(2)));
        assert!(key().is_err());
        assert!(Lease::ordinary(g, [p(2)]).is_err());
        assert!(Lease::ordinary(g, [p(1)]).is_ok());
        assert!(Lease::ordinary(network(229), [p(2)]).is_ok());
        drop(active);
        assert!(!key_in_use(g, p(2)));
        assert!(Lease::ordinary(g, [p(2)]).is_ok());
    }

    #[test]
    fn bad_pool_and_failed_batch_never_leave_partial_claims() {
        let g = network(230);
        assert!(Lease::open(g, [p(0)], [p(1)]).is_err());
        assert!(Lease::open(g, [p(0)], [p(0), p(0)]).is_err());
        let _key = Lease::open(g, [p(0)], [p(0)]).unwrap();
        let mut batch = Lease::ordinary(g, [p(3)]).unwrap();
        assert!(batch.extend_for(network(231), [p(1), p(2)]).is_err());
        assert!(!batch.contains(g, p(1)));
        assert!(batch.extend_for(g, [p(1), p(0)]).is_err());
        assert!(batch.contains(g, p(3)));
        assert!(!batch.contains(network(231), p(3)));
        assert!(Lease::open(g, [p(1)], [p(1)]).is_ok());
        batch.extend([p(1), p(1), p(3)]).unwrap();
        assert!(Lease::open(g, [p(1)], [p(1)]).is_err());
        drop(batch);
        assert!(Lease::open(g, [p(1)], [p(1)]).is_ok());
    }

    #[test]
    fn simultaneous_claims_have_only_one_winner_until_release() {
        let g = network(231);
        let gate = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            let other = s.spawn(|| {
                gate.wait();
                Lease::open(g, [p(1)], [p(1)])
            });
            gate.wait();
            let local = Lease::ordinary(g, [p(1)]);
            let remote = other.join().unwrap();
            assert_ne!(local.is_ok(), remote.is_ok());
        });
        assert!(Lease::open(g, [p(1)], [p(1)]).is_ok());
    }
}
