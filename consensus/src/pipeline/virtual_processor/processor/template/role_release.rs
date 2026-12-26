//! Producer-only ROLE payment eligibility. A batch is identified by the
//! frozen qualification, independently of the three signers and fee input.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_role::{RoleSource, handover::generation::receipt},
        rebootstrap::RecoveryPurpose::Role,
        release_batch_carrier::{
            COMMON_BATCH_TAG, assemble_successor_batch_at_point, common_batch_packets, matches_common_batch, release_source_permits,
        },
        split_windows::Service,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

#[derive(Clone, Copy)]
pub(super) struct Window {
    round: Hash64,
    qualification: Hash64,
    freeze: Hash64,
    cut: Hash64,
    batch: Option<Hash64>,
}

fn context(packet: &[u8]) -> Option<(Hash64, Hash64, Hash64)> {
    let field = |start: usize| Some(Hash64::from_bytes(packet.get(start..start + 64)?.try_into().ok()?));
    Some((field(4)?, field(68)?, field(132)?))
}

// Only the candidate is a new edge of the selected parent. A paid release
// may be older than that parent, or share its DAA with the certificate.
struct Candidate {
    blue: u64,
    daa: u64,
    release: bool,
    certificate: bool,
}

impl Candidate {
    fn at(blue: u64, daa: u64, permits: impl Fn(Service, u64, u64) -> std::io::Result<bool>) -> Option<Self> {
        let release = permits(Service::Release, blue, daa).ok()?;
        let certificate = permits(Service::Certificate, blue, daa).ok()?;
        (release || certificate).then_some(Self { blue, daa, release, certificate })
    }

    // While only release is open, authenticate any prior batch for
    // duplicate suppression without admitting a premature certificate.
    fn matches_paid(&self, payload: &[u8], reopen: impl FnOnce(Service, u64, u64) -> std::io::Result<Vec<u8>>) -> Option<bool> {
        let service = if self.certificate { Service::Certificate } else { Service::Release };
        match reopen(service, self.blue, self.daa) {
            Ok(bytes) => Some(bytes == payload),
            // An invalid signature or noncanonical quorum cannot take the
            // slot. An unavailable local read cannot authorize repayment.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Some(false),
            Err(_) => None,
        }
    }

    fn eligible(&self, window: Window) -> Option<Window> {
        (if window.batch.is_some() { self.certificate } else { self.release }).then_some(window)
    }
}

impl Window {
    // Resolve once per candidate before acquiring the virtual read guard.
    // A signed batch in a wallet or a mempool is never a selected receipt.
    pub(super) fn selected(
        params: &Params,
        state: &PalwChainStateV2,
        history: &dyn ConsensusApi,
        tip: Hash64,
        blue: u64,
        daa: u64,
        accepted_tip: &[kaspa_consensus_core::tx::TransactionId],
    ) -> Option<Self> {
        let source @ RoleSource::Common(_) = RoleSource::selected(state).ok()?? else { return None };
        let schedule = source.schedule();
        if !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&daa) {
            return None;
        }
        let round = source.round();
        if state.tb1_common_role_assignment(round).ok()?.is_some() {
            return None;
        }
        let freeze = state.tb1_common_role_freeze(round).ok()??;
        let mut window = Self { round, qualification: freeze.qual_root, freeze: freeze.id(), cut: freeze.ready_cut, batch: None };
        use kaspa_consensus_core::palw_tb1::short_freeze::ReleaseAuthority;
        let anchor = match ReleaseAuthority::at_close(params, state, &source, Role, freeze.block, window.freeze).ok()? {
            ReleaseAuthority::ShortCertificate(certificate) => certificate,
            ReleaseAuthority::NativeFinality => freeze.block,
        };
        if tip != anchor && !history.is_chain_ancestor_of(anchor, tip).ok()? {
            return None;
        }
        let assignment = source.plan_id();
        let candidate = Candidate::at(blue, daa, |service, blue, daa| {
            Ok(receipt::permits(params, state, assignment, Role, service, blue, daa)?
                && state.tb1_service_permits_at(assignment, Role, service, blue, daa)?)
        })?;
        let mut at = tip;
        let mut child = None;
        while at != anchor {
            let header = history.get_header(at).ok()?;
            if header.daa_score < schedule.release_from_daa {
                break;
            }
            let body = history.get_block(at).ok()?;
            for tx in body.transactions.iter().filter(|t| {
                t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && !t.inputs.is_empty() && t.payload.starts_with(COMMON_BATCH_TAG)
            }) {
                if !matches_common_batch(&body, at, &tx.payload) {
                    continue;
                }
                let Ok(rows) = common_batch_packets(&tx.payload) else { continue };
                if !window.same_context(&rows) {
                    continue;
                }
                if let Some(next) = child {
                    let accepted = history.get_block_acceptance_data(next).ok()?;
                    if !accepted
                        .iter()
                        .any(|b| b.block_hash == at && b.accepted_transactions.iter().any(|e| e.transaction_id == tx.id()))
                    {
                        continue;
                    }
                } else if !accepted_tip.contains(&tx.id()) {
                    // Already carried on the tip, but payment is uncertain.
                    // Do not issue a second payment or a certificate.
                    return None;
                }
                // Check the original release window at its mined header.
                // Reopen its exact bytes at the live service point, as the
                // holder does in palw_tb1_reopen_release_batch.
                if !release_source_permits(history, state, Role, freeze.block, &header).ok()? {
                    continue;
                }
                if candidate.matches_paid(&tx.payload, |service, blue, daa| {
                    assemble_successor_batch_at_point(params, state, Role, freeze.block, &rows, service, blue, daa)
                })? {
                    window.batch = Some(at);
                    return candidate.eligible(window);
                }
            }
            let parent = history.get_selected_parent_hash(at).ok()?;
            if history.get_header_blue_score(parent).ok()? >= header.blue_score {
                return None;
            }
            child = Some(at);
            at = parent;
        }
        candidate.eligible(window)
    }

    fn same_context(&self, rows: &[Vec<u8>]) -> bool {
        (3..=4).contains(&rows.len()) && rows.iter().all(|row| context(row) == Some((self.round, self.qualification, self.freeze)))
    }

    fn reference(&self, body: &[u8]) -> bool {
        self.batch.is_some_and(|id| body.strip_prefix(self.cut.as_byte_slice()) == Some(id.as_byte_slice().as_slice()))
    }
}

pub(super) fn defer(tx: &Transaction, state: Option<&PalwChainStateV2>, window: Option<Window>) -> bool {
    if let Some(body) = tx.payload.strip_prefix(b"TB1CRA01") {
        return !window.is_some_and(|w| w.reference(body));
    }
    if !tx.payload.starts_with(COMMON_BATCH_TAG) {
        return false;
    }
    let Ok(rows) = common_batch_packets(&tx.payload) else { return true };
    let Some((round, _, _)) = rows.first().and_then(|p| context(p)) else { return true };
    if let Some(w) = window.filter(|w| w.round == round) {
        return w.batch.is_some() || !w.same_context(&rows);
    }
    // Do not apply a ROLE receipt to an independent EXEC or PANEL close.
    !state.is_some_and(|s| matches!(s.tb1_common_role_freeze(round), Ok(None)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_receipt_reopens_paid_batch_on_the_candidate_edge() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let unpaid = Window { round: id(1), qualification: id(2), freeze: id(3), cut: id(4), batch: None };
        let paid = Window { batch: Some(id(5)), ..unpaid };
        let payload = [b"TB1CRA01".as_slice(), paid.cut.as_byte_slice(), id(5).as_byte_slice()].concat();
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);

        // Release at 1487/743, accepted by 1488/743. The historical
        // header cannot pass the receipt calendar against this parent.
        let follows = |_: Service, blue: u64, daa: u64| Ok(blue > 1488 && daa >= 743);
        assert!(Candidate::at(1487, 743, follows).is_none());
        for (blue, daa) in [(1489, 744), (1489, 743), (1492, 744)] {
            let next = Candidate::at(blue, daa, follows).unwrap();
            assert_eq!(
                next.matches_paid(b"batch", |service, b, d| {
                    assert_eq!((service, b, d), (Service::Certificate, blue, daa));
                    Ok(b"batch".to_vec())
                }),
                Some(true)
            );
            assert!(!defer(&tx, None, next.eligible(paid)));
            assert!(defer(&tx, None, next.eligible(unpaid)));
            assert!(defer(&tx, None, next.eligible(Window { batch: Some(id(6)), ..paid })));
        }
    }

    #[test]
    fn role_split_windows_suppress_repayment_before_certificate_and_preserve_original_end() {
        use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryRound, split_windows::SplitWindows};
        let id = |n| Hash64::from_bytes([n; 64]);
        let rounds = std::array::from_fn(|_| RecoveryRound {
            vss_and_freeze_blue: [0; 6],
            release_from_daa: 733,
            deadline_exclusive_daa: 765,
            freeze_policy: id(1),
        });
        let windows = SplitWindows::from_rounds(&rounds).unwrap();
        let at = |daa| Candidate::at(1489, daa, |service, _, score| Ok(windows.permits(Role, service, score)));
        let unpaid = Window { round: id(1), qualification: id(2), freeze: id(3), cut: id(4), batch: None };
        let paid = Window { batch: Some(id(5)), ..unpaid };
        let release = at(743).unwrap();
        assert_eq!(
            release.matches_paid(b"batch", |service, b, d| {
                assert_eq!((service, b, d), (Service::Release, 1489, 743));
                Ok(b"batch".to_vec())
            }),
            Some(true)
        );
        assert!(release.eligible(unpaid).is_some());
        assert!(release.eligible(paid).is_none());
        for daa in [744, 753] {
            let certificate = at(daa).unwrap();
            assert!(certificate.eligible(unpaid).is_none());
            assert!(certificate.eligible(paid).is_some());
        }
        assert!(at(754).is_none());
        assert!(at(765).is_none());
    }

    #[test]
    fn role_paid_batch_distinguishes_bad_evidence_from_unavailable_state() {
        use std::io::ErrorKind;
        let candidate = Candidate::at(1489, 744, |_, _, _| Ok(true)).unwrap();
        let failed = |kind: ErrorKind| candidate.matches_paid(b"batch", |_, _, _| Err(kind.into()));
        assert_eq!(failed(ErrorKind::InvalidData), Some(false));
        assert_eq!(candidate.matches_paid(b"batch", |_, _, _| Ok(b"other".to_vec())), Some(false));
        assert_eq!(failed(ErrorKind::WouldBlock), None);
        assert_eq!(failed(ErrorKind::NotFound), None);
        assert!(Candidate::at(1489, 744, |_, _, _| Err(ErrorKind::WouldBlock.into())).is_none());
    }

    #[test]
    fn role_payment_identity_survives_quorum_change_and_follows_selected_batch() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let mut w = Window { round: id(1), qualification: id(2), freeze: id(3), cut: id(4), batch: None };
        let row = |seat| {
            [64u32.to_be_bytes().as_slice(), id(1).as_byte_slice(), id(2).as_byte_slice(), id(3).as_byte_slice(), &[seat]].concat()
        };
        assert!(w.same_context(&[row(0), row(1), row(2)]));
        assert!(w.same_context(&[row(0), row(1), row(3)]));
        assert!(!w.same_context(&[row(1), row(2)]));
        for offset in [4, 68, 132] {
            let mut changed = row(3);
            changed[offset] ^= 1;
            assert!(!w.same_context(&[row(0), row(1), changed]));
        }
        let body = [id(4).as_byte_slice().as_slice(), id(5).as_byte_slice()].concat();
        assert!(!w.reference(&body));
        w.batch = Some(id(5));
        assert!(w.reference(&body));
        w.batch = Some(id(6));
        assert!(!w.reference(&body));
    }
}
