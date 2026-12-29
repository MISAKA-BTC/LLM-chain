//! Local worker discovery, not a payment instruction. The public RPC's
//! allocation-ordered cursor retains its original meaning. This cursor seeks
//! directly into the active offer index, even if its last key was removed.
use super::*;
use std::ops::Bound::{Excluded, Included, Unbounded};

const ACTIVE_PER_TURN: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FeeScanPosition {
    offer: Hash64,
    last_role: ReviewRoleV1,
}

impl FeeScanPosition {
    fn lower(after: Option<Self>) -> std::ops::Bound<(u8, Vec<u8>)> {
        match after {
            None => Included((TABLE, ACTIVE.to_vec())),
            Some(row) => {
                let k = (TABLE, key(ACTIVE, row.offer));
                match row.last_role {
                    ReviewRoleV1::G14 => Included(k),
                    ReviewRoleV1::GateC => Excluded(k),
                }
            }
        }
    }

    fn roles(after: Option<Self>, offer: Hash64) -> impl Iterator<Item = ReviewRoleV1> {
        let skip = after == Some(Self { offer, last_role: ReviewRoleV1::G14 });
        [ReviewRoleV1::G14, ReviewRoleV1::GateC].into_iter().skip(usize::from(skip))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeeScanCandidate {
    pub instruction: MinimalReviewFeeInstructionV1,
    pub input: TransactionOutpoint,
    pub lease: Hash64,
}

#[derive(Default)]
pub struct FeeScanPage {
    pub next: Option<FeeScanPosition>,
    pub candidate: Option<FeeScanCandidate>,
}

/// Exact selected balances for a retained minimal Job. A receipt fixes
/// reimbursement, not release. A closed head is historical, never evidence
/// of a currently spendable coin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedFeeHold {
    pub original_held: Option<(TransactionOutpoint, u64)>,
    pub review_held: Option<(TransactionOutpoint, u64)>,
    pub service_paid: u64,
    pub transaction_fees: u64,
    /// Still-reserved upper bounds, not an earned claim or new credit.
    pub unpaid_envelope: Option<crate::palw_minimal_review_v1::job::ReviewPaymentEnvelope>,
    pub finalized: bool,
}

impl PalwChainStateV2 {
    /// Read by exact retained offer, including those outside the worker's
    /// discovery window. None means no selected acceptance on this branch.
    pub fn selected_minimal_fee_hold(&self, expected: &JobOfferV1) -> io::Result<Option<SelectedFeeHold>> {
        let id = expected.id();
        if expected.review.is_none() {
            return Err(invalid("missing minimal review contract"));
        }
        let active = read::<Hash64>(self, key(ACTIVE, id))?;
        let account = read::<FeeAccount>(self, key(ACCOUNT, id))?;
        let finalization = read::<MinimalReviewFeeFinalizationV1>(self, key(finalization::FINAL, id))?;
        let Some(row) = self.fast_cycle_offer(id)? else {
            if active.is_some() || account.is_some() || finalization.is_some() {
                return Err(invalid("fee records lost selected offer"));
            }
            return Ok(None);
        };
        let a = account.ok_or_else(|| invalid("selected Job lost fee account"))?;
        let slot = finalization.ok_or_else(|| invalid("selected Job lost fee cutoff"))?;
        if row.offer != *expected || a.offer != id || row.fee_payer != a.payer
            || row.original_fee_paid.is_some() && row.original_fee_released
        {
            return Err(invalid("different selected Job or fee owner"));
        }
        check_account(self, &a)?;
        finalization::check(self, &a, &slot)?;
        ownership::check_original(self, &row)?;
        let relocked = ownership::check_review(self, &row, &a)?;
        let held = a.released.value.is_none();
        if active != held.then_some(a.lease) || (!relocked && read::<Hash64>(self, lock_key(a.head))? != held.then_some(id)) {
            return Err(invalid("selected review fee lock or active index mismatch"));
        }
        let unpaid_envelope = if held {
            let terms = expected.review.as_ref().ok_or_else(|| invalid("missing original fee contract"))?;
            let policy = self.fast_cycle_lease(a.lease)?.and_then(|duty| duty.profile.review)
                .ok_or_else(|| invalid("missing review prices"))?;
            let mut room = terms.payment_envelope(&policy)?;
            let bad = || invalid("selected review fee exceeds signed service or transport allowance");
            room.actions = room.actions.checked_sub(u64::from(a.sequence)).ok_or_else(bad)?;
            room.service_sompi = room.service_sompi.checked_sub(a.service_paid).ok_or_else(bad)?;
            // A cheaper *paid* carrier cannot enlarge the next one's cap.
            room.transaction_sompi = room.actions.checked_mul(terms.fee_transaction_maximum_sompi).ok_or_else(bad)?;
            if room.service_sompi.checked_add(room.transaction_sompi).is_none_or(|sum| sum >= a.remaining) {
                return Err(bad());
            }
            Some(room)
        } else { None };
        Ok(Some(SelectedFeeHold {
            original_held: (row.original_fee_paid.is_none() && !row.original_fee_released)
                .then_some((expected.original_fee.input, row.fee_source_amount)),
            review_held: held.then_some((a.head, a.remaining)),
            service_paid: a.service_paid,
            transaction_fees: a.transaction_fees,
            unpaid_envelope,
            finalized: slot.finalized,
        }))
    }

    /// One bounded prefix walk, no historical sort or global signature scan.
    /// A candidate merely nominates the next full native fee quote, whose
    /// ordinary checks include the original signer, verdict, lock and price.
    pub fn scan_minimal_review_fee(&self, payer: Hash64, after: Option<FeeScanPosition>) -> io::Result<FeeScanPage> {
        let Some(route) = &self.kernel_route else { return Ok(FeeScanPage::default()) };
        let mut rows = route.aux.range((FeeScanPosition::lower(after), Unbounded));
        let mut next = None;
        for _ in 0..ACTIVE_PER_TURN {
            let Some(((table, k), raw)) = rows.next() else { return Ok(FeeScanPage::default()) };
            if *table != TABLE || !k.starts_with(ACTIVE) {
                return Ok(FeeScanPage::default());
            }
            let offer = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid active fee cursor key"))?);
            let lease = borsh::from_slice::<Hash64>(raw)?;
            let account = read::<FeeAccount>(self, key(ACCOUNT, offer))?.ok_or_else(|| invalid("missing active fee account"))?;
            if account.offer != offer || account.lease != lease || account.released.value.is_some() {
                return Err(invalid("active fee index differs from its dedicated account"));
            }
            next = Some(FeeScanPosition { offer, last_role: ReviewRoleV1::GateC });
            if account.payer != payer {
                continue;
            }
            let Some(claim) = account.claim.value else { continue };
            for role in FeeScanPosition::roles(after, offer) {
                let Some(signed) = self.minimal_review_signed_approval(claim, role)? else { continue };
                let (approval, _) = crate::palw_minimal_review_v1::decode_approval(&signed)?;
                if approval.role != role || approval.claim != claim {
                    return Err(invalid("review approval role differs from active fee slot"));
                }
                if approval.verdict != ReplayVerdictV1::Matches || account.paid.contains_key(&approval.allocation) {
                    continue;
                }
                // A matching approval may remain unpaid beyond the reward
                // cutoff. Follow its selected change head, never a prior
                // input that merely reappeared on another branch.
                let source = self.fast_cycle_offer(offer)?.ok_or_else(|| invalid("payment scan lost selected offer"))?;
                if self.selected_minimal_fee_hold(&source.offer)?.and_then(|row| row.review_held) != Some((account.head, account.remaining)) {
                    return Err(invalid("payment scan lost the selected review fee head"));
                }
                return Ok(FeeScanPage {
                    next: Some(FeeScanPosition { offer, last_role: role }),
                    candidate: Some(FeeScanCandidate {
                        instruction: MinimalReviewFeeInstructionV1 {
                            version: 2,
                            offer,
                            claim,
                            allocation: approval.allocation,
                            role,
                            position: approval.selected_position,
                            sequence: account.sequence,
                        },
                        input: account.head,
                        lease,
                    }),
                });
            }
        }
        Ok(FeeScanPage { next, candidate: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_after_g14_keeps_the_second_role_even_if_first_remains_unpaid() {
        let offer = Hash64::from_u64_word(7);
        let prior = FeeScanPosition { offer, last_role: ReviewRoleV1::G14 };
        let bytes = borsh::to_vec(&prior).unwrap();
        let resumed = Some(borsh::from_slice(&bytes).unwrap());
        assert_eq!(FeeScanPosition::lower(resumed), Included((TABLE, key(ACTIVE, offer))));
        assert_eq!(FeeScanPosition::roles(resumed, offer).collect::<Vec<_>>(), [ReviewRoleV1::GateC]);
        let done = FeeScanPosition { offer, last_role: ReviewRoleV1::GateC };
        assert_eq!(FeeScanPosition::lower(Some(done)), Excluded((TABLE, key(ACTIVE, offer))));
    }

    #[test]
    fn scan_does_not_touch_account_seventeen_until_resumed() {
        let (_, mut state, _, _) = crate::palw_state_v2::fast_cycle::tests::fixture();
        let accepted = *state.last_point().unwrap();
        let payer = Hash64::from_u64_word(900);
        let lease = Hash64::from_u64_word(901);
        let offer = |n: u8| Hash64::from_bytes([n; 64]);
        let route = state.kernel_route.as_mut().unwrap();
        for n in 1..=17 {
            let id = offer(n);
            let input = TransactionOutpoint::new(id, 0);
            route.aux.insert((TABLE, key(ACTIVE, id)), borsh::to_vec(&lease).unwrap());
            if n == 17 {
                break;
            }
            let account = FeeAccount {
                offer: id,
                lease,
                accepted,
                payer,
                original_input: input,
                initial_amount: 100,
                head: input,
                remaining: 100,
                service_paid: 0,
                transaction_fees: 0,
                sequence: 0,
                claim: ClaimSlot::default(),
                paid: PaidIndex::default(),
                released: ReleaseSlot::default(),
            };
            route.aux.insert((TABLE, key(ACCOUNT, id)), borsh::to_vec(&account).unwrap());
        }
        let first = state.scan_minimal_review_fee(payer, None).unwrap();
        assert!(first.candidate.is_none());
        assert_eq!(first.next, Some(FeeScanPosition { offer: offer(16), last_role: ReviewRoleV1::GateC }));
        assert!(state.scan_minimal_review_fee(payer, first.next).is_err());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key(ACTIVE, offer(17))));
        let end = state.scan_minimal_review_fee(payer, first.next).unwrap();
        assert!(end.next.is_none() && end.candidate.is_none());
    }

    #[test]
    fn removed_cursor_does_not_skip_a_role_on_the_next_key() {
        let a = Hash64::from_bytes([1; 64]);
        let b = Hash64::from_bytes([2; 64]);
        let rows = BTreeMap::from([((TABLE, key(ACTIVE, b)), ())]);
        for last_role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            let after = Some(FeeScanPosition { offer: a, last_role });
            let mut range = rows.range((FeeScanPosition::lower(after), Unbounded));
            assert_eq!(range.next().unwrap().0.1, key(ACTIVE, b));
            assert_eq!(FeeScanPosition::roles(after, b).collect::<Vec<_>>(), [ReviewRoleV1::G14, ReviewRoleV1::GateC]);
        }
    }
}
