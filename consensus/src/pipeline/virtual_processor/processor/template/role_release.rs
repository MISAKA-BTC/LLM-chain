//! Producer-only ROLE payment eligibility. A batch is identified by the
//! frozen qualification, independently of the three signers and fee input.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_role::RoleSource,
        rebootstrap::RecoveryPurpose::Role,
        release_batch_carrier::{COMMON_BATCH_TAG, assemble_successor_batch_at_point, common_batch_packets, matches_common_batch},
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

impl Window {
    // Resolve once per candidate before acquiring the virtual read guard.
    // A signed batch in a wallet or a mempool is never a selected receipt.
    pub(super) fn selected(
        params: &Params,
        state: &PalwChainStateV2,
        history: &dyn ConsensusApi,
        tip: Hash64,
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
                let Ok(bytes) = assemble_successor_batch_at_point(
                    params,
                    state,
                    Role,
                    freeze.block,
                    &rows,
                    Service::Release,
                    header.blue_score,
                    header.daa_score,
                ) else {
                    continue;
                };
                if bytes == tx.payload {
                    window.batch = Some(at);
                    return Some(window);
                }
            }
            let parent = history.get_selected_parent_hash(at).ok()?;
            if history.get_header_blue_score(parent).ok()? >= header.blue_score {
                return None;
            }
            child = Some(at);
            at = parent;
        }
        Some(window)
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
