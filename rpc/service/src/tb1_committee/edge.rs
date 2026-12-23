//! Read only the live private booking. A candidate commitment is not a
//! receipt. Final attribution still requires the accepted body and its child.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::tb1_booking_carrier,
    palw_tb1::{common_role::handover::generation::edge_contract::cuts::Cuts, rebootstrap::RecoveryPurpose},
};
use serde_json::{Value, json};
use std::io;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(crate) fn read(api: &dyn ConsensusApi, params: &Params, key: &str, joint: bool) -> io::Result<(u64, String)> {
    let (t, a) = key.split_once('/').ok_or_else(invalid)?;
    let tip: Hash64 = t.parse().map_err(|_| invalid())?;
    let assignment: Hash64 = a.parse().map_err(|_| invalid())?;
    if tip == Hash64::default() || assignment == Hash64::default() || format!("{tip}/{assignment}") != key {
        return Err(invalid());
    }
    let generation = api.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let daa = api.get_virtual_daa_score();
    if !tb1_booking_carrier::enabled(params, daa) || api.is_consensus_in_transitional_ibd_state() {
        return Err(invalid());
    }
    let projection = api.palw_tb1_edge_projection(tip, assignment)?.ok_or_else(invalid)?;
    projection.check_view(api)?;
    let r = projection.receipt();
    let s = r.selected;
    if s.state_block != tip || s.assignment != assignment || !projection.book().contains(assignment.as_bytes()) {
        return Err(invalid());
    }
    let lane = |purpose, cuts: &Cuts| -> io::Result<Value> {
        let phases = cuts.phase_positions().map(|head| {
            head.map(|h| {
                json!({
                    "block":Hash64::from_bytes(h.block),"parent":Hash64::from_bytes(h.parent),"blue":h.blue,"daa":h.daa
                })
            })
        });
        Ok(json!({"round":projection.round(purpose)?,"phases":phases,"edges":cuts.edges(),"status":format!("{:?}",cuts.status())}))
    };
    let progress = projection.progress();
    let paid = match &progress.paid {
        Ok(Some([exec, panel])) => Some(json!({"exec":lane(RecoveryPurpose::Exec,exec)?,"panel":lane(RecoveryPurpose::Panel,panel)?})),
        Ok(None) => None,
        Err(_) => None,
    };
    // Paid failure must remain observable without disabling the ROLE guard.
    let next_role = projection.next_role_clock(api)?.map(|(blue, daa, status)| {
        json!({"blue":blue,"daa":daa,"status":format!("{status:?}")})
    });
    let candidate = if joint {
        let (blue, clock) = api.palw_tb1_candidate_clock(tip)?;
        let observed = projection.joint_for_signing(api, params, blue, clock)?;
        Some(json!({"blue":blue,"daa":clock,"commitment":observed.commitment()}))
    } else {
        None
    };
    let row = json!({"point":tip,"stateRoot":s.state_root,"assignment":assignment,"generation":s.generation,
        "authority":s.authority,"rulesId":s.rules_id,"reservation":s.reservation,"handover":s.handover_block,
        "acceptingChild":r.accepting_child,"handoverTransaction":r.transaction_id,"role":lane(RecoveryPurpose::Role,&progress.role)?,
        "nextRole":next_role,"paidFailed":progress.paid.is_err(),"paid":paid,"jointCandidate":candidate,"signingAuthorized":false});
    projection.check_view(api)?;
    if api.palw_producer_read_generation_v1() != Some(generation)
        || api.get_virtual_daa_score() != daa
        || api.is_consensus_in_transitional_ibd_state()
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((s.state_daa, row.to_string()))
}
