//! Audit the terminal queue through the first retained filing or earlier failure. Each
//! selected edge is consumed once, including quiet blocks and unrelated
//! credits to the same payee. No state or accounting is published here.
use super::super::super::palw_historical_state_v1::{missing_history_v1, walk_error};
use super::{Hash64, NativeChainStateV1, VirtualStateProcessor, check_history_header_v1, invalid, reader_store_io_error};
use crate::{model::stores::headers::HeaderStoreReader, processes::palw_state_walk::PalwStateWalkError};
use kaspa_consensus_core::palw_state_v2::{CourtPaymentAuditV3, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateParamsV2};
use kaspa_database::prelude::StoreError;
use std::io;

#[derive(Default)]
pub(super) struct Span(Option<(u64, Hash64)>);

impl Span {
    pub(super) fn include(&mut self, blue: u64, block: Hash64) -> io::Result<()> {
        match self.0 {
            Some((score, at)) if score == blue && at != block => {
                return Err(invalid("two Court payment cuts on competing branches"));
            }
            Some((score, _)) if score <= blue => {}
            _ => self.0 = Some((blue, block)),
        }
        Ok(())
    }

    pub(super) fn open<'a>(self, vp: &'a VirtualStateProcessor, tip: &'a NativeChainStateV1) -> Cursor<'a> {
        Cursor { vp, tip, first: self.0, current: None }
    }
}

pub(super) struct Cursor<'a> {
    vp: &'a VirtualStateProcessor,
    tip: &'a NativeChainStateV1,
    first: Option<(u64, Hash64)>,
    current: Option<NativeChainStateV1>,
}

fn reaches(first: (u64, Hash64), blue: u64, child: Hash64) -> io::Result<bool> {
    if blue < first.0 || (first.1 == child) != (first.0 == blue) {
        return Err(invalid("Court payment history skipped its earliest required cut"));
    }
    Ok(child == first.1)
}

fn rewind(
    tip: &NativeChainStateV1,
    current: Option<NativeChainStateV1>,
    delta: &PalwStateDeltaV2,
    params: &PalwStateParamsV2,
    parent: Hash64,
    commitment: Hash64,
    committed: impl FnOnce(&NativeChainStateV1) -> Hash64,
) -> io::Result<NativeChainStateV1> {
    // The authenticated child checks the docket's exact forward credits,
    // parent drain prefix and all intermediate writes to a shared key.
    // Keep the caller's tip intact. Consume one detached owner thereafter.
    let prior = match current {
        Some(owned) => owned.into_delta_v1(delta, params, true),
        None => tip.try_delta_v1(delta, params, true),
    }
    .map_err(|e| walk_error(e.into()))?;
    if prior.last_point().map(|p| p.block) != Some(parent) || committed(&prior) != commitment {
        return Err(invalid("Court payment rewind differs from selected parent commitment"));
    }
    Ok(prior)
}

impl Cursor<'_> {
    pub(super) fn revert(&mut self, child: Hash64, parent: Hash64, cash: &mut CourtPaymentAuditV3) -> io::Result<()> {
        let Some(first) = self.first else { return Ok(()) };
        let vp = self.vp;
        let params = vp.palw_state_params_v2.as_ref().ok_or_else(|| missing_history_v1("missing Court payment parameters"))?;
        let store = vp
            .palw_state_v2_store
            .try_read()
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "native Court history changing"))?
            .clone();
        let (root, delta) = store.delta_of_retained_v1(child).map_err(|e| match e {
            StoreError::KeyNotFound(_) => walk_error(PalwStateWalkError::MissingDelta(child)),
            other => reader_store_io_error(other),
        })?;
        let state = self.current.as_ref().unwrap_or(self.tip);
        let header = vp.headers_store.get_header(child).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, child)?;
        if child == parent
            || delta.point.block != child
            || state.last_point() != Some(&delta.point)
            || state.state_root() != root
            || (delta.point.blue_score, delta.point.daa_score) != (header.blue_score, header.daa_score)
        {
            return Err(invalid("Court payment journal differs from selected child"));
        }
        let last = reaches(first, header.blue_score, child)?;
        let payout = if delta.entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::Payout { old: Some(_), new: None, .. })) {
            let body = vp.restored_body_v1(child)?;
            let coinbase = body
                .transactions
                .first()
                .filter(|tx| tx.is_coinbase() && tx.id_is_current())
                .ok_or_else(|| invalid("Court payment edge lost its selected coinbase"))?;
            let end = vp.court_payout_end_v3(&delta.entries, &body, coinbase)?;
            Some((coinbase.id(), end))
        } else {
            None
        };
        cash.check_cut_child(state)?;
        let prior =
            rewind(self.tip, self.current.take(), &delta, params, parent, header.palw_state_root, |s| vp.palw_committed_root_v1(s))?;
        vp.check_falcon_edge_v1(&prior, parent, &delta)?;
        cash.rewind_reporters(self.tip, &delta, payout, params)?;
        cash.rewind(&delta.point, &delta.entries, payout)?;
        if last {
            self.first = None;
        } else {
            self.current = Some(prior);
        }
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if self.first.is_some() {
            return Err(missing_history_v1("Court payment history ends before its earliest required cut"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payment_rewind_keeps_tip_and_checks_each_intermediate_parent_commitment() {
        use kaspa_consensus_core::palw_state_v2::{PalwBlockContextV2, PalwBlockWorkV3, PalwChainStateV2, apply_palw_transition_v3};
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 800, 0).unwrap();
        let advance = |state: &PalwChainStateV2, n| {
            let at = PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 };
            apply_palw_transition_v3(state, &params, &at, &[], PalwBlockWorkV3::None).unwrap()
        };
        let (a, _) = advance(&PalwChainStateV2::genesis(), 1);
        let (b, ab) = advance(&a, 2);
        let (c, bc) = advance(&b, 3);
        let tip = NativeChainStateV1::try_from_clone_v1(&c).unwrap();
        let root = |s: &NativeChainStateV1| s.state_root();
        assert!(rewind(&tip, None, &bc, &params, h(2), a.state_root(), root).is_err());
        assert!(rewind(&tip, None, &bc, &params, h(1), b.state_root(), root).is_err());
        let middle = rewind(&tip, None, &bc, &params, h(2), b.state_root(), root).unwrap();
        let first = rewind(&tip, Some(middle), &ab, &params, h(1), a.state_root(), root).unwrap();
        assert_eq!(first.last_point(), a.last_point());
        assert_eq!(tip.state_root(), c.state_root());
        assert_eq!(tip.last_point(), c.last_point());
    }
    #[test]
    fn retained_payment_span_keeps_the_earliest_filing_through_quiet_edges_and_slot_reuse() {
        let h = Hash64::from_u64_word;
        let mut span = Span::default();
        for blue in [44, 26, 31, 26, 92] {
            span.include(blue, h(blue)).unwrap();
        }
        assert!(span.include(26, h(999)).is_err());
        let first = span.0.unwrap();
        assert!(!reaches(first, 39, h(39)).unwrap());
        assert!(!reaches(first, 27, h(27)).unwrap());
        assert!(reaches(first, 26, h(26)).unwrap());
        assert!(reaches(first, 26, h(999)).is_err());
        assert!(reaches(first, 28, h(26)).is_err());
        assert!(reaches(first, 23, h(23)).is_err());
        // A missed publication can precede every retained deposit.
        span.include(21, h(21)).unwrap();
        assert!(!reaches(span.0.unwrap(), 26, h(26)).unwrap());
        assert!(reaches(span.0.unwrap(), 21, h(21)).unwrap());
        assert!(reaches(span.0.unwrap(), 21, h(901)).is_err());
    }
}
