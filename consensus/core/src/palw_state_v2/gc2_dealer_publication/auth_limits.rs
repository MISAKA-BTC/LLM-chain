//! Upper bound of signature checks reopened by prepare_candidate_gc2_stage.
//! The static carrier (including input scripts) has a separate reservation.
//! Never infer approval from the number of rows or permit a partial stage.
use super::{economic_snapshot, invalid, owner, payment::BudgetCursor, record};
use crate::{config::params::Params, palw_state_v2::PalwChainStateV2, palw_tb1::vss_public::gc2::Gc2VssStage, tx::Transaction};
use crate::{palw_gc2::panel_v2::ENROLLMENT_CHECKS_V2, palw_state_v2::gc2_dealer_funding::StageWindow};
use std::io;

const ORIGIN: u64 = 5 + 8; // PLAN dealers+sponsor, DEAL dealer+owner for each seat

// At four dealers with f=1, three qualified dealers each need three
// Ready votes. apply_payload verifies each paid Ready at its original
// position; with_qualification invokes resolve_set on these rows again.
// With no complaints, these are the fewest checks for a successful cut.
pub(crate) const MINIMUM_QUALIFICATION_CHECKS: u64 = ORIGIN + 2 * 3 * 3;

// Count through the qualification cut. The three earlier freeze votes
// are reopened only by publication, not the current Consent carrier.
fn reopened(kind: u8, units: [u16; 7]) -> io::Result<u64> {
    let (through, extra) = match kind {
        // authenticate_public_carrier checks a current broadcast once
        // directly (static) and once inside PublicTranscript::apply.
        0..=2 => (usize::from(kind), 1),
        3 => (3, 0),
        // Each paid Ready is checked at apply_payload and resolve_set.
        // A valid qualification needs at least 3 x 3 Ready. With ORIGIN
        // this already exceeds the transaction byte limit before any
        // frozen panel or certificate could be opened.
        record::PREPARATION | record::CLOSE | record::CONSENT => (4, u64::from(units[3])),
        // Publication also reopens the three earlier freeze votes.
        // Keep the real paid history when larger than the quorum floor.
        record::BATCH | record::CERTIFICATE => {
            let paid = reopened(record::PREPARATION, units)?;
            return Ok(paid.max(MINIMUM_QUALIFICATION_CHECKS) + 3);
        }
        _ => return Err(invalid("unknown GC2 dealer stage")),
    };
    // Input units are u16 and there are at most four earlier phases.
    Ok(ORIGIN + extra + units[..through].iter().copied().map(u64::from).sum::<u64>())
}

// The relay has a different call graph from prepare_candidate_gc2_stage.
// relay_funded_stage opens the PLAN and DEAL first. The reference,
// freeze_statement and with_publication helpers each open them AGAIN.
// Those two walks alone exceed the transaction allowance, including for
// an invalid reference with no paid Ready rows yet.
fn relay_reopened(kind: u8, selected: Option<Gc2VssStage>, units: [u16; 7]) -> io::Result<Option<u64>> {
    if kind == record::CLOSE {
        // reference_payload selects the Claim by its receipt, without
        // running the candidate's qualification or panel freeze.
        return Ok(Some(2 * ORIGIN));
    }
    if kind >= record::PREPARATION {
        // Certificate nests with_publication inside reference_payload.
        let extra = if kind == record::CERTIFICATE { 2 * ORIGIN } else { ORIGIN };
        return reopened(kind, units)?.checked_add(extra).map(Some).ok_or_else(|| invalid("GC2 relay work overflow"));
    }
    // stage_funding_at walks the selected parent's phase, not the
    // untrusted packet's tag. A stale phase could otherwise cause a
    // longer history read before authenticate_public_carrier drops it.
    let phase = match selected {
        Some(Gc2VssStage::Complaint) => 0,
        Some(Gc2VssStage::Reveal) => 1,
        Some(Gc2VssStage::Consistent) => 2,
        Some(Gc2VssStage::Ready) => 3,
        _ => return Ok(None),
    };
    if kind != phase {
        return Ok(None);
    }
    reopened(phase, units).map(Some)
}

// prepare_gc2_panel_freeze opens the Original owner, one selected G14
// reply, then gc2_panel_population_checked_v2 checks every enrollment.
// For Consent and publication this is the *historical* close parent.
// Never substitute today's shorter roster, or open expensive historical
// bodies merely to refine a quote that already cannot fit TX_MAX.
// visit_route enforces the original profile maximum before each callback.
fn after_qualification(kind: u8, relay: bool, population_limit: u32, payload: &[u8]) -> io::Result<u64> {
    if kind < record::CLOSE || (relay && kind == record::CLOSE) {
        return Ok(0);
    }
    let releases = match kind {
        record::CLOSE | record::CONSENT => 0,
        record::BATCH => {
            // Static TB1REL01 work covers one pass over the current
            // holders. verify_sponsor_batch stops there. The candidate's
            // explicit checks are followed by Tb1ReleaseSet::new.
            let n = payload
                .strip_prefix(b"TB1REL01")
                .and_then(|bytes| bytes.first_chunk::<4>())
                .map(|count| u32::from_be_bytes(*count))
                .filter(|n| (3..=4).contains(n))
                .ok_or_else(|| invalid("GC2 release batch must have three or four holders"))?;
            if relay { 0 } else { u64::from(n) }
        }
        // No signatures on this reference itself. Candidate marker and
        // verify_candidate_release each open the paid batch once. Relay
        // instead runs candidate_batch_marker (explicit + ReleaseSet).
        // The retained marker does not encode the quorum size. Use the
        // four-holder maximum on both walks, including template pricing.
        record::CERTIFICATE => 2 * 4,
        _ => return Err(invalid("unknown GC2 freeze stage")),
    };
    // The population limit is u32, all other terms are fixed small constants.
    Ok(1 + 1 + u64::from(population_limit) * ENROLLMENT_CHECKS_V2 + releases)
}

// The VSS transcript is built at acceptance, not at transmission.
// Fixed windows use both DAA edges. Event windows use (previous, end]
// in blue score and only the original DAA deadline. A fixed calendar
// can have a higher actual blue cut, which only reduces its work.
fn in_replay_window(window: StageWindow, daa: u64, blue: u64, exchange: u64, event: Option<(u64, u64)>) -> bool {
    blue > exchange
        && daa <= window.deadline_daa
        && match event {
            Some((previous, end)) => previous < blue && blue <= end,
            None => window.earliest_daa <= daa,
        }
}

impl PalwChainStateV2 {
    /// On delayed acceptance call this on the authenticated parent of the
    /// original source. Later payments must not change the replay budget.
    pub fn gc2_dealer_rechecks_v1(&self, params: &Params, tx: &Transaction) -> io::Result<Option<u64>> {
        self.gc2_stage_checks(params, tx, false)
    }

    /// Only for relay_funded_stage on the exact live parent. This is
    /// independent of later template, source and delayed reservations.
    pub fn gc2_dealer_relay_rechecks_v1(&self, params: &Params, tx: &Transaction) -> io::Result<Option<u64>> {
        self.gc2_stage_checks(params, tx, true)
    }

    fn gc2_stage_checks(&self, params: &Params, tx: &Transaction, relay: bool) -> io::Result<Option<u64>> {
        let point = self.last_point().ok_or_else(|| super::pending("missing GC2 publication parent"))?;
        let Some((context, kind)) = owner::context_for(params, self, point.block, tx)? else { return Ok(None) };
        let route = self.kernel_route.as_ref().ok_or_else(|| super::pending("missing GC2 publication state"))?;
        let cursor = BudgetCursor::read(self, route, context.terms().reservation)?;
        if cursor.units.iter().zip(&context.policy().stage).any(|(used, stage)| *used > stage.units) {
            return Err(invalid("GC2 accepted service count exceeds original plan"));
        }
        // Reconstruct service counts from the same bounded payment chain
        // as snapshot validation. The cursor alone includes payments
        // accepted too late for the original VSS read and navigation rows.
        let mut units = [0u16; 7];
        if cursor.last.is_some() && kind != 0 {
            let terms = context.terms();
            let grant = context.grant();
            let events = if context.event_calendar() {
                Some(self.gc2_event_stage_state(terms.reservation)?.ok_or_else(|| super::pending("missing GC2 event cuts"))?)
            } else {
                None
            };
            economic_snapshot::visit_chain(route, terms.reservation, &cursor, |payment| {
                let at = payment.accepted_at();
                if payment.profile != context.profile().id()
                    || payment.slot() != grant.round.slot
                    || payment.budget != terms.payment_budget
                    || at.blue_score > point.blue_score
                    || at.daa_score > point.daa_score
                {
                    return Err(invalid("GC2 paid VSS action differs from its selected contract"));
                }
                let phase = payment.stage();
                if phase >= usize::from(kind.min(4)) {
                    return Ok(());
                }
                let exchange = grant.exchange_until_blue;
                let event = events.as_ref().map(|cuts| {
                    let previous = phase.checked_sub(1).and_then(|i| cuts.closed[i]).map_or(exchange, |p| p.blue_score);
                    (previous, cuts.closed[phase].map_or(u64::MAX, |p| p.blue_score))
                });
                if in_replay_window(terms.stages[phase], at.daa_score, at.blue_score, exchange, event)
                    && record::paid_vss_action(
                        self,
                        at.block,
                        payment.source_block(),
                        payment.transaction_id(),
                        grant.round.slot,
                        terms.reservation,
                        payment.stage,
                    )?
                {
                    units[phase] = units[phase].checked_add(1).ok_or_else(|| invalid("GC2 paid VSS count overflow"))?;
                }
                Ok(())
            })
            .map_err(super::pending)?;
        }
        let before = if relay {
            let phase =
                if kind < record::PREPARATION { context.public_vss_stage(self, point.blue_score, point.daa_score)? } else { None };
            relay_reopened(kind, phase, units)?
        } else {
            Some(reopened(kind, units)?)
        };
        let Some(before) = before else { return Ok(None) };
        let maximum = context.profile().manifest().certification.max_population;
        let after = after_qualification(kind, relay, maximum, &tx.payload)?;
        before.checked_add(after).map(Some).ok_or_else(|| invalid("GC2 qualification work overflow"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::auth_limits::{Scheme, TX_MAX};

    #[test]
    fn replay_counts_paid_acceptance_at_the_original_event_or_fixed_cut() {
        let window = StageWindow { earliest_daa: 70, deadline_daa: 80 };
        for (daa, included) in [(69, false), (70, true), (80, true), (81, false)] {
            assert_eq!(in_replay_window(window, daa, 15, 10, None), included);
        }
        let event = Some((14, 16));
        assert!(!in_replay_window(window, 75, 14, 10, event));
        assert!(in_replay_window(window, 69, 15, 10, event));
        assert!(in_replay_window(window, 80, 16, 10, event));
        assert!(!in_replay_window(window, 81, 16, 10, event));
        assert!(!in_replay_window(window, 75, 17, 10, event));
        assert!(!in_replay_window(window, 75, 10, 10, None));
        let paid = [1, 1, 4, 12, 3, 1, 0];
        for kind in [record::BATCH, record::CERTIFICATE] {
            assert_eq!(reopened(kind, paid).unwrap(), ORIGIN + 6 + 2 * 12 + 3);
            assert_eq!(reopened(kind, [0; 7]).unwrap(), MINIMUM_QUALIFICATION_CHECKS + 3);
        }
    }

    #[test]
    fn funded_relay_uses_the_selected_phase_and_reopens_the_origin_for_references() {
        let phases = [Gc2VssStage::Complaint, Gc2VssStage::Reveal, Gc2VssStage::Consistent, Gc2VssStage::Ready];
        let counts = [1, 2, 3, 4, 0, 0, 0];
        for (i, phase) in phases.into_iter().enumerate() {
            for k in 0..4u8 {
                let expected = (i == usize::from(k)).then(|| reopened(k, counts).unwrap());
                assert_eq!(relay_reopened(k, Some(phase), counts).unwrap(), expected);
            }
            assert_eq!(relay_reopened(i as u8, None, counts).unwrap(), None);
            assert_eq!(relay_reopened(i as u8, Some(Gc2VssStage::Qualified), counts).unwrap(), None);
        }
        for kind in [record::PREPARATION, record::CLOSE, record::CONSENT, record::BATCH, record::CERTIFICATE] {
            let relay = relay_reopened(kind, None, [0; 7]).unwrap().unwrap();
            let origins = if kind == record::CERTIFICATE { 3 } else { 2 };
            let consent = if kind >= record::BATCH { MINIMUM_QUALIFICATION_CHECKS - ORIGIN + 3 } else { 0 };
            assert_eq!(relay, origins * ORIGIN + consent);
            assert!(!Scheme::MlDsa87.cost().times(relay).unwrap().fits(TX_MAX));
        }
        assert!(relay_reopened(9, None, counts).is_err());
    }

    #[test]
    fn qualified_freeze_and_release_rows_distinguish_candidate_replay_and_relay() {
        let paid = [1, 1, 4, 12, 3, 1, 0];
        let freeze = 2 + 16 * ENROLLMENT_CHECKS_V2;
        let work = |kind, relay, data: &[u8]| {
            let charged = if relay { relay_reopened(kind, None, paid).unwrap().unwrap() } else { reopened(kind, paid).unwrap() };
            charged + after_qualification(kind, relay, 16, data).unwrap()
        };
        let qualified = ORIGIN + 6 + 2 * 12;
        assert_eq!(work(record::PREPARATION, false, &[]), qualified);
        assert_eq!(work(record::CLOSE, false, &[]), qualified + freeze);
        assert_eq!(work(record::CLOSE, true, &[]), 2 * ORIGIN);
        // The current three Consent votes are already in the static price.
        assert_eq!(work(record::CONSENT, false, &[]), qualified + freeze);
        assert_eq!(work(record::CONSENT, true, &[]), qualified + freeze + ORIGIN);
        let publication = qualified + freeze + 3;
        for n in [2u32, 3, 4, 5] {
            let mut data = b"TB1REL01".to_vec();
            data.extend(n.to_be_bytes());
            if n == 3 || n == 4 {
                assert_eq!(work(record::BATCH, false, &data), publication + u64::from(n));
                assert_eq!(work(record::BATCH, true, &data), publication + ORIGIN);
            } else {
                assert!(after_qualification(record::BATCH, false, 16, &data).is_err());
            }
        }
        assert_eq!(work(record::CERTIFICATE, false, &[]), publication + 8);
        assert_eq!(work(record::CERTIFICATE, true, &[]), publication + 8 + 2 * ORIGIN);
        assert_eq!(
            after_qualification(record::CERTIFICATE, false, u32::MAX, &[]).unwrap(),
            10 + u64::from(u32::MAX) * ENROLLMENT_CHECKS_V2
        );
    }

    #[test]
    fn funded_relay_combines_ready_payer_and_selected_history_at_the_byte_limit() {
        use crate::{
            Hash64,
            hashing::sighash_type::SIG_HASH_ALL,
            mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, all_payer_shape},
            palw_tb1::ready_carrier::READY_PACKET_BYTES,
            pq_accounts::auth_limits::Block,
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            tx::{TransactionInput, TransactionOutpoint},
        };
        let mut script = vec![0x4d];
        script.extend(((MLDSA87_SIGNATURE_LEN + 1) as u16).to_le_bytes());
        script.resize(script.len() + MLDSA87_SIGNATURE_LEN, 0);
        script.extend([SIG_HASH_ALL.to_u8(), 0x4d]);
        script.extend((MLDSA87_PUBKEY_LEN as u16).to_le_bytes());
        script.resize(script.len() + MLDSA87_PUBKEY_LEN, 0);
        assert!(all_payer_shape(&script).is_some());
        let payer = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), script, 0, 1);
        let mut payload = b"TB1RDY01".to_vec();
        payload.extend(64u32.to_be_bytes());
        payload.resize(READY_PACKET_BYTES, 0);
        let tx = Transaction::new(0, vec![payer], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let unit = Scheme::MlDsa87.cost();
        // Earlier paid complaints vary by parent. Ready remains open.
        for (paid, total) in [(2, 17), (3, 18), (4, 19), (2, 17)] {
            let mut meter = Block::default();
            meter.reserve_native(&tx).unwrap();
            assert_eq!(meter.used(), unit.times(2).unwrap());
            let checks = relay_reopened(3, Some(Gc2VssStage::Ready), [paid, 0, 0, 8, 0, 0, 0]).unwrap().unwrap();
            assert_eq!(checks + 2, total);
            assert_eq!(meter.reserve_ml_recheck(&tx, checks).is_ok(), total <= 18);
            assert_eq!(meter.used(), unit.times(if total <= 18 { total } else { 2 }).unwrap());
        }
    }

    #[test]
    fn source_cursor_only_reopens_closed_phases_and_rechecks_current_broadcast() {
        let units = [1, 2, 3, 9, 3, 1, 1];
        assert_eq!(reopened(0, units).unwrap(), 14);
        assert_eq!(reopened(1, units).unwrap(), 15);
        assert_eq!(reopened(2, units).unwrap(), 17);
        assert_eq!(reopened(3, units).unwrap(), 19);
        assert_eq!(reopened(record::PREPARATION, units).unwrap(), 37);
        assert!(reopened(9, units).is_err());
    }

    #[test]
    fn original_plan_funding_and_quorum_exceed_one_transaction_before_publication() {
        let fits = |n| Scheme::MlDsa87.cost().times(n).unwrap().fits(TX_MAX);
        assert!(fits(reopened(0, [0; 7]).unwrap() + 1 + 1));
        let minimal = reopened(record::PREPARATION, [0, 0, 0, 9, 0, 0, 0]).unwrap();
        assert_eq!(minimal, MINIMUM_QUALIFICATION_CHECKS);
        let paid = Scheme::MlDsa87.cost().times(minimal + 1).unwrap();
        assert_eq!((paid.checks, paid.auth_bytes, paid.units), (32, 231_008, 128));
        assert!(!fits(MINIMUM_QUALIFICATION_CHECKS));
        for stage in [record::PREPARATION, record::CLOSE, record::CONSENT, record::BATCH, record::CERTIFICATE] {
            assert!(!fits(reopened(stage, [0, 0, 0, 9, 0, 0, 0]).unwrap()));
        }
        assert!(!fits(reopened(3, [u16::MAX; 7]).unwrap()));
    }
}
