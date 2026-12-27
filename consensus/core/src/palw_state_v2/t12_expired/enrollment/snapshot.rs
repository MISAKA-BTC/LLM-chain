//! Peer snapshot decoding for the pinned replacement. Envelope, child-root
//! validation and the import session are owned by the normal IBD path.
//! This does not grant a carrier receipt, a signing capability or a history
//! review. In particular a worker still needs all five selected children.
use super::super::{incident_at, origin, profile};
use super::*;
use crate::{
    palw_native_resource_v1::{NativeWirePreflightV1, preflight_native_snapshot_v1, wire::preflight_snapshot_route_v1},
    palw_state_v2::{PalwStateCarriageV2, PalwStateV2Error},
};
use sha3::{Digest, Sha3_512};

type PeerRoute = SavedRoute<false>;

/// Selected exclusively by local network configuration. Never retry an
/// interrupted or rejected stream using another grammar.
#[derive(Clone, Copy, Default)]
pub struct SnapshotCodec(Option<Hash64>);

impl SnapshotCodec {
    pub fn for_network(params: &Params) -> io::Result<Self> {
        let Some(rule) = params.palw_t12_enrollment.as_ref() else { return Ok(Self::default()) };
        if !profile(params) {
            return Err(invalid());
        }
        Ok(Self(Some(rule.id())))
    }

    pub fn pinned(self) -> bool {
        self.0.is_some()
    }

    pub fn preflight(self, reader: impl io::Read, total: u64) -> io::Result<NativeWirePreflightV1> {
        if self.pinned() {
            preflight_snapshot_route_v1::<PeerRoute>(reader, total)
        } else {
            preflight_native_snapshot_v1(reader, total)
        }
    }

    /// Stream one preflighted, length-bounded state frame. Compare its
    /// canonical serialization without allocating another copy of the state.
    pub fn read_carriage(self, reader: &mut impl io::Read) -> io::Result<PalwStateCarriageV2> {
        if !self.pinned() {
            return PalwStateCarriageV2::deserialize_reader(reader);
        }
        let mut source = Measured(reader, Sha3_512::new());
        let value = PalwStateCarriageV2::decode_with_route(&mut source, |r| Ok(PeerRoute::deserialize_reader(r)?.0))?;
        if let Some(route) = &value.kernel_route
            && present(route)
        {
            let mut canonical = Sha3_512::new();
            value.serialize(&mut canonical)?;
            if source.1.finalize() != canonical.finalize() {
                return Err(invalid());
            }
        }
        Ok(value)
    }

    pub(crate) fn validate(self, params: &Params, block: Hash64, state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        self.inspect(params, block, state).map_err(|_| {
            PalwStateV2Error::CarriageInconsistent(
                "T12 snapshot disagrees with pinned enrollment, signed owners or receipt order".into(),
            )
        })
    }

    fn inspect(self, params: &Params, block: Hash64, state: &PalwChainStateV2) -> io::Result<()> {
        let Some(route) = state.kernel_route.as_ref().filter(|r| present(r)) else { return Ok(()) };
        let fence = params.palw_t12_enrollment.as_ref().ok_or_else(invalid)?;
        if self.0 != Some(fence.id()) {
            return Err(invalid());
        }
        local::check(params, block, state)?;
        let incident = incident_at(state, params.genesis.hash, true)?.ok_or_else(invalid)?;
        let draft = &fence.terms().draft;
        let id = fence.id();
        let closed = route.aux.contains_key(&(TABLE, incident.consumption_key()));
        let parts = Parts::from_parent(state, &incident, draft, id)?;
        // Unlike a cold read, verify every stored signature, unique channel,
        // owner and distinct payment before accepting an externally supplied cut.
        let set = Enrollment::verify_rows(state, parts)?;
        for r in set.receipts.iter().flatten() {
            let at = PalwBlockContextV2 { block: r.block, daa_score: r.daa, blue_score: r.blue, subsidy: 0 };
            if draft.check(&incident, draft.rules, &at)? != id {
                return Err(invalid());
            }
            crate::palw_tb1::common_rebootstrap::review_edge_calendar(&draft.terms, params, r.blue).map_err(io::Error::other)?;
        }
        if closed {
            let (at, opening) = origin::stored(state, id)?;
            let tip = state.last_point().ok_or_else(invalid)?;
            if (at.block == block) != (at.blue_score == tip.blue_score)
                || (at.block == block && at.daa_score != tip.daa_score)
                || [opening.parent, opening.tx, opening.full, at.block].contains(&Hash64::default())
                || opening.parent == at.block
                || set.receipts.iter().any(|entry| {
                    entry.is_none_or(|r| {
                        r.blue >= at.blue_score
                            || r.daa > at.daa_score
                            || r.block == at.block
                            || r.payment.tx == opening.tx
                            || r.payment.full == opening.full
                    })
                })
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

fn present(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> bool {
    route
        .aux
        .range((TABLE, rows::PREFIX.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(rows::PREFIX))
        .any(|((_, k), _)| rows::incident_key(k))
}

struct Measured<R>(R, Sha3_512);
impl<R: io::Read> io::Read for Measured<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buffer)?;
        self.1.update(&buffer[..n]);
        Ok(n)
    }
}

#[cfg(test)]
pub(super) fn exercise(prior: &Params, config: &Params, state: &PalwChainStateV2, cut: usize) {
    use crate::palw_native_resource_v1::{NativeStateCarriageV1, restore_peer_snapshot_v1};
    let PalwConsensusMode::ConsensusV2(bundle) = &config.palw_consensus_mode else { panic!() };
    let point = state.last_point().unwrap().block;
    let root = state.state_root();
    let codec = SnapshotCodec::for_network(config).unwrap();
    let old = SnapshotCodec::for_network(prior).unwrap();
    let data = borsh::to_vec(&PalwStateCarriageV2::from_state(state)).unwrap();
    let frame = [1u16.to_le_bytes().as_slice(), &(data.len() as u64).to_le_bytes(), &data, &0u32.to_le_bytes()].concat();
    let len = frame.len() as u64;
    assert!(codec.preflight(&frame[..], len).is_ok(), "preflight cut {cut}");
    assert_eq!(old.preflight(&frame[..], len).is_ok(), cut == 0);
    assert!(codec.preflight(&frame[..frame.len() - 1], len).is_err());
    assert!(codec.preflight(&frame[..], len + 1).is_err());
    assert_eq!(old.read_carriage(&mut &data[..]).is_ok(), cut == 0);
    let mut reader = &data[..];
    let value = codec.read_carriage(&mut reader).unwrap();
    assert!(reader.is_empty());
    assert!(codec.read_carriage(&mut &data[..data.len() - 1]).is_err());
    let owned = NativeStateCarriageV1::try_from_clone_v1(&value).unwrap();
    let imported = owned
        .try_restore_peer_snapshot_v1(config, point, &bundle.state, Some(root), false, None, |s| {
            assert_eq!(s.last_point(), state.last_point());
            Ok(())
        })
        .unwrap_or_else(|e| panic!("row cut {cut}: {e:?}"));
    assert_eq!(imported.state_root(), root);
    drop(imported);
    let restore = |params: &Params, at, expected| {
        restore_peer_snapshot_v1(
            params,
            at,
            PalwStateCarriageV2::from_state(state),
            &bundle.state,
            Some(expected),
            false,
            None,
            |_| Ok(()),
        )
    };
    assert_eq!(restore(config, point, root).unwrap().state_root(), root);
    assert!(restore(config, point, Hash64::default()).is_err());
    if cut == 0 {
        return;
    }
    assert!(restore(config, Hash64::default(), root).is_err());
    assert!(restore(prior, point, root).is_err());
    // Simulate a peer recomputing its own root over altered owner evidence.
    // A valid same-length envelope or local cold-read check cannot authorize it.
    let mut damaged = state.clone();
    let rows = &mut damaged.kernel_route.as_mut().unwrap().aux;
    let packet = rows.iter_mut().find(|((t, k), _)| *t == TABLE && k.starts_with(SEAT)).unwrap().1;
    let sig = HEADER + BODY_LEN + crate::palw_state_v2::t12_expired::proposal::SIG;
    packet[sig] ^= 1;
    if cut <= 4 {
        assert!(local::check(config, point, &damaged).is_ok())
    }
    assert!(codec.validate(config, point, &damaged).is_err());
    assert!(
        restore_peer_snapshot_v1(
            config,
            point,
            PalwStateCarriageV2::from_state(&damaged),
            &bundle.state,
            Some(damaged.state_root()),
            false,
            None,
            |_| panic!("unverified peer data reached inventory")
        )
        .is_err()
    );
}
