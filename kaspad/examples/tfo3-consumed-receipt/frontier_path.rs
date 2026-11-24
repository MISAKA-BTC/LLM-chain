//! Read the actual selected deltas at the dates recorded by the frontier attempt.
use super::*;
use kaspa_consensus::model::stores::{
    ghostdag::{DbGhostdagStore, GhostdagStoreReader},
    headers::{DbHeadersStore, HeaderStoreReader},
    palw_state_v2::DbPalwStateV2Store,
};
use kaspa_consensus_core::{
    palw_security_certification_v1::{
        PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1, certification_claim_key_v1, palw_certification_id_v1,
    },
    palw_state_v2::PalwDeltaEntryV2,
};
use kaspa_database::prelude::{CachePolicy::Empty, DB};
use std::sync::Arc;

pub(super) fn trace(
    db: Arc<DB>,
    headers: &DbHeadersStore,
    store: &DbPalwStateV2Store,
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    tip: PalwBlockContextV2,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let frontier = state.safe_frontier();
    let (id, claim) = state
        .claims_iter()
        .find(|(id, claim)| {
            claim.accepted_block == frontier.1
                && claim.accepted_blue_score == frontier.0
                && matches!(claim.source, PalwClaimSourceV2::Attempt)
                && kaspa_consensus_core::palw_rfc0018_v1::palw_gate_c_advances_frontier_v1(params, state, id, claim)
        })
        .ok_or("frontier has no certified attempt")?;
    let PalwClaimPhaseV2::Final { final_daa } = claim.phase else { return Err("frontier is not Final".into()) };
    let key = certification_claim_key_v1(&palw_certification_id_v1(id));
    let route = state.kernel_route_state_v1().ok_or("missing certification state")?;
    let cert: PalwClaimCertificationRowV1 =
        borsh::from_slice(route.aux.get(&(PALW_SECURITY_CERTIFICATION_TABLE_V1, key.clone())).ok_or("missing certificate row")?)?;
    let certified = cert.outcome.filter(|(outcome, _)| outcome.certifies()).ok_or("frontier lacks approved outcome")?.1;
    let dates = [claim.accepted_daa, final_daa, cert.drawn_daa, certified];
    let ghosts = DbGhostdagStore::new(db, 0, Empty, Empty);
    let mut cursor = tip.block;
    let mut events = Vec::new();
    let mut reached = false;
    for _ in 0..4096 {
        let header = headers.get_header(cursor)?;
        if hash(&header) != cursor {
            return Err("selected header identity mismatch".into());
        }
        if header.daa_score < claim.accepted_daa {
            reached = true;
            break;
        }
        if dates.contains(&header.daa_score) {
            let (root, delta) = store.delta_of(cursor)?;
            if delta.point.block != cursor || delta.point.daa_score != header.daa_score {
                return Err("selected delta point mismatch".into());
            }
            let mut changes = Vec::new();
            for entry in &delta.entries {
                match entry {
                    PalwDeltaEntryV2::Claim { key, old, new: Some(row) } if key == id => {
                        changes.push(json!({"claimBefore":old.as_ref().map(|r|format!("{:?}",r.phase)),
                            "claimAfter":format!("{:?}",row.phase),"acceptedBlock":row.accepted_block}));
                    }
                    PalwDeltaEntryV2::KernelRouteRow { table, key: row_key, new: Some(bytes), .. }
                        if *table == PALW_SECURITY_CERTIFICATION_TABLE_V1 && row_key == &key =>
                    {
                        let row: PalwClaimCertificationRowV1 = borsh::from_slice(bytes)?;
                        if row.claim != id.as_bytes() {
                            return Err("journal names another certificate subject".into());
                        }
                        changes.push(
                            json!({"drawn":row.anchor.is_some(),"positions":row.draws.len(),"attestations":row.attestations.len(),
                          "certifiedDaa":row.outcome.filter(|(outcome,_)|outcome.certifies()).map(|(_,daa)|daa)}),
                        );
                    }
                    PalwDeltaEntryV2::Frontier { old, new } => changes.push(json!({"oldFrontier":old.1,"newFrontier":new.1})),
                    _ => {}
                }
            }
            if !changes.is_empty() {
                events.push(json!({"block":cursor,"daa":header.daa_score,"root":root,"changes":changes}));
            }
        }
        cursor = ghosts.get_data(cursor)?.selected_parent;
    }
    if !reached {
        return Err("selected ancestry exceeded the bounded trace".into());
    }
    events.reverse();
    Ok(json!({"claim":id,"sink":tip.block,"acceptedBlock":claim.accepted_block,"acceptedDaa":claim.accepted_daa,
        "finalDaa":final_daa,"drawnDaa":cert.drawn_daa,"certifiedDaa":certified,"selectedEvents":events}))
}
