//! Read-only adapter for the private direct-replay host. The caller owns
//! authenticated selected prefixes (including the private overlay), the
//! independently retained signed originals, and the exclusive writer guard.
//! A public block or a local journal alone cannot supply those inputs.
use super::{Journal, Origin, OriginalView, RegisteredHistory, invalid, notice};
use crate::{pipeline::virtual_processor::RecoveryFunds, processes::transaction_validator::TransactionValidator};
use kaspa_consensus_core::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    hashing,
    header::Header,
    merkle::{calc_hash_merkle_root, calc_hash_merkle_root_pre_crescendo},
    network::NetworkType,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    palw_native_resource_v1::reserve_native_requests_v1,
    palw_state_v2::PalwChainStateV2,
    pq_accounts::{
        AccountPolicy, internal_address,
        native::recovery_fee::{
            ledger::Window,
            transport_capacity::Reservations,
            transport_v2::{Block, FrozenDecision, Policy, Selected, owner},
        },
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
    utxo::utxo_collection::UtxoCollection,
};
use std::{cell::Cell, collections::BTreeMap, io};

pub(crate) fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "authenticated isolated recovery prefix required")
}

/// Private policy roots and credential health are authenticated independently
/// of the native state. Each map is for one selected prefix, never global.
pub(crate) struct Prefix<'a> {
    pub native: &'a PalwChainStateV2,
    /// Selected block -> (governance prerequisite state, original DAA).
    pub anchors: &'a BTreeMap<Hash64, (Hash64, u64)>,
    pub policy: (Hash64, u64),
    pub registration: Option<(Hash64, Hash64, owner::Registration)>,
    pub successor: Option<(Hash64, owner::spend::Active)>,
    /// Ordinary unlocked subset at this accepting position. RecoveryFunds
    /// independently checks all locks and actual entries on every use.
    pub ordinary: &'a UtxoCollection,
    pub daa: u64,
}

impl Selected for Prefix<'_> {
    fn parent(&self) -> Hash64 {
        self.native.last_point().map(|point| point.block).unwrap_or_default()
    }
    fn policy_generation(&self) -> io::Result<(Hash64, u64)> {
        Ok(self.policy)
    }
    fn contains(&self, block: Hash64) -> io::Result<bool> {
        Ok(block != Hash64::default() && (block == self.parent() || self.anchors.get(&block).is_some_and(|row| row.1 <= self.daa)))
    }
    fn anchor_daa(&self, block: Hash64, state: Hash64) -> io::Result<Option<u64>> {
        let &(root, daa) = self.anchors.get(&block).ok_or_else(missing)?;
        if daa > self.daa {
            return Err(invalid());
        }
        Ok((root == state).then_some(daa))
    }
    fn payer_account(&self, owner: Hash64) -> io::Result<Option<AccountPolicy>> {
        let registry = self.native.kernel_route_state_v1().ok_or_else(missing)?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        registry.pq_account(owner, internal_address(network, owner))
    }
    fn owner_registration(&self, subject: Hash64, anchor: Hash64) -> io::Result<Option<owner::Registration>> {
        Ok(self.registration.filter(|(id, at, _)| (*id, *at) == (subject, anchor)).map(|(_, _, row)| row))
    }
    fn active_successor(&self, subject: Hash64) -> io::Result<Option<owner::spend::Active>> {
        Ok(self.successor.filter(|(id, _)| *id == subject).map(|(_, active)| active))
    }
    fn ordinary_funds(&self, point: &TransactionOutpoint, daa: u64) -> io::Result<Option<UtxoEntry>> {
        if daa != self.daa {
            return Err(invalid());
        }
        Ok(self.ordinary.get(point).cloned())
    }
}

impl Prefix<'_> {
    fn check(&self, params: &Params) -> io::Result<()> {
        let point = self.native.last_point().ok_or_else(missing)?;
        let registry = self.native.kernel_route_state_v1().ok_or_else(missing)?;
        let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if params.net.network_type != NetworkType::Devnet
            || params.genesis.hash == PALW_T12_GENESIS.hash
            || point.block == Hash64::default()
            || point.daa_score > self.daa
            || Hash64::from_bytes(registry.header.policy.network_domain) != domain
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// The ordinal is taken from the authenticated direct-acceptance log.
/// It need not equal the index into the containing body.
pub(crate) struct Original<'a> {
    pub at: Origin,
    pub header: &'a Header,
    pub body: &'a [Transaction],
    pub body_index: usize,
    pub selected: &'a Prefix<'a>,
    pub window: Window,
    pub reserved: Reservations,
    pub policy: &'a Policy<'a>,
    pub funding: &'a RecoveryFunds<'a>,
    pub median: u64,
    pub decision: Option<&'a FrozenDecision<'a>>,
}

fn check_body(crescendo: bool, at: Origin, header: &Header, body: &[Transaction], index: usize, tx: &Transaction) -> io::Result<()> {
    let signed = body.get(index).ok_or_else(missing)?;
    let size = crate::processes::palw_positive_journal_v2::positive_journal_merkle_workspace_bytes_v2(body.len() as u64)
        .map_err(|_| missing())?;
    let _lease = reserve_native_requests_v1(size).map_err(|_| missing())?;
    let root = if crescendo { calc_hash_merkle_root(body.iter()) } else { calc_hash_merkle_root_pre_crescendo(body.iter()) };
    if at.carrier != at.accepting
        || header.hash != at.accepting
        || at.parent == at.accepting
        || !header.direct_parents().contains(&at.parent)
        || !signed.id_is_current()
        || !tx.id_is_current()
        || hashing::tx::hash(signed) != hashing::tx::hash(tx)
        || root != header.hash_merkle_root
        || hashing::header::hash(header) != header.hash
    {
        return Err(invalid());
    }
    Ok(())
}

impl Original<'_> {
    fn check(&self, params: &Params, at: Origin, tx: &Transaction, current: &Prefix<'_>) -> io::Result<()> {
        self.selected.check(params)?;
        if at.accepting != current.parent() && !current.anchors.contains_key(&at.accepting) {
            return Err(missing());
        }
        if self.at != at
            || self.selected.parent() != at.parent
            || self.selected.daa != self.header.daa_score
            || !self.window.allows(params, at.parent, self.selected.daa, self.selected.daa)
            || !current.contains(at.accepting)?
            || (at.accepting != current.parent() && current.anchors.get(&at.accepting).map(|v| v.1) != Some(self.selected.daa))
            || (at.accepting == current.parent() && current.daa != self.selected.daa)
            || PalwCommittedOpeningV2::of(self.selected.native, params).ok_or_else(missing)?.committed_root()
                != self.header.palw_state_root
        {
            return Err(invalid());
        }
        check_body(params.crescendo_activation.is_active(self.header.daa_score), at, self.header, self.body, self.body_index, tx)
    }

    fn block(&self) -> Block<'_> {
        Block {
            selected: self.selected,
            block: self.at.accepting,
            window: self.window,
            containing_daa: self.header.daa_score,
            accepting_daa: self.header.daa_score,
            reserved: self.reserved,
        }
    }
}

/// Opening may be in a quiet block before the first owner action.
pub(crate) struct Opening<'a> {
    pub header: &'a Header,
    pub selected: &'a Prefix<'a>,
    pub policy: &'a Policy<'a>,
    pub window: Window,
    pub reserved: Reservations,
}

pub(crate) struct Replay<'a> {
    pub registration: RegisteredHistory<'a>,
    pub owners: &'a [(Origin, &'a Transaction)],
    pub spends: &'a [(Origin, &'a Transaction)],
    /// In the same order as committee, owners and spends. Each entry opens
    /// its own selected state. No fallback to the latest funds or policy.
    pub originals: &'a [Original<'a>],
    /// Handoff point immediately after activation, also for an idle owner.
    pub opening: Opening<'a>,
    pub tip: &'a Header,
    pub current: &'a Prefix<'a>,
}

pub(crate) struct Observation {
    pub owner: owner::OwnerRead,
    pub payments: Option<notice::SuccessorPayments>,
    pub notices: notice::Snapshot,
}

fn guarded_read<T>(mut snapshot: impl FnMut() -> io::Result<u64>, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let sequence = snapshot()?;
    let result = read();
    if sequence != snapshot()? {
        return Err(missing());
    }
    result
}

impl Journal {
    /// Caller pins the private selected branch and writer across this call.
    /// Recheck that guard after any outcome, including a repair request. A
    /// stale result must never yield a usable page or a notice.
    pub(crate) fn replay_selected_owner(
        &mut self,
        params: &Params,
        validator: &TransactionValidator,
        input: &Replay<'_>,
        mut check_guard: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Observation> {
        guarded_read(
            || {
                check_guard()?;
                Ok(self.db.latest_sequence_number())
            },
            || self.read_selected(params, validator, input),
        )
    }

    fn read_selected(&self, params: &Params, validator: &TransactionValidator, input: &Replay<'_>) -> io::Result<Observation> {
        let tip = input.tip;
        let current = input.current;
        current.check(params)?;
        if current.parent() != tip.hash
            || current.daa != tip.daa_score
            || current.native.last_point().is_none_or(|point| point.daa_score != tip.daa_score)
            || hashing::header::hash(tip) != tip.hash
            || input.registration.terms.genesis != params.genesis.hash
        {
            return Err(invalid());
        }
        let rows = input.registration.committee.iter().chain(input.owners).chain(input.spends);
        let mut originals = input.originals.iter();
        let mut previous = None;
        for &(at, tx) in rows {
            let original = originals.next().ok_or_else(missing)?;
            original.check(params, at, tx, current)?;
            if let Some((block, daa)) = previous
                && (daa > original.selected.daa || !original.selected.contains(block)?)
            {
                return Err(invalid());
            }
            previous = Some((at.accepting, original.selected.daa));
        }
        if originals.next().is_some() {
            return Err(invalid());
        }
        let index = Cell::new(0usize);
        let next = |at: Origin, committee: bool| {
            let i = index.get();
            let row = input.originals.get(i).ok_or_else(missing)?;
            if row.at != at || row.decision.is_some() != committee {
                return Err(invalid());
            }
            index.set(i + 1);
            Ok(row)
        };
        let opening = &input.opening;
        opening.selected.check(params)?;
        let header = opening.header;
        if !current.contains(header.hash)?
            || hashing::header::hash(header) != header.hash
            || opening.selected.daa != header.daa_score
            || !header.direct_parents().contains(&opening.selected.parent())
            || PalwCommittedOpeningV2::of(opening.selected.native, params).ok_or_else(missing)?.committed_root()
                != header.palw_state_root
        {
            return Err(invalid());
        }
        let start = Block {
            selected: opening.selected,
            block: header.hash,
            window: opening.window,
            containing_daa: header.daa_score,
            accepting_daa: header.daa_score,
            reserved: opening.reserved,
        };
        let (_, _, mut history, batch) = self.resume_owner(
            input.registration,
            |state, coins, at, tx| {
                let row = next(at, true)?;
                let block = row.block();
                let view = OriginalView {
                    validator,
                    params,
                    policy: row.policy,
                    block: &block,
                    funding: row.funding,
                    past_median_time: row.median,
                };
                view.committee(at, tx, state, coins, row.decision.ok_or_else(missing)?)
            },
            |enrolled, state| owner::Ledger::open(params, opening.policy, &start, state, enrolled),
            input.owners,
            |enrolled, ledger, coins, at, tx| {
                let row = next(at, false)?;
                let block = row.block();
                let view = OriginalView {
                    validator,
                    params,
                    policy: row.policy,
                    block: &block,
                    funding: row.funding,
                    past_median_time: row.median,
                };
                view.owner(at, tx, enrolled, ledger, coins)
            },
            input.spends,
            None,
            |enrolled, ledger, coins, at, tx| {
                let row = next(at, false)?;
                let block = row.block();
                let view = OriginalView {
                    validator,
                    params,
                    policy: row.policy,
                    block: &block,
                    funding: row.funding,
                    past_median_time: row.median,
                };
                view.spend(at, tx, enrolled, ledger, coins)
            },
        )?;
        if batch.is_some() || index.get() != input.originals.len() {
            return Err(invalid());
        }
        Ok(Observation {
            owner: history.read_owner_at(tip, current)?,
            payments: history.successor_payments_at(tip, current)?,
            notices: history.take_notices(tip, current)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{constants::TX_VERSION, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};

    #[test]
    fn direct_body_requires_original_witness_parent_and_position() {
        let h = Hash64::from_u64_word;
        let make = |byte| {
            let input = TransactionInput::new(TransactionOutpoint::new(h(6), 0), vec![byte], 0, 1);
            Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![7])
        };
        let body = [make(1), make(2)];
        let mut header = Header::from_precomputed_hash(h(3), vec![h(1)]);
        header.daa_score = 23;
        header.hash_merkle_root = calc_hash_merkle_root(body.iter());
        header.finalize();
        let at = Origin { parent: h(1), carrier: header.hash, accepting: header.hash, ordinal: 0 };
        let signed = make(2);
        check_body(true, at, &header, &body, 1, &signed).unwrap();
        assert_eq!(check_body(true, at, &header, &body, 2, &signed).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(check_body(true, at, &header, &body, 0, &signed).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(check_body(true, Origin { parent: h(4), ..at }, &header, &body, 1, &signed).is_err());
        assert!(check_body(true, Origin { carrier: h(4), ..at }, &header, &body, 1, &signed).is_err());
        assert!(check_body(true, at, &header, &[make(3), make(2)], 1, &signed).is_err());
        header.daa_score += 1;
        assert!(check_body(true, at, &header, &body, 1, &signed).is_err());
    }

    #[test]
    fn private_prefix_does_not_guess_anchor_or_successor() {
        let h = Hash64::from_u64_word;
        let native = PalwChainStateV2::genesis();
        let anchors = BTreeMap::from([(h(1), (h(2), 16)), (h(3), (h(4), 19))]);
        let prefix = Prefix {
            native: &native,
            anchors: &anchors,
            policy: (h(5), 1),
            registration: None,
            successor: None,
            ordinary: &UtxoCollection::default(),
            daa: 17,
        };
        assert!(!prefix.contains(Hash64::default()).unwrap());
        assert!(prefix.contains(h(1)).unwrap());
        assert!(!prefix.contains(h(3)).unwrap());
        assert_eq!(prefix.anchor_daa(h(1), h(2)).unwrap(), Some(16));
        assert_eq!(prefix.anchor_daa(h(1), h(4)).unwrap(), None);
        assert_eq!(prefix.anchor_daa(h(3), h(4)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(prefix.anchor_daa(h(8), h(4)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(prefix.active_successor(h(1)).unwrap().is_none());
        assert!(prefix.owner_registration(h(1), h(2)).unwrap().is_none());
    }

    #[test]
    fn stale_writer_discards_both_success_and_conflict() {
        let seq = Cell::new(1u64);
        let snapshot = || Ok(seq.get());
        guarded_read(snapshot, || Ok(())).unwrap();
        assert_eq!(
            guarded_read(snapshot, || {
                seq.set(2);
                Ok(())
            })
            .unwrap_err()
            .kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            guarded_read(snapshot, || {
                seq.set(3);
                Err::<(), _>(invalid())
            })
            .unwrap_err()
            .kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(guarded_read(snapshot, || Err::<(), _>(invalid())).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let mut count = 0;
        assert_eq!(
            guarded_read(
                || {
                    count += 1;
                    if count == 1 { Ok(1) } else { Err(missing()) }
                },
                || Ok(())
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::WouldBlock
        );
    }
}
