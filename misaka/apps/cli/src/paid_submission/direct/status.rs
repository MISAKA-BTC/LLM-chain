//! Read-only observation of the initial service. An accepted registration
//! and the actual child that commits the start are distinct from proposals
//! at the pinned tip. No setup, key directory, writer or outbox is opened.
use super::*;
use crate::paid_submission::selected_carriage;
use kaspa_consensus_core::{
    block::Block,
    hashing,
    merkle::calc_hash_merkle_root,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1 as Carriage,
    palw_tb1::{publication::initial, vss_public::successor_ready::CommonVssEpoch},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use misaka_cli::paid_hex64::exec_payment::{self, Acceptance};
use misaka_palw_sdk::resident_job::checked_import;
use serde_json::Value;

fn manifest(params: &Params) -> Result<Value, CliError> {
    #[cfg(feature = "paid-devnet")]
    if let Some(manifest) = params.paid_devnet_manifest() {
        let info = manifest.summary().map_err(error)?;
        if info["genesis"] != params.genesis.hash.to_string()
            || info["network"] != params.net.to_string()
            || info["tb1DirectService"]["configuration"] != direct::Config::selected(params).map_err(error)?.id().to_string()
        {
            return Err(error("direct manifest differs from the selected Genesis"));
        }
        return Ok(info["manifestSha256"].clone());
    }
    let _ = params;
    Ok(Value::Null)
}

fn source(status: &Stability) -> Result<&str, CliError> {
    status
        .source_commit
        .as_deref()
        .filter(|id| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b != b'0'))
        .ok_or_else(|| error("full source commit unavailable on the selected node"))
}

async fn stamp(node: &NodeView, tip: Hash64) -> Result<(u64, u64), CliError> {
    let epoch = checked_import(&node.client, &node.params)
        .await
        .map_err(error)?
        .ok_or_else(|| error("direct status requires a stable import epoch"))?;
    let reads = node
        .client
        .get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest { reserve_blocks: Vec::new(), outpoints: Vec::new() })
        .await
        .map_err(error)?;
    if !reads.available || reads.sink != tip.to_string() || !reads.outpoints.is_empty() || !reads.reserve_balances.is_empty() {
        return Err(error("direct status tip or acceptance read changed"));
    }
    Ok((epoch, reads.virtual_daa))
}

async fn selected_body(node: &NodeView, id: Hash64) -> Result<(Block, Hash64), CliError> {
    let rpc = node.client.get_block(id, true).await.map_err(error)?;
    let context = rpc
        .verbose_data
        .as_ref()
        .filter(|v| v.hash == id && v.is_chain_block && !v.is_header_only)
        .ok_or_else(|| error("direct service block body not on the selected chain"))?;
    let parent = context.selected_parent_hash;
    let block = Block::try_from(rpc).map_err(error)?;
    block.header.check_gc2_extension_shape().map_err(error)?;
    if block.hash() != id
        || hashing::header::hash(&block.header) != id
        || !block.header.direct_parents().contains(&parent)
        || !block.transactions.first().is_some_and(|t| t.is_coinbase())
        || calc_hash_merkle_root(block.transactions.iter()) != block.header.hash_merkle_root
    {
        return Err(error("direct service origin hash, selected parent or transaction root differs"));
    }
    Ok((block, parent))
}

fn is_direct(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && direct::is_control(&tx.payload)
}

struct Origin {
    block: Hash64,
    tx: Hash64,
    daa: u64,
    blue: u64,
}

async fn accepted(
    node: &NodeView,
    view: &Carriage,
    tip: Hash64,
    source: Origin,
    check: impl FnOnce(&Transaction) -> CliResult,
) -> Result<(Hash64, Hash64), CliError> {
    let (body, parent) = selected_body(node, source.block).await?;
    let mut controls = body.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let tx = controls.next().ok_or_else(|| error("missing direct transaction in the selected body"))?;
    if tx.id() != source.tx
        || controls.next().is_some()
        || body.header.daa_score != source.daa
        || body.header.blue_score != source.blue
        || !direct::framed(&tx.payload)
    {
        return Err(error("direct receipt and its selected source differ"));
    }
    check(tx)?;
    let child = match exec_payment::selected_acceptance(&node.client, &node.params, &view.state, &body, tip, &[source.tx])
        .await
        .map_err(error)?
    {
        Acceptance::Child(hash) => hash,
        Acceptance::Hold(_) => return Err(error("waiting for immediate selected acceptance of direct TB1 transaction")),
    };
    Ok((parent, child))
}

fn committed(view: &Carriage, tip: Hash64) -> CliResult {
    if view.parent == tip
        || [tip, view.parent, view.state_root, view.committed_root].contains(&Hash64::default())
        || view.state.state_root() != view.state_root
        || view.state.last_point().is_none_or(|p| (p.block, p.daa_score) != (view.parent, view.parent_daa))
        || view.state.tb1_initial_recovery().map_err(error)?.is_some()
        || view.state.tb1_common_initial_recovery().map_err(error)?.is_some()
    {
        return Err(error("direct state lacks the committed parent or conflicts with an older recovery"));
    }
    Ok(())
}

fn check_child(carrier: Hash64, child: Hash64, committed_parent: Hash64, committed_daa: u64, accepted_daa: u64) -> CliResult {
    if child == carrier
        || child == Hash64::default()
        || carrier == Hash64::default()
        || committed_parent != carrier
        || committed_daa != accepted_daa
    {
        return Err(error("direct start not committed by the immediate selected child"));
    }
    Ok(())
}

fn selected_start(view: &Carriage, params: &Params, start: &direct::StartReceipt) -> CliResult {
    let epoch = CommonVssEpoch::from_state(&view.state).map_err(error)?.ok_or_else(|| error("missing selected initial authority"))?;
    if !epoch.direct_initial()
        || initial::source_block(&view.state, params, &epoch).map_err(error)? != start.block
        || epoch.assignment != start.assignment
        || epoch.authority_id != Some(start.authority)
        || view.state.tb1_stage_reservation(start.assignment).map_err(error)?.is_none_or(|r| r.id() != start.reservations)
    {
        return Err(error("selected direct authority or resource reservation differs"));
    }
    Ok(())
}

pub(super) async fn run(ctx: &Ctx, tip: Hash64) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let scope = Scope::new(&node.params)?;
    let c = scope.config;
    let pin = manifest(&node.params)?;
    let first = stamp(&node, tip).await?;
    let (view, head) = selected_carriage(&node, tip).await?;
    committed(&view, tip)?;
    let (pending, parent) = selected_body(&node, tip).await?;
    if parent != view.parent || pending.transactions.iter().any(is_direct) {
        return Err(error("awaiting the selected child of a pending direct control"));
    }
    let anchor = observe_stability(&node, tip, parent).await?;
    let commit = source(&anchor)?;
    let state = &view.state;
    let mut rows = Vec::with_capacity(4);
    let mut ids = [Hash64::default(); 4];
    let mut inputs = HashSet::new();
    let mut all_stable = true;
    for (i, id) in ids.iter_mut().enumerate() {
        let Some(row) = state.tb1_direct_registration(i as u8).map_err(error)? else {
            rows.push(Value::Null);
            all_stable = false;
            continue;
        };
        scope.check_row(state, i, &row)?;
        let app = &row.application;
        let key = owner(state, app)?;
        if palw_operator_id_v2(key) != c.seats[i].owner
            || !inputs.insert(app.mandate.join.input)
            || !inputs.insert(app.mandate.registration.input)
        {
            return Err(error("direct owner or payment commitment changed"));
        }
        let origin = Origin { block: row.block, tx: row.transaction, daa: row.daa, blue: row.blue };
        let (_, child) = accepted(&node, &view, tip, origin, |tx| {
            if tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != app.mandate.join.input {
                return Err(error("registration paid from a different outpoint"));
            }
            direct::verify_registration_payload(app, key, &tx.payload).map_err(error)
        })
        .await?;
        let status = observe_stability(&node, tip, row.block).await?;
        if source(&status)? != commit || status.parent_finality_point != anchor.parent_finality_point {
            return Err(error("direct finality read moved during observation"));
        }
        *id = row.id();
        all_stable &= status.stable;
        rows.push(json!({"seat":i,"id":*id,"stable":status.stable,"transactionId":row.transaction,"block":row.block,
            "acceptedChild":child,"daa":row.daa,"blue":row.blue,"paidSompi":row.paid,"payer":app.mandate.payer}));
    }
    // The original selected child authenticates historical G1. A later
    // assignment never re-opens that cohort's signing or intake authority.
    let handed_over = state.tb1_current_common_handover().map_err(error)?.is_some();
    let start = if let Some(start) = state.tb1_common_direct_start().map_err(error)? {
        if !all_stable
            || start.network != scope.network
            || start.assignment != scope.assignment
            || start.registrations != ids
            || start.seats != scope.seats
        {
            return Err(error("direct start is missing its four stable selected registrations"));
        }
        if handed_over {
            let current = CommonVssEpoch::from_state(state).map_err(error)?
                .ok_or_else(|| error("missing selected successor after direct start"))?;
            if current.epoch_number <= 1 || current.direct_initial() || current.assignment == start.assignment {
                return Err(error("invalid direct successor"));
            }
        } else {
            selected_start(&view, &node.params, &start)?;
        }
        let debit = state
            .tb1_direct_registration(0)
            .map_err(error)?
            .ok_or_else(|| error("missing direct payer"))?
            .application
            .mandate
            .registration
            .input;
        let origin = Origin { block: start.block, tx: start.transaction, daa: start.daa, blue: start.blue };
        let (carrier_parent, child) = accepted(&node, &view, tip, origin, |tx| {
            if tx.inputs.len() != 1
                || tx.inputs[0].previous_outpoint != debit
                || tx.payload != direct::start_payload(scope.assignment, ids)
            {
                return Err(error("direct start lost its selected fee or ordered registrations"));
            }
            Ok(())
        })
        .await?;
        if carrier_parent != start.parent {
            return Err(error("direct start carrier parent changed"));
        }
        let historical;
        let original = if child == tip {
            &view
        } else {
            historical = selected_carriage(&node, child).await?.0;
            &historical
        };
        committed(original, child)?;
        check_child(start.block, child, original.parent, original.parent_daa, start.daa)?;
        let recorded = original
            .state
            .tb1_common_direct_start()
            .map_err(error)?
            .ok_or_else(|| error("start not yet committed in the selected child"))?;
        if borsh::to_vec(&recorded).map_err(error)? != borsh::to_vec(&start).map_err(error)? {
            return Err(error("direct start changed since the first accepting child"));
        }
        selected_start(original, &node.params, &start)?;
        json!({"block":start.block,"carrierParent":carrier_parent,"transactionId":start.transaction,"acceptedChild":child,
            "selectedRoot":original.committed_root,"selectedStateRoot":original.state_root,
            "registrations":ids,"assignment":scope.assignment,"authority":start.authority,"reservations":start.reservations,
            "paymentAuthority":c.seats[0].payer,"daa":start.daa,"blue":start.blue,"serviceFromDaa":start.service_from_daa,
            "serviceUntilExclusive":start.service_until_exclusive,"evidenceUntilExclusive":start.evidence_until_exclusive})
    } else {
        if state.tb1_cohort_authority(scope.assignment).map_err(error)?.is_some()
            || state.tb1_initial_successor_keys(scope.assignment).map_err(error)?.is_some()
            || state.tb1_stage_reservation(scope.assignment).map_err(error)?.is_some()
            || state.tb1_current_common_handover().map_err(error)?.is_some()
        {
            return Err(error("unexplained direct authority, successor or reservation before start"));
        }
        for seat in 0..4 {
            if state.tb1_common_duty_keys(scope.assignment, seat).map_err(error)?.is_some()
                || state.tb1_common_key_point(scope.assignment, seat).map_err(error)?.is_some()
            {
                return Err(error("direct duty exists without a selected start"));
            }
        }
        Value::Null
    };
    if stamp(&node, tip).await? != first {
        return Err(error("selected tip, virtual DAA or import session changed"));
    }
    let result = json!({"version":1,"action":"status","signed":false,"submitted":false,"readOnly":true,
        "network":node.params.net.to_string(),"sourceCommit":commit,"manifestSha256":pin,
        "genesis":node.params.genesis.hash,"consensusParamsId":node.params.consensus_params_id(),
        "consensusScheduleId":node.params.consensus_schedule_id(),"configuration":c.id(),"assignment":scope.assignment,"rulesId":c.registration_rules(),"registrationCut":anchor.parent_finality_point,
        "block":tip,"pinnedBlock":tip,"parent":view.parent,"committedParent":view.parent,"parentDaa":view.parent_daa,
        "stateRoot":view.state_root,"committedParentStateRoot":view.state_root,"capacityPolicy":c.policy,"committedRoot":view.committed_root,"daa":head.daa_score,"blue":head.blue_score,
        "virtualDaa":first.1,"coinbaseSpendMaturity":node.params.coinbase_spend_maturity(),"importEpoch":first.0,
        "legacyRecoveryUsed":false,"registrations":rows,"start":start,
        "historicalOnly":handed_over || first.1 >= c.service_until_exclusive});
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn status_is_read_only_before_any_setup_or_connection() {
        use clap::Parser;
        let pin = h(1).to_string();
        let parse = |tail: &[&str]| {
            crate::Cli::try_parse_from(
                ["misaka", "mining", "tb1-direct", "--pinned-block", &pin, "--action"].iter().copied().chain(tail.iter().copied()),
            )
        };
        assert!(parse(&["status"]).is_ok());
        assert!(parse(&["register"]).is_err());
        assert!(parse(&["start"]).is_err());
        let mut args = Args { pinned_block: h(1), action: Action::Status, setup: None, approved: None, output_packet: None };
        args.read_only().unwrap();
        args.setup = Some("unreadable".into());
        assert!(args.read_only().is_err());
        args.setup = None;
        args.approved = Some(h(9));
        args.output_packet = Some("packet".into());
        assert!(args.read_only().is_err());
    }

    #[test]
    fn start_needs_its_immediate_accepting_child_even_with_stalled_daa() {
        check_child(h(1), h(2), h(1), 10, 10).unwrap();
        assert!(check_child(h(1), h(1), h(1), 10, 10).is_err());
        assert!(check_child(h(1), h(3), h(2), 10, 10).is_err());
        assert!(check_child(h(1), h(2), h(1), 11, 10).is_err());
        assert!(check_child(h(1), Hash64::default(), h(1), 10, 10).is_err());
    }

    #[test]
    fn observations_need_full_build_identity_but_stability_is_a_separate_gate() {
        let mut row = Stability { point: h(1), anchor: h(2), parent_finality_point: h(3), rules_id: None, source_commit: None, stable: false };
        assert!(source(&row).is_err());
        for bad in ["0".repeat(40), "a".repeat(10), "g".repeat(40)] {
            row.source_commit = Some(bad);
            assert!(source(&row).is_err());
        }
        row.source_commit = Some("abcdef01".repeat(5));
        assert!(source(&row).is_ok());
        assert!(row.require(h(1), h(2)).is_err());
    }
}
