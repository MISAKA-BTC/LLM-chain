//! Local, opportunistic service for the four elected ROLE seats. The pool
//! index is a hint only. All authority comes from this prepared parent.
use super::VirtualStateProcessor;
use kaspa_consensus_core::{
    Hash64,
    block::TemplateTransactionSelectorFactory,
    palw_fast_final600::offer,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_keys::{self, CommonDutyKeyBinding},
        common_role::{RoleSource, funded, intent},
        split_contract,
    },
    pq_accounts::auth_limits::Block as AuthBlock,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};
use std::sync::Arc;

pub(super) struct Candidate {
    pub tx: Arc<Transaction>,
    pub assignment: Hash64,
    pub seat: u8,
    pub bond: TransactionOutpoint,
}

// Only fresh intake may give way. A withdrawal, ongoing work, evidence,
// another assignment or an unknown lifecycle contract keeps its place.
pub(super) fn can_yield(tx: &Transaction, assignment: Hash64) -> bool {
    tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.payload.starts_with(intent::JOIN)
        || offer::is_payload(&tx.payload)
        || funded::elected_key_hint(tx).is_some_and(|key| key.assignment == assignment)
}

pub(super) fn spends(tx: &Transaction, bond: TransactionOutpoint) -> bool {
    tx.inputs.iter().any(|input| input.previous_outpoint == bond)
}

// All four seats and their alternates share one local copy of the prepared
// prefix. Once verification starts, even a rejected hint consumes that
// allowance. The final selector reserves its actual batch independently.
fn check_warm_binding(meter: &mut Option<AuthBlock>, tx: &Transaction, verify: impl FnOnce() -> bool) -> bool {
    if let Some(meter) = meter
        && meter.reserve_native(tx).is_err()
    {
        return false;
    }
    verify()
}

impl VirtualStateProcessor {
    // Never call from under virtual_read. A scheduled proposal can need the
    // original selected election state, even for an otherwise current key.
    pub(super) fn warm_elected_keys(
        &self,
        factory: &dyn TemplateTransactionSelectorFactory,
        state: &PalwChainStateV2,
        tip: Hash64,
        daa: u64,
        blue: u64,
        mut auth_prefix: Option<AuthBlock>,
    ) -> Vec<Candidate> {
        let params = &self.native_redemption_params_v33;
        let mut ready = Vec::new();
        if !funded::active(params, daa)
            || !params.palw_tb1_common_roles_active_at(daa)
            || state.last_point().is_none_or(|point| point.block != tip)
        {
            return ready;
        }
        let Ok(Some(source @ RoleSource::Common(_))) = RoleSource::selected(state) else { return ready };
        let round = source.round();
        let Ok(Some(elected)) = state.tb1_common_role_assignment(round) else { return ready };
        let assignment = elected.freeze;
        if elected.round != round || elected.block == Hash64::default() || !matches!(state.tb1_role_key_lock(assignment), Ok(Some(_)))
        {
            return ready;
        }
        let Ok(proposal) = state.tb1_successor_proposal(assignment) else { return ready };
        let origin = proposal.map_or(elected.block, |p| p.source_parent);
        let network = self.palw_network_domain_v2();
        let scheduled = std::cell::LazyCell::new(|| {
            split_contract::active(params, daa)
                && self.with_carrier_history(state, |history| split_contract::on_held_history(params, history, tip)).unwrap_or(false)
        });

        // Rotate the first seat on Blue progress. Do not charge an already
        // registered seat or let a missing peer hold the other three.
        for offset in 0..4u8 {
            let seat = ((blue % 4) as u8 + offset) % 4;
            if !matches!(state.tb1_common_key_point(assignment, seat), Ok(None))
                || !matches!(state.tb1_common_duty_keys(assignment, seat), Ok(None))
            {
                continue;
            }
            for tx in factory.elected_key_candidates(assignment, seat).into_iter().take(2) {
                let Some(key) = funded::elected_key_hint(&tx) else { continue };
                let selected = &elected.seats[usize::from(seat)];
                if key.assignment != assignment
                    || key.seat != seat
                    || key.operator != selected.operator
                    || key.bond != selected.bond
                    || spends(&tx, key.bond.0)
                    || key.check_selection(state, network, daa).is_err()
                {
                    continue;
                }
                // Untrusted pool hints cannot choose an arbitrary historical
                // lookup. Recheck the entire proposal and signatures below.
                let schedule = tx.payload.starts_with(common_keys::SCHEDULE_TAG);
                if schedule
                    && !matches!(CommonDutyKeyBinding::schedule_proposal(&tx.payload),
                        Ok(Some(p)) if p.source_parent == origin)
                {
                    continue;
                }
                if check_warm_binding(&mut auth_prefix, &tx, || {
                    (!schedule || *scheduled) && self.tb1_verify_key_binding_at(&tx.payload, state, network, daa).is_ok()
                }) {
                    ready.push(Candidate { tx, assignment, seat, bond: key.bond.0 });
                }
            }
        }
        ready
    }
}

impl Candidate {
    // The elected selector must put the exact, still funded control first.
    // The ordinary conflict filter handles other lifecycle rows and refills.
    pub(super) fn heads(&self, batch: &[Transaction]) -> bool {
        batch.first() == Some(self.tx.as_ref()) && batch.iter().skip(1).all(|tx| tx.id() != self.tx.id() && !spends(tx, self.bond))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        coinbase::MOE2_EXEC_AWARD_MARKER_TAG, palw_state_v2::PalwBondKeyV2, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput,
    };

    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn control(wire: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, wire)
    }

    // Deliberately unsigned. Only the local selector boundaries are exercised.
    fn key(tag: &[u8; 8], seat: u8) -> Transaction {
        let row = CommonDutyKeyBinding {
            network: id(1),
            assignment: id(2),
            operator: id(3),
            bond: PalwBondKeyV2(TransactionOutpoint::new(id(4), 0)),
            seat,
            signing_key: [9; 2592],
            channels: [id(5), id(6), id(7)],
        };
        let mut wire = tag.to_vec();
        wire.extend_from_slice(&borsh::to_vec(&row).unwrap());
        wire.resize(if tag == common_keys::SCHEDULE_TAG { common_keys::SCHEDULE_PAYLOAD_LEN } else { common_keys::PAYLOAD_LEN }, 0);
        control(wire)
    }

    #[test]
    fn warm_keys_share_one_prefix_before_history_and_failed_bindings_do_not_refund() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Scheme};
        let first = key(common_keys::TAG, 0);
        let alternate = key(common_keys::SCHEDULE_TAG, 3);
        let cost = Scheme::MlDsa87.cost().times(5).unwrap();
        let groups = BLOCK_MAX.auth_bytes / cost.auth_bytes;
        let mut prefix = AuthBlock::default();
        for _ in 0..groups - 1 {
            prefix.reserve_native(&first).unwrap();
        }
        let mut warm = Some(prefix.clone());
        let mut opened = false;
        assert!(!check_warm_binding(&mut warm, &alternate, || {
            opened = true;
            false
        }));
        assert!(opened);
        assert_eq!(warm.as_ref().unwrap().used(), cost.times(groups).unwrap());
        assert!(!check_warm_binding(&mut warm, &first, || panic!("overfull warmup opened another seat")));
        assert_eq!(prefix.used(), cost.times(groups - 1).unwrap());
        assert!(check_warm_binding(&mut None, &first, || true));
    }

    #[test]
    fn malformed_warm_key_does_not_consume_the_next_candidate_allowance() {
        let mut warm = Some(AuthBlock::default());
        let mut malformed = key(common_keys::SCHEDULE_TAG, 2);
        malformed.payload.pop();
        assert!(!check_warm_binding(&mut warm, &malformed, || panic!("malformed candidate opened history")));
        assert_eq!(warm.as_ref().unwrap().used().checks, 0);
        assert!(check_warm_binding(&mut warm, &key(common_keys::TAG, 2), || true));
        assert_eq!(warm.unwrap().used().checks, 5);
    }

    #[test]
    fn new_jobs_and_joins_can_wait_but_signed_work_and_withdrawals_cannot() {
        for tag in [offer::TAG, offer::REVIEW_TAG, intent::JOIN] {
            assert!(can_yield(&control(tag.to_vec()), id(2)));
        }
        for tag in [intent::WITHDRAW, common_keys::TAG, b"TB1CRF01", b"unknown!"] {
            assert!(!can_yield(&control(tag.to_vec()), id(2)));
        }
        for tag in [common_keys::TAG, common_keys::SCHEDULE_TAG] {
            let tx = key(tag, 3);
            assert!(can_yield(&tx, id(2)));
            assert!(!can_yield(&tx, id(22)));
            assert!(!can_yield(&key(tag, 4), id(2)));
            let mut truncated = tx;
            truncated.payload.pop();
            assert!(funded::elected_key_hint(&truncated).is_none());
        }
    }

    #[test]
    fn alternative_requires_the_exact_head_and_unspent_bond() {
        let tx = key(common_keys::TAG, 1);
        let candidate = Candidate { tx: Arc::new(tx.clone()), assignment: id(2), seat: 1, bond: TransactionOutpoint::new(id(4), 0) };
        let debit = |n| {
            Transaction::new(
                0,
                vec![TransactionInput::new(TransactionOutpoint::new(id(4), n), vec![], 0, 0)],
                vec![],
                0,
                SUBNETWORK_ID_NATIVE,
                0,
                vec![],
            )
        };
        assert!(candidate.heads(&[tx.clone(), debit(1)]));
        assert!(!candidate.heads(&[debit(1), tx.clone()]));
        assert!(!candidate.heads(&[tx.clone(), debit(0)]));
        assert!(!candidate.heads(&[tx.clone(), tx.clone()]));
        assert!(!candidate.heads(&[]));
        tx.set_mass(99);
        assert_eq!(candidate.tx.id(), tx.id());
        assert!(!candidate.heads(&[tx]));
    }

    #[test]
    fn dedicated_coinbase_markers_are_never_vacant() {
        assert!(funded::marker_available(&[]));
        assert!(funded::marker_available(b"local producer"));
        assert!(!funded::marker_available(&[8; 64]));
        assert!(!funded::marker_available(MOE2_EXEC_AWARD_MARKER_TAG));
        let mut award = MOE2_EXEC_AWARD_MARKER_TAG.to_vec();
        award.extend_from_slice(&[7; 64]);
        assert!(!funded::marker_available(&award));
    }
}
