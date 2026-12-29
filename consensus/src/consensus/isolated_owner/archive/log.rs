//! Host-side projection of the independently selected direct transaction
//! log. There is no decoder for a peer message or for the local repair DB.
//! An authenticated log supplies both complete signed sequences. Neither
//! the private ordinal nor the physical position is a caller-supplied hint.
use super::*;

pub struct DirectPage<'a> {
    pub header: &'a Header,
    pub parent: &'a Prefix<'a>,
    pub after: &'a Prefix<'a>,
    pub body: &'a [Transaction],
    /// The complete original direct order, never a filtered recovery list.
    pub accepted: &'a [Transaction],
    pub window: Window,
    pub reserved: Reservations,
    pub policy: &'a Policy<'a>,
    /// Exactly one walk per paid page. A quiet page has no walk or decision.
    pub walk: Option<DirectWalk<'a>>,
}

#[derive(Clone, Copy)]
pub struct DirectWalk<'a> {
    pub decision: Option<&'a FrozenDecision<'a>>,
    pub median: u64,
    pub dag: &'a GhostdagData,
    pub order: Option<&'a EffectiveAcceptanceOrder>,
    pub coins: &'a UtxoCollection,
    pub bonds: &'a ActiveBondView,
    pub non_daa: &'a BlockHashSet,
}

pub struct DirectBranch<'a> {
    pub stamp: Stamp,
    pub base: &'a Prefix<'a>,
    pub initial: &'a Policy<'a>,
    pub registration: &'a Registration<'a>,
    pub pages: &'a [DirectPage<'a>],
    /// The authenticated opening can occur on a quiet page.
    pub opening: Option<Hash64>,
}

pub struct SelectedLog<'a> {
    pub live: DirectBranch<'a>,
    pub retired: Option<DirectBranch<'a>>,
}

pub enum Source<'n, 'a> {
    Indexed(&'n RwLock<Selection<'a>>),
    Original(&'n RwLock<SelectedLog<'a>>),
}

impl<'n, 'a> From<&'n RwLock<Selection<'a>>> for Source<'n, 'a> {
    fn from(value: &'n RwLock<Selection<'a>>) -> Self {
        Self::Indexed(value)
    }
}

impl<'n, 'a> From<&'n RwLock<SelectedLog<'a>>> for Source<'n, 'a> {
    fn from(value: &'n RwLock<SelectedLog<'a>>) -> Self {
        Self::Original(value)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Enroll,
    Resume,
}

impl Consensus {
    /// Private host startup and restart. Return the same exclusive writer
    /// for subsequent publication changes. A missing store on restart is
    /// never an instruction to enroll, even with a complete signed log.
    pub fn mount_private_owner<'n, 'a: 'n>(
        &'n self,
        db: Arc<DB>,
        log: &'n RwLock<SelectedLog<'a>>,
        limits: Limits,
        expected: Stamp,
        start: Start,
        max_writes: usize,
        wallet_directory: Option<&Path>,
    ) -> io::Result<(Host<'n, 'a>, ResultPage)> {
        let mut host = self.open_private_owner(db, log, limits)?;
        let observed = host.drive(expected, start, max_writes, wallet_directory)?;
        Ok((host, observed))
    }
}

fn carrier(sequence: &[Transaction]) -> io::Result<Option<(usize, &Transaction)>> {
    let mut found = None;
    for (index, tx) in sequence.iter().enumerate() {
        if !tx.id_is_current() {
            return Err(conflict());
        }
        if let Some(kind) = isolated_carrier(tx) {
            if !kind.uses_v2_funds() || found.is_some() {
                return Err(conflict());
            }
            found = Some((index, tx));
        }
    }
    Ok(found)
}

pub(in crate::consensus::isolated_owner) fn position(
    body: &[Transaction],
    accepted: &[Transaction],
) -> io::Result<Option<(usize, u32)>> {
    match (carrier(body)?, carrier(accepted)?) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => Err(missing()),
        (Some((index, physical)), Some((ordinal, original))) => {
            if index == 0 || hashing::tx::hash(physical) != hashing::tx::hash(original) {
                return Err(conflict());
            }
            Ok(Some((index, ordinal.try_into().map_err(|_| conflict())?)))
        }
    }
}

struct IndexedPage {
    slot: Option<(usize, u32)>,
    order: Vec<Hash64>,
}

impl DirectBranch<'_> {
    fn index(&self, anchor: &Header, limits: &Limits) -> io::Result<Vec<IndexedPage>> {
        if self.pages.len() > limits.pages {
            return Err(missing());
        }
        if anchor.hash != self.base.parent() || anchor.daa_score != self.base.daa || hashing::header::hash(anchor) != anchor.hash {
            return Err(conflict());
        }
        let mut transactions = limits.transactions;
        let mut result = Vec::new();
        reserve(&mut result, self.pages.len())?;
        for page in self.pages {
            charge(&mut transactions, page.body.len())?;
            charge(&mut transactions, page.accepted.len())?;
            let slot = position(page.body, page.accepted)?;
            match (slot, &page.walk) {
                (Some(_), None) => return Err(missing()),
                (None, Some(_)) => return Err(conflict()),
                _ => (),
            }
            let mut order = Vec::new();
            if slot.is_some() {
                reserve(&mut order, page.accepted.len())?;
                order.extend(page.accepted.iter().map(hashing::tx::hash));
            }
            result.push(IndexedPage { slot, order });
        }
        Ok(result)
    }

    fn project<'s>(&'s self, index: &'s [IndexedPage]) -> io::Result<Vec<Page<'s>>> {
        if index.len() != self.pages.len() {
            return Err(missing());
        }
        let mut pages = Vec::new();
        reserve(&mut pages, self.pages.len())?;
        for (row, record) in self.pages.iter().zip(index) {
            let entry = if let Some((body_index, ordinal)) = record.slot {
                let walk = row.walk.as_ref().ok_or_else(missing)?;
                Some(Entry {
                    accepting: row.header.hash,
                    parent: row.parent.parent(),
                    ordinal,
                    body_index,
                    original: row.accepted.get(ordinal as usize).ok_or_else(missing)?,
                    accepted_hashes: &record.order,
                    decision: walk.decision,
                    median: walk.median,
                    native: NativeView {
                        parent: row.parent.parent(),
                        accepting: row.header.hash,
                        dag: walk.dag,
                        order: walk.order,
                        coins: walk.coins,
                        bonds: walk.bonds,
                        non_daa: walk.non_daa,
                    },
                })
            } else {
                None
            };
            pages.push(Page {
                header: row.header,
                parent: row.parent,
                after: row.after,
                body: row.body,
                entry,
                window: row.window,
                reserved: row.reserved,
                policy: row.policy,
            });
        }
        Ok(pages)
    }

    fn archive<'s>(&'s self, anchor: &'s Header, pages: &'s [Page<'s>]) -> Archive<'s> {
        let (tip, current) = pages.last().map_or((anchor, self.base), |p| (p.header, p.after));
        Archive { base: self.base, initial: self.initial, registration: self.registration, pages, opening: self.opening, tip, current }
    }
}

impl Source<'_, '_> {
    /// Keep the external lease through the native publication check,
    /// synchronous commit and notification. Reacquire it after every write.
    pub(super) fn read<T>(
        &self,
        node: &Consensus,
        expected: Stamp,
        limits: &Limits,
        last: Option<Hash64>,
        consume: impl FnOnce(&Selection<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        match self {
            Self::Indexed(lock) => {
                let lease = lock.try_read().ok_or_else(missing)?;
                if lease.live.stamp != expected || lease.live.archive.pages.len() > limits.pages {
                    return Err(missing());
                }
                consume(&lease)
            }
            Self::Original(lock) => {
                let log = lock.try_read().ok_or_else(missing)?;
                if log.live.stamp != expected {
                    return Err(missing());
                }
                let anchor = node.get_header(log.live.base.parent()).map_err(|_| missing())?;
                let index = log.live.index(&anchor, limits)?;
                let pages = log.live.project(&index)?;
                let archive = log.live.archive(&anchor, &pages);
                let live = Cut { stamp: log.live.stamp, archive: &archive };
                if let Some(old) = &log.retired
                    && last.is_some_and(|id| !pages.iter().any(|p| p.entry.as_ref().is_some_and(|e| e.accepting == id)))
                {
                    let old_index = old.index(&anchor, limits)?;
                    let old_pages = old.project(&old_index)?;
                    let old_archive = old.archive(&anchor, &old_pages);
                    let retired = Some(Cut { stamp: old.stamp, archive: &old_archive });
                    consume(&Selection { live, retired })
                } else {
                    consume(&Selection { live, retired: None })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        pq_accounts::native::recovery_fee::transport_v2,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };

    fn candidate(byte: u8) -> Transaction {
        let id = Hash64::from_u64_word(18);
        let mut fee = transport_v2::FEE_TAG.to_vec();
        fee.resize(32_480, byte);
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(TransactionOutpoint::new(id, 0), fee, u64::MAX, 1)],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            transport_v2::apply_payload(id, 7),
        )
    }

    #[test]
    fn private_log_projects_only_the_same_signed_carrier_in_both_orders() {
        let ordinary = || Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![1]);
        let body = [ordinary(), ordinary(), candidate(0)];
        assert_eq!(position(&body, &[candidate(0), ordinary()]).unwrap(), Some((2, 0)));
        assert_eq!(position(&body[..2], &[ordinary()]).unwrap(), None);
        assert_eq!(position(&body, &[ordinary()]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(position(&body[..2], &[candidate(0)]).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(position(&body, &[candidate(1)]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(position(&body, &[candidate(0), candidate(0)]).is_err());
        assert!(position(&[ordinary(), candidate(0), candidate(0)], &[candidate(0)]).is_err());
        assert!(position(&[candidate(0)], &[candidate(0)]).is_err());
    }

    #[test]
    fn private_mount_enrolls_once_and_rereads_even_the_last_permitted_write() {
        for start in [Start::Enroll, Start::Resume] {
            let mut seen = Vec::new();
            let outcome = drive_pages(start, 2, |request, writable| {
                seen.push((request, writable));
                Ok(ResultPage::Stored)
            })
            .unwrap();
            assert!(matches!(outcome, ResultPage::Stored));
            assert_eq!(seen, [((start == Start::Enroll).then_some(Request::Enroll), true), (None, true), (None, false)]);
        }
        assert!(drive_pages(Start::Resume, 0, |_, _| panic!()).is_err());
        let mut visits = 0;
        let result = drive_pages(Start::Enroll, 1, |_, writable| {
            visits += 1;
            if writable { Ok(ResultPage::Stored) } else { Err(missing()) }
        });
        assert_eq!(visits, 2);
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    }

    #[test]
    fn private_mount_rejects_regression_and_same_generation_replacement() {
        let h = Hash64::from_u64_word;
        let original = Stamp { generation: 2, tip: h(2), root: h(3), daa: 4 };
        let mut seen = None;
        observe_stamp(&mut seen, original).unwrap();
        observe_stamp(&mut seen, original).unwrap();
        for change in [Stamp { root: h(4), ..original }, Stamp { tip: h(5), ..original }, Stamp { daa: 5, ..original }] {
            assert_eq!(observe_stamp(&mut seen, change).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        observe_stamp(&mut seen, Stamp { generation: 3, tip: h(6), ..original }).unwrap();
        observe_stamp(&mut seen, Stamp { generation: 4, ..original }).unwrap();
        assert_eq!(observe_stamp(&mut seen, original).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(seen.unwrap().generation, 4);
    }
}
