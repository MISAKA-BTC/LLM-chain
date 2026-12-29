//! Authenticated adapter for the private direct-replay host. The caller owns
//! authenticated selected prefixes (including the private overlay), the
//! independently retained signed originals, and the exclusive writer guard.
//! A public block or a local journal alone cannot supply those inputs.
use super::{Journal, Origin, OriginalView, RegisteredHistory, invalid, notice};
use crate::{pipeline::virtual_processor::CheckedInputs, processes::transaction_validator::TransactionValidator};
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
pub struct Prefix<'a> {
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
    funding: CheckedInputs,
    pub median: u64,
    pub decision: Option<&'a FrozenDecision<'a>>,
}

impl<'a> Original<'a> {
    /// The isolated host has already authenticated the acceptance ordinal
    /// and the independent policy records. Obtain fresh native obligations
    /// from the exact direct candidate walk on this thread, also on restart.
    /// A walk that never reaches preflight cannot provide a funding check.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn capture(
        link: &Link<'a>,
        ordinal: u32,
        window: Window,
        reserved: Reservations,
        policy: &'a Policy<'a>,
        median: u64,
        decision: Option<&'a FrozenDecision<'a>>,
        walk: impl FnOnce() -> crate::errors::BlockProcessResult<()>,
    ) -> io::Result<Self> {
        use kaspa_consensus_core::pq_accounts::native::recovery_fee::isolated_carrier;
        let mut entries = link.body.iter().enumerate().skip(1).filter(|(_, tx)| isolated_carrier(tx).is_some());
        let (body_index, tx) = entries.next().ok_or_else(missing)?;
        if entries.next().is_some() || !isolated_carrier(tx).is_some_and(|kind| kind.uses_v2_funds()) {
            return Err(invalid());
        }
        let accepting = link.header.hash;
        let parent = link.selected.parent();
        let at = Origin { parent, accepting, carrier: accepting, ordinal };
        let funding = CheckedInputs::capture(parent, accepting, body_index, link.selected.native.state_root(), || {
            check_refusal(walk(), link.body.len() - 1)
        })?;
        if funding.reopen(body_index).is_err() {
            return Err(invalid());
        }
        Ok(Self {
            at,
            header: link.header,
            body: link.body,
            body_index,
            selected: link.selected,
            window,
            reserved,
            policy,
            funding,
            median,
            decision,
        })
    }
}

// Only the unchanged ordinary refusal, paired with an independently
// captured synchronous direct preflight, can reach the private validator.
fn check_refusal(result: crate::errors::BlockProcessResult<()>, count: usize) -> io::Result<()> {
    use crate::errors::RuleError::*;
    match result {
        Err(InvalidTransactionsInUtxoContext(1, total)) if total == count => Ok(()),
        Err(LocalNativeCapacityUnavailable(_) | LocalNativeStateContextUnavailable(_)) => Err(missing()),
        _ => Err(invalid()),
    }
}

pub(crate) fn check_body_root(crescendo: bool, header: &Header, body: &[Transaction]) -> io::Result<()> {
    let size = crate::processes::palw_positive_journal_v2::positive_journal_merkle_workspace_bytes_v2(body.len() as u64)
        .map_err(|_| missing())?;
    let _lease = reserve_native_requests_v1(size).map_err(|_| missing())?;
    let root = if crescendo { calc_hash_merkle_root(body.iter()) } else { calc_hash_merkle_root_pre_crescendo(body.iter()) };
    if root != header.hash_merkle_root {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn check_private_link(params: &Params, link: &Link<'_>) -> io::Result<()> {
    link.selected.check(params)?;
    if PalwCommittedOpeningV2::of(link.selected.native, params).ok_or_else(missing)?.committed_root() != link.header.palw_state_root {
        return Err(invalid());
    }
    check_body_root(params.crescendo_activation.is_active(link.header.daa_score), link.header, link.body)
}

fn check_body(crescendo: bool, at: Origin, header: &Header, body: &[Transaction], index: usize, tx: &Transaction) -> io::Result<()> {
    let signed = body.get(index).ok_or_else(missing)?;
    check_body_root(crescendo, header, body)?;
    if at.carrier != at.accepting
        || header.hash != at.accepting
        || at.parent == at.accepting
        || !header.direct_parents().contains(&at.parent)
        || !signed.id_is_current()
        || !tx.id_is_current()
        || hashing::tx::hash(signed) != hashing::tx::hash(tx)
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
#[derive(Clone, Copy)]
pub(crate) struct Opening<'a> {
    pub header: &'a Header,
    pub selected: &'a Prefix<'a>,
    pub policy: &'a Policy<'a>,
    pub window: Window,
    pub reserved: Reservations,
}

/// A private selected suffix may include quiet blocks. None of its carriers
/// are looked up in the ordinary UTXO acceptance log.
pub(crate) struct Link<'a> {
    pub header: &'a Header,
    pub selected: &'a Prefix<'a>,
    pub body: &'a [Transaction],
}

/// Independent history fields not recoverable from a block body. The
/// authenticated acceptance rows supply the ordinal and signed transaction.
pub(crate) struct Operation<'a> {
    pub window: Window,
    pub reserved: Reservations,
    pub policy: &'a Policy<'a>,
    pub median: u64,
    pub decision: Option<&'a FrozenDecision<'a>>,
}

pub(crate) struct Replay<'a, R = Original<'a>> {
    pub initial_policy: &'a Policy<'a>,
    pub base: &'a Prefix<'a>,
    pub branch: &'a [Link<'a>],
    pub registration: RegisteredHistory<'a>,
    pub owners: &'a [(Origin, &'a Transaction)],
    pub spends: &'a [(Origin, &'a Transaction)],
    /// In the same order as committee, owners and spends. Each entry opens
    /// its own selected state. No fallback to the latest funds or policy.
    pub originals: &'a [R],
    /// Handoff point immediately after activation, also for an idle owner.
    pub opening: Option<Opening<'a>>,
    pub tip: &'a Header,
    pub current: &'a Prefix<'a>,
}

impl<'a> Replay<'a, Operation<'a>> {
    /// Always rebuild funding from each historical walk, including the
    /// retained prefix before any append, repair, observation or undo.
    pub(crate) fn with_inputs<T>(
        &self,
        mut walk: impl FnMut(&Link<'_>) -> crate::errors::BlockProcessResult<()>,
        read: impl FnOnce(&Replay<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut accepted = self.registration.committee.iter().chain(self.owners).chain(self.spends);
        let mut data = self.originals.iter();
        let mut originals = Vec::new();
        for link in self.branch {
            if !link
                .body
                .iter()
                .skip(1)
                .any(|tx| kaspa_consensus_core::pq_accounts::native::recovery_fee::isolated_carrier(tx).is_some())
            {
                continue;
            }
            let &(at, _) = accepted.next().ok_or_else(missing)?;
            let meta = data.next().ok_or_else(missing)?;
            if at.accepting != link.header.hash || at.parent != link.selected.parent() || at.carrier != at.accepting {
                return Err(invalid());
            }
            originals.push(Original::capture(
                link,
                at.ordinal,
                meta.window,
                meta.reserved,
                meta.policy,
                meta.median,
                meta.decision,
                || walk(link),
            )?);
        }
        if accepted.next().is_some() || data.next().is_some() {
            return Err(invalid());
        }
        read(&Replay {
            base: self.base,
            initial_policy: self.initial_policy,
            branch: self.branch,
            registration: self.registration,
            owners: self.owners,
            spends: self.spends,
            originals: &originals,
            opening: self.opening,
            tip: self.tip,
            current: self.current,
        })
    }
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

mod writer;
pub(crate) use writer::{Outcome, Update, Writer};

impl Original<'_> {
    fn view<T>(
        &self,
        params: &Params,
        validator: &TransactionValidator,
        f: impl FnOnce(OriginalView<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let block = self.block();
        let funding = self.funding.reopen(self.body_index)?;
        f(OriginalView { validator, params, policy: self.policy, block: &block, funding: &funding, past_median_time: self.median })
    }
}

impl Replay<'_> {
    pub(crate) fn validate(&self, params: &Params) -> io::Result<()> {
        let input = self;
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
        self.check_branch(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{constants::TX_VERSION, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};

    #[test]
    fn private_replay_never_reinterprets_success_or_an_unrelated_native_refusal() {
        use crate::errors::RuleError::InvalidTransactionsInUtxoContext;
        assert!(check_refusal(Ok(()), 2).is_err());
        assert!(check_refusal(Err(InvalidTransactionsInUtxoContext(2, 2)), 2).is_err());
        assert!(check_refusal(Err(InvalidTransactionsInUtxoContext(1, 3)), 2).is_err());
        check_refusal(Err(InvalidTransactionsInUtxoContext(1, 2)), 2).unwrap();
    }

    #[test]
    fn quiet_private_replacement_cannot_hide_a_body_row_before_undo() {
        let h = Hash64::from_u64_word;
        let make = |byte| Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![byte]);
        let body = [make(1), make(2)];
        for crescendo in [false, true] {
            let mut header = Header::from_precomputed_hash(h(4), vec![h(1)]);
            header.hash_merkle_root =
                if crescendo { calc_hash_merkle_root(body.iter()) } else { calc_hash_merkle_root_pre_crescendo(body.iter()) };
            header.finalize();
            check_body_root(crescendo, &header, &body).unwrap();
            assert!(check_body_root(crescendo, &header, &body[..1]).is_err());
            assert!(check_body_root(crescendo, &header, &[make(1), make(3)]).is_err());
        }
    }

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
