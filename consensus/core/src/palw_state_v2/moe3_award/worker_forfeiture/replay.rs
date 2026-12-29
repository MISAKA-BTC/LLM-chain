//! One D-only debit per selected maturity cursor. Keep the journal in
//! forward order even on detach. The kernel writer elides unchanged rows.
use super::super::{
    market_expiry,
    maturity_progress::{CURSOR, next_claim},
    maturity_receipt::debit_key,
};
use super::*;
use crate::palw_state_v2::qf1_terminal_court::checked_first_refutation;

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("worker loss differs from the selected Court debit");

pub(in crate::palw_state_v2) struct LossEdge {
    claim: Hash64,
    index: usize,
    total: usize,
    loss: ForfeitureReceipt,
}

impl LossEdge {
    pub(in crate::palw_state_v2) fn read(d: &PalwStateDeltaV2) -> Result<Option<Self>, PalwStateV2Error> {
        let mut receipt = None;
        let mut counter = None;
        for (i, e) in d.entries.iter().enumerate() {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
            if !key.starts_with(PREFIX) {
                continue;
            }
            let bytes = new.as_deref().ok_or(INVALID)?;
            if key == TOTAL_D {
                let before = old.as_deref().map(borsh::from_slice::<u128>).transpose().map_err(|_| INVALID)?.unwrap_or(0);
                let after = borsh::from_slice::<u128>(bytes).map_err(|_| INVALID)?;
                if counter.replace((i, after.checked_sub(before).ok_or(INVALID)?)).is_some() {
                    return Err(INVALID);
                }
            } else {
                if old.is_some() || receipt.is_some() || !matches!(bytes.len(), 502 | RECEIPT_MAX_BYTES) {
                    return Err(INVALID);
                }
                let id = key.strip_prefix(RECEIPT).ok_or(INVALID)?;
                let claim = Hash64::from_bytes(id.try_into().map_err(|_| INVALID)?);
                let loss: ForfeitureReceipt = borsh::from_slice(bytes).map_err(|_| INVALID)?;
                if loss.at != d.point.block || loss.daa != d.point.daa_score || loss.worker_d == 0 {
                    return Err(INVALID);
                }
                receipt = Some((claim, i, loss));
            }
        }
        match (receipt, counter) {
            (None, None) => Ok(None),
            (Some((claim, index, loss)), Some((total, change))) if change == u128::from(loss.worker_d) => {
                Ok(Some(Self { claim, index, total, loss }))
            }
            _ => Err(INVALID),
        }
    }

    pub(in crate::palw_state_v2) fn parent(&self, s: &PalwChainStateV2, d: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let route = s.kernel_route.as_ref().ok_or(INVALID)?;
        let c = self.claim;
        if next_claim(s).map_err(bad)? != Some(c) || s.last_point().is_none_or(|p| p.block == self.loss.at) {
            return Err(INVALID);
        }
        let award = s.moe3_award_receipt(c).ok_or(INVALID)?;
        let funding = s.moe3_issued_funding(c).ok_or(INVALID)?;
        let (auth, _) = forfeiture_contract(route, c).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if authority_digest(&auth) != self.loss.authorization || s.qf1_source_close(c) != Some(auth.execution_anchor) {
            return Err(INVALID);
        }
        let prior = checked_first_refutation(route, c).map_err(bad)?;
        if let Some(first) = prior {
            self.loss.check_decision(&first, None).map_err(bad)?;
        }
        let owners =
            [funding_owner_key(funding.outpoint), row(b's', award.source.as_byte_slice()), row(b'w', award.work.as_byte_slice())];
        if owners.iter().any(|k| route.aux_row::<Hash64>(TABLE, k) != Some(c)) {
            return Err(INVALID);
        }
        let frozen = s.qf1_v5_frozen_rows(c).map_err(bad)?;
        let immutable = [
            row(b'L', c.as_byte_slice()),
            row(b'r', c.as_byte_slice()),
            row(b'U', c.as_byte_slice()),
            claim_key(MATURE, c),
            claim_key(TERMINAL, c),
            claim_key(PRICE, c),
            claim_key(market_expiry::BURN, c),
            debit_key(c, 0),
            debit_key(c, 1),
            debit_key(c, 2),
        ];
        let search = MaturitySearch::key(c);
        let need_delete = raw(route, &search).is_some();
        let move_cursor = raw(route, CURSOR) != Some(c.as_byte_slice());
        if self.total != self.index + 1 + usize::from(need_delete) {
            return Err(INVALID);
        }
        let mut deleted = false;
        let mut moved = false;
        let first_key = key(b'F', c.as_byte_slice());
        let mut inserted = false;
        for (i, entry) in d.entries.iter().enumerate() {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            if immutable.contains(key) || owners.contains(key) || frozen.contains(key) {
                return Err(INVALID);
            }
            if key == &search {
                if deleted || i != self.index + 1 || old.is_none() || new.is_some() {
                    return Err(INVALID);
                }
                deleted = true;
            } else if key == CURSOR {
                if moved || i + 1 != self.index || new.as_deref() != Some(c.as_byte_slice()) {
                    return Err(INVALID);
                }
                moved = true;
            } else if key == &first_key {
                if inserted || old.is_some() || i >= self.index {
                    return Err(INVALID);
                }
                let first: Qf1RefutationReceipt = borsh::from_slice(new.as_deref().ok_or(INVALID)?).map_err(|_| INVALID)?;
                if first.decision != self.loss.at {
                    return Err(INVALID);
                }
                self.loss.check_decision(&first, None).map_err(bad)?;
                inserted = true;
            }
        }
        if inserted != prior.is_none() || moved != move_cursor || deleted != need_delete {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(in crate::palw_state_v2) fn before_row(&self, s: &PalwChainStateV2, i: usize) -> Result<(), PalwStateV2Error> {
        if i == self.index {
            let route = s.kernel_route.as_ref().ok_or(INVALID)?;
            let first = checked_first_refutation(route, self.claim).map_err(PalwStateV2Error::DeltaMismatch)?.ok_or(INVALID)?;
            if !s.last_point().is_some_and(|p| p.block == self.loss.at && p.daa_score == self.loss.daa) {
                return Err(INVALID);
            }
            self.loss.check_decision(&first, None).map_err(PalwStateV2Error::DeltaMismatch)?;
        }
        Ok(())
    }

    pub(in crate::palw_state_v2) fn applied(&self, s: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let route = s.kernel_route.as_ref().ok_or(INVALID)?;
        let c = self.claim;
        let bytes = raw(route, &row(b'L', c.as_byte_slice())).ok_or(INVALID)?;
        let locked = LockedAward::decode_bounded(bytes, MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(bad)?;
        let award = s.moe3_award_receipt(c).ok_or(INVALID)?;
        let funding = s.moe3_issued_funding(c).ok_or(INVALID)?;
        locked.check_service_plan(s, c, &award, &funding).map_err(bad)?;
        let opened = opening(route, c, &locked, &award, &funding).map_err(bad)?.ok_or(INVALID)?;
        if opened.loss != self.loss || raw(route, CURSOR) != Some(c.as_byte_slice()) {
            return Err(INVALID);
        }
        Ok(())
    }
}
