//! Candidate route restore. The ordinary route codec remains closed to the
//! incident. No cache, address or RPC field is a trust anchor: a checkpoint
//! is useful only with a matching, independently selected history.
use super::super::{ServiceReview, origin, proposal, selected};
use super::*;
use crate::{
    api::ConsensusApi,
    palw_kernel_route_v1::PalwKernelRouteStateV1 as Route,
    palw_native_resource_v1::{preflight_native_value_v1, reserve_native_requests_v1},
    palw_tb1::common_role::handover::generation::edge_contract::anchor::initial,
};

pub(crate) struct SavedRoute<const REQUIRED: bool = true>(pub(crate) Route);

#[derive(Debug, Eq, PartialEq)]
pub enum RestoredEnrollment {
    // The cutoff and live UTXOs must be checked again at any new submission.
    Collecting { received: [bool; 4], expired: bool },
    Started(ServiceReview),
}

// Compare by streaming without constructing a second serialized route.
// This detects non-canonical input order, including outside table 212.
pub(super) struct Compare<'a>(pub(super) &'a [u8]);
impl io::Write for Compare<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.strip_prefix(bytes).ok_or_else(invalid)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn decode<T>(bytes: &[u8], check: impl FnOnce(&Route) -> io::Result<T>) -> io::Result<T> {
    let preflight = preflight_native_value_v1::<SavedRoute>(bytes, bytes.len() as u64)?;
    let _lease = reserve_native_requests_v1(preflight.logical_requests_v1()).map_err(io::Error::other)?;
    let SavedRoute(route) = borsh::from_slice::<SavedRoute>(bytes)?;
    let mut expected = Compare(bytes);
    route.serialize(&mut expected)?;
    if !expected.0.is_empty() {
        return Err(invalid());
    }
    check(&route)
}

enum Saved {
    Parts([Option<Receipt>; 4]),
    Start(PalwBlockContextV2, Opening),
}

impl ReviewContract {
    fn read_point(&self, params: &Params, s: &PalwChainStateV2, route: &Route) -> io::Result<Saved> {
        let draft = &self.draft;
        let id = draft.id()?;
        let actual = s.kernel_route.as_ref().ok_or_else(invalid)?;
        let pt = s.last_point().ok_or_else(invalid)?;
        if actual.header != route.header || actual.rows != route.rows || actual.aux != route.aux || pt.daa_score < draft.fence {
            return Err(invalid());
        }
        if route.aux.contains_key(&(TABLE, [origin::START, id.as_byte_slice()].concat())) {
            let (at, opening) = origin::stored(s, id)?;
            if at.daa_score > pt.daa_score
                || at.blue_score > pt.blue_score
                || (at.blue_score == pt.blue_score) != (at.block == pt.block)
            {
                return Err(invalid());
            }
            return Ok(Saved::Start(at, opening));
        }
        if s.tb1_cohort_authority(id)?.is_some()
            || s.tb1_common_service_duty(id).map_err(io::Error::other)?.is_some()
            || s.tb1_stage_reservation(id)?.is_some()
            || s.tb1_common_joint_ready(id)?.is_some()
        {
            return Err(invalid());
        }
        let incident = selected(params, s)?.ok_or_else(invalid)?;
        let mut owners: [&[u8]; 4] = [&[]; 4];
        for (i, seat) in draft.terms.seats.iter().enumerate() {
            let bond = s.bond(&seat.bond).ok_or_else(invalid)?;
            if bond.operator_id != seat.operator
                || s.tb1_common_duty_keys(id, i as u8)?.is_some()
                || s.tb1_common_key_point(id, i as u8)?.is_some()
            {
                return Err(invalid());
            }
            owners[i] = &bond.pubkey;
        }
        let mut parts = Parts::new(&incident, draft, id, owners)?;
        parts.parent = Some(*pt);
        let set = Enrollment::restore(s, parts)?;
        for r in set.receipts.iter().flatten() {
            let at = PalwBlockContextV2 { block: r.block, daa_score: r.daa, blue_score: r.blue, subsidy: 0 };
            draft.check(&incident, self.rule, &at)?;
            crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, params, r.blue).map_err(io::Error::other)?;
        }
        Ok(Saved::Parts(set.receipts))
    }

    /// Compare the saved registration cut against retained, selected history.
    /// Results describe the checkpoint only. They cannot authorize a payment,
    /// replace the current ledger or reopen an expired term.
    pub fn review_saved_route(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        checkpoint: Hash64,
        bytes: &[u8],
    ) -> io::Result<RestoredEnrollment> {
        if !super::super::profile(params) || tip == Hash64::default() || checkpoint == Hash64::default() {
            return Err(invalid());
        }
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        proposal::pinned_tip(native, tip, || {
            if checkpoint != tip && !native.is_chain_ancestor_of(checkpoint, tip).map_err(io::Error::other)? {
                return Err(invalid());
            }
            let draft = &self.draft;
            let answer = decode(bytes, |route| {
                let saved = initial::at(native, tip, checkpoint, |s| self.read_point(params, s, route))?;
                // Never nest native reads inside palw_tb1_read_schedule_state.
                match saved {
                    Saved::Start(at, opening) => {
                        let service = history::review_selected_start(native, params, tip, self.rule, draft)?;
                        if service.activation != at.block || service.key_blocks != opening.points.map(|p| p.0) {
                            return Err(invalid());
                        }
                        initial::at(native, tip, tip, |s| {
                            let live = s.kernel_route.as_ref().ok_or_else(invalid)?;
                            if !rows::same_records(route, live) {
                                return Err(invalid());
                            }
                            Ok(())
                        })?;
                        Ok(RestoredEnrollment::Started(service))
                    }
                    Saved::Parts(receipts) => {
                        let received = receipts.map(|r| r.is_some());
                        if received == [false; 4] {
                            return Err(invalid());
                        }
                        for (i, r) in receipts.iter().enumerate() {
                            if let Some(r) = r {
                                let row = route.aux.get(&(TABLE, key(draft.incident, i as u8))).ok_or_else(invalid)?;
                                let packet = row.get(HEADER..).ok_or_else(invalid)?;
                                history::check_seat(native, params, tip, draft, i as u8, *r, packet)?;
                            }
                        }
                        let expired = initial::at(native, tip, tip, |s| {
                            Ok(s.last_point().ok_or_else(invalid)?.daa_score >= draft.enrollment_end)
                        })?;
                        Ok(RestoredEnrollment::Collecting { received, expired })
                    }
                }
            })?;
            if native.palw_producer_read_generation_v1() != Some(generation) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(answer)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::public_rows;
    use super::*;

    #[test]
    fn typed_codec_has_no_fallback_and_rejects_incomplete_frames() {
        let mut route = public_rows().kernel_route.unwrap();
        let legacy = borsh::to_vec(&route).unwrap();
        preflight_native_value_v1::<Route>(&legacy[..], legacy.len() as u64).unwrap();
        assert!(borsh::from_slice::<Route>(&legacy).is_ok());
        assert!(decode(&legacy, |_| Ok(())).is_err());
        let k = (TABLE, key(Hash64::from_u64_word(9), 1));
        let row = vec![0u8; HEADER + PACKET];
        route.aux.insert(k.clone(), row.clone());
        let bytes = borsh::to_vec(&route).unwrap();
        assert!(borsh::from_slice::<Route>(&bytes).is_err());
        assert!(preflight_native_value_v1::<Route>(&bytes[..], bytes.len() as u64).is_err());
        // The wire codec only verifies shape. These zero bytes can never
        // pass enrollment signature or matching-history validation.
        decode(&bytes, |r| {
            assert_eq!(r.aux, route.aux);
            Ok(())
        })
        .unwrap();
        assert!(decode(&bytes[..bytes.len() - 1], |_| Ok(())).is_err());
        let mut tail = bytes.clone();
        tail.push(0);
        assert!(decode(&tail, |_| Ok(())).is_err());
        let reject = |r: &Route| {
            let bytes = borsh::to_vec(r).unwrap();
            assert!(borsh::from_slice::<SavedRoute>(&bytes).is_err());
            assert!(preflight_native_value_v1::<SavedRoute>(&bytes[..], bytes.len() as u64).is_err());
        };
        for len in [HEADER + PACKET - 1, HEADER + PACKET + 1] {
            let mut wrong = route.clone();
            wrong.aux.insert(k.clone(), vec![0; len]);
            reject(&wrong);
        }
        for bad in [key(Hash64::from_u64_word(8), 1), key(Hash64::from_u64_word(9), 4), [SEAT, &[3; 62]].concat()] {
            let mut wrong = route.clone();
            wrong.aux.insert((TABLE, bad), row.clone());
            reject(&wrong);
        }
        route.aux.insert((TABLE, [origin::START, &[0; 64]].concat()), vec![0; rows::OPEN_BYTES]);
        reject(&route);
    }
}
