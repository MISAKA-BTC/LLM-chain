//! Create public bootstrap files and four independent, valueless fixture enrollments.
use kaspa_consensus_core::{
    Hash64,
    config::drill::{
        PalwDrillKeyRoleV1, PalwDrillKeyV1, PalwDrillSaltV1, palw_t12_drill_fee_float_outpoint_v1, palw_t12_drill_genesis_utxos_v1,
    },
    palw_tb1::{bootstrap::Tb1BootstrapPlan, panel_policy::Tb1PanelPolicy, panel_reply_carrier::actor_id},
};
use kaspad_lib::private_integration::{
    enroll_private_tb1_holder, private_fow1_public_final_params, private_tb1_native_params, private_tb1_params, private_tb1_short_params,
};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[path = "tb1-ready-fixture/legacy_duty.rs"]
mod legacy_duty;
#[path = "tb1-ready-fixture/recovery_signing.rs"]
mod recovery_signing;

#[path = "tb1-ready-fixture/moe2_archive.rs"]
mod moe2_archive;
#[path = "tb1-ready-fixture/moe3_award.rs"]
mod moe3_award;
#[path = "tb1-ready-fixture/paid_qf1.rs"]
mod paid_qf1;
#[path = "tb1-ready-fixture/paid_bootstrap.rs"]
mod paid_bootstrap;

fn fixture_params(
    salt: &PalwDrillSaltV1,
    config: &Path,
    profile: &str,
) -> Result<kaspa_consensus_core::config::params::Params, String> {
    match profile {
        "tb1-v1" => private_tb1_params(salt, config),
        "fow1-paid-qf1-fast-v1" => kaspad_lib::private_integration::private_paid_qf1_fast_params(salt, config),
        "fow1-paid-qf1-v1" => kaspad_lib::private_integration::private_paid_qf1_params(salt, config),
        "fow1-public-final-v1" => private_fow1_public_final_params(salt, config),
        "tb1-short-v1" => private_tb1_short_params(salt, config),
        "tb1-native-v1" => private_tb1_native_params(salt, config),
        _ => Err("unknown TB1 fixture profile".into()),
    }
}

fn read_state(command: &str, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwStateCarriageV2, palw_tb1::qualification::QualifiedExecPanel,
    };
    let [config, profile, path, block, root, rest @ ..] = args else {
        return Err("expected CONFIG PROFILE CARRIAGE BLOCK ROOT".into());
    };
    let params = if matches!(command, "--t12-common-role-control" | "--t12-fund-short-freeze" | "--t12-fund-common-ready" | "--t12-fund-common-vss" | "--t12-fund-common-recovery" | "--t12-fund-recovery" | "--t12-fund-release-batch" | "--t12-bind-common-role-keys" | "--t12-role-lease-inventory" | "--t12-record-joint-ready" | "--read-t12-market" | "--read-t12-sell-payout" | "--read-t12-position" | "--read-t12-hex64-final" | "--execute-t12-hex64" | "--build-t12-hex64-close" | "--t12-vote-hex64" | "--t12-propose-hex64" | "--t12-enroll-mad2" | "--t12-review-mad2-enrollment" | "--t12-assign-model-capital" | "--t12-common-release-request" | "--t12-successor-custody") {
        if profile != "testnet-12" { return Err("expected testnet-12 for registered HEX64 execution".into()); }
        kaspa_consensus_core::config::params::palw_t12_shipped_params()
    } else {
        fixture_params(&PalwDrillSaltV1::from_bytes([31; 32]).unwrap(), config.as_ref(), profile)?
    };
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW V2 state".into()) };
    let mut bytes = Vec::new();
    fs::File::open(path)?.take((64 << 20) + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 << 20 {
        return Err("oversize TB1 state carriage".into());
    }
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bytes)?;
    let point = carriage.last_point.ok_or("missing TB1 state point")?;
    if point.block != block.parse::<Hash64>()? {
        return Err("TB1 state names another block".into());
    }
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, Some(root.parse()?), weightless, params.palw_canonical_work_daa())?;
    let committed = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(&state, &params)
        .ok_or("missing state commitment opening")?
        .committed_root();
    if command == "--t12-assign-model-capital" {
        let [header, request, fee] = rest else { return Err("expected HEADER_COMMITMENT ASSIGNMENT_JSON FUNDING_JSON".into()); };
        if header.parse::<Hash64>()? != committed { return Err("assignment selected header commitment differs".into()); }
        return paid_qf1::model_capital::assign(&params, &state, request.as_ref(), fee.as_ref());
    }
    if command == "--t12-vote-hex64" {
        let [header_root, manifest, request] = rest else {
            return Err("expected HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON VOTE_REQUEST_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed { return Err("vote header commitment differs".into()); }
        return paid_qf1::mad2_vote::execute(&params, &state, manifest.as_ref(), request.as_ref());
    }
    if command == "--t12-propose-hex64" {
        let [header_root, candidate, request] = rest else {
            return Err("expected HEADER_COMMITMENT HEX64_CANDIDATE_JSON PROPOSAL_REQUEST_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed {
            return Err("proposal selected header commitment differs".into());
        }
        return paid_qf1::hex64::propose(&params, &state, candidate.as_ref(), request.as_ref());
    }
    if command == "--t12-review-mad2-enrollment" {
        let (header_root, manifest, class) = match rest {
            [header, manifest] => (header, manifest, None),
            [header, manifest, class] => (header, manifest, Some(class.parse::<Hash64>()?)),
            _ => return Err("expected HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON [CLASS_ID]".into()),
        };
        if header_root.parse::<Hash64>()? != committed { return Err("review header commitment differs".into()); }
        return paid_qf1::enroll_mad2(&params, &state, manifest.as_ref(), None, class);
    }
    if command == "--t12-enroll-mad2" {
        let [header_root, manifest, funding] = rest else {
            return Err("expected HEADER_COMMITMENT PUBLIC_COMMITTEE_JSON FUNDING_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed {
            return Err("MAD2 selected header commitment differs".into());
        }
        return paid_qf1::enroll_mad2(&params, &state, manifest.as_ref(), Some(funding.as_ref()), None);
    }
    if command == "--t12-fund-common-vss" {
        let [header, purpose, cut, packet, fees] = rest else {
            return Err("expected HEADER_COMMITMENT PURPOSE PRECEDING_CUT SIGNED_VSS_PACKET FEE_JSON".into());
        };
        if header.parse::<Hash64>()? != committed || !params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("common duties inactive or selected header changed".into());
        }
        return paid_qf1::fund_common_vss(&params, &state, purpose, cut.parse()?, packet.as_ref(), fees.as_ref());
    }
    if command == "--t12-fund-short-freeze" {
        let [header, purpose, close, fees, files @ ..] = rest else {
            return Err("expected HEADER_COMMITMENT PURPOSE CLOSE FEE_JSON CERTIFICATE or VOTE_1 VOTE_2 VOTE_3".into());
        };
        if header.parse::<Hash64>()? != committed || !params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("common duties inactive or selected header changed".into());
        }
        return paid_qf1::fund_short_freeze(&params, &state, purpose, close.parse()?, fees.as_ref(), files);
    }
    if command == "--t12-fund-common-ready" {
        let [header, purpose, packet, fees] = rest else {
            return Err("expected HEADER_COMMITMENT PURPOSE SIGNED_READY_PACKET FEE_JSON".into());
        };
        if header.parse::<Hash64>()? != committed || !params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("common duties inactive or selected header changed".into());
        }
        return paid_qf1::fund_common_ready(&params, &state, purpose, packet.as_ref(), fees.as_ref());
    }
    if command == "--t12-common-role-control" {
        let [header_root, control, fees] = rest else {
            return Err("expected HEADER_COMMITMENT COMMON_CONTROL_JSON FUNDING_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed || !params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("common ROLE inactive or selected header commitment differs".into());
        }
        return paid_qf1::fund_common_role_control(&params, &state, control.as_ref(), fees.as_ref());
    }
    if command == "--t12-fund-common-recovery" {
        let [header, port, approved, signed, funding] = rest else {
            return Err("expected HEADER_COMMITMENT LOCAL_WRPC_JSON_PORT APPROVED_ASSIGNMENT SIGNED_CERTIFICATE FEE_JSON".into());
        };
        if header.parse::<Hash64>()? != committed {return Err("common recovery funding header differs".into());}
        return paid_qf1::fund_common_recovery(&params,&state,port.parse()?,approved.parse()?,signed.as_ref(),funding.as_ref());
    }
    if command == "--t12-fund-recovery" {
        let [header_root, signed_carrier, funding] = rest else {
            return Err("expected HEADER_COMMITMENT LEASE_REGISTRATION_EXPIRY_OR_RECOVERY_PAYLOAD FUNDING_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed || !params.palw_t12_initial_recovery_active_at(point.daa_score) {
            return Err("expected active testnet-12 recovery at the supplied commitment".into());
        }
        return paid_qf1::fund_recovery_control(&params, &state, signed_carrier.as_ref(), funding.as_ref());
    }
    if command == "--t12-fund-release-batch" {
        let [header_root, purpose, close, funding, packets @ ..] = rest else {
            return Err("expected HEADER_COMMITMENT EXEC|PANEL|ROLE CLOSE FUNDING_JSON SIGNED_HOLDER_PACKETS...".into());
        };
        if header_root.parse::<Hash64>()? != committed || !params.palw_t12_initial_recovery_active_at(point.daa_score) {
            return Err("expected active testnet-12 recovery at the supplied commitment".into());
        }
        return paid_qf1::fund_successor_batch(&params, &state, purpose, close.parse()?, funding.as_ref(), packets);
    }
    if command == "--t12-bind-common-role-keys" {
        let [header, assignment, slot, owner, custody, funding] = rest else {
            return Err("expected HEADER_COMMITMENT ASSIGNMENT SLOT OWNER_SEED CUSTODY FEE_JSON".into());
        };
        if header.parse::<Hash64>()? != committed { return Err("selected header commitment differs".into()); }
        return paid_qf1::common_role_keys(&params, &state, assignment.parse()?, slot.parse()?, owner.as_ref(), custody.as_ref(), funding.as_ref());
    }
    if command == "--t12-role-lease-inventory" {
        let [header_root, from, until] = rest else {
            return Err("expected HEADER_COMMITMENT DUTY_FROM_DAA DUTY_UNTIL_EXCLUSIVE_DAA".into());
        };
        if header_root.parse::<Hash64>()? != committed || !params.palw_t12_initial_recovery_active_at(point.daa_score) {
            return Err("expected active recovery at the supplied header commitment".into());
        }
        if params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("dedicated leases are historical at this selection point; use the common ROLE candidate set".into());
        }
        let (from, until) = (from.parse::<u64>()?, until.parse::<u64>()?);
        let mut leases = Vec::new();
        state.visit_tb1_role_leases(from, until, |id, lease, collateral| {
            leases.push(serde_json::json!({"lease":id, "owner":lease.owner, "funding":lease.funding.0,
                "lotIndex":lease.lot_index, "amountSompi":lease.amount_sompi, "bondCollateralSompi":collateral,
                "controlReservationIds":lease.control_reservations}));
            Ok(())
        })?;
        println!("{}", serde_json::json!({"point":point.block, "headerCommitment":committed, "dutyFromDaa":from,
            "dutyUntilExclusiveDaa":until, "ledgerBackedLeases":leases}));
        return Ok(());
    }
    if command == "--t12-record-joint-ready" {
        let [header_root, expected_plan, funding] = rest else {
            return Err("expected HEADER_COMMITMENT SUCCESSOR_PLAN FUNDING_JSON".into());
        };
        if header_root.parse::<Hash64>()? != committed || !params.palw_t12_initial_recovery_active_at(point.daa_score) {
            return Err("expected active testnet-12 recovery at the supplied commitment".into());
        }
        use kaspa_consensus_core::palw_tb1::{
            common_role::RoleSource, vss_public::successor_ready::{COMMON_JOINT_TAG, JOINT_READY_TAG},
        };
        let source = RoleSource::selected(&state)?.ok_or("missing authorized successor keys")?;
        let plan = expected_plan.parse::<Hash64>()?;
        let (selected_id, schedule, prior, tag) = match &source {
            RoleSource::Legacy(r) => (r.statement.successor, &r.plan, state.tb1_successor_joint_ready()?, JOINT_READY_TAG),
            RoleSource::Common(e) => (e.assignment, &e.plan, state.tb1_common_joint_ready(e.assignment)?, COMMON_JOINT_TAG),
        };
        let [exec, panel, _] = &schedule.rounds;
        if plan != selected_id || prior.is_some()
            || point.blue_score < exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
            || exec.vss_and_freeze_blue[5].saturating_sub(point.blue_score) < 2
            || point.daa_score >= exec.release_from_daa
        {
            return Err("joint Ready request differs from the plan, ledger or available window".into());
        }
        let fee = paid_qf1::recovery_fee_input(&state, funding.as_ref())?;
        let tx = paid_qf1::fund_joint_ready(&params, tag, plan, fee)?;
        println!("{}", serde_json::json!({"point":point.block,"plan":plan,"transaction":tx}));
        return Ok(());
    }
    if command == "--t12-common-release-request" {
        use kaspa_consensus_core::palw_tb1::{common_role::RoleSource, qualification::QualifiedExecPanel, rebootstrap::RecoveryPurpose};
        let [header, directory, purpose, close] = rest else { return Err("expected HEADER_COMMITMENT CUSTODY EXEC|PANEL CLOSE".into()) };
        if header.parse::<Hash64>()? != committed || !params.palw_tb1_common_roles_active_at(point.daa_score) {
            return Err("expected active common duty at the selected header commitment".into());
        }
        let close = close.parse::<Hash64>()?;
        let (purpose, preparation) = match purpose.as_str() {
            "EXEC" => (RecoveryPurpose::Exec, state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close))),
            "PANEL" => (RecoveryPurpose::Panel, state.tb1_panel_close(close).and_then(|r| r.exec_close_for(close))
                .and_then(|exec| state.tb1_exec_close_receipt(exec).and_then(|r| r.preparation_for(exec)))),
            _ => return Err("expected EXEC or PANEL".into()),
        };
        let assignment = state.tb1_common_preparation_assignment(preparation.ok_or("missing selected close")?)
            .ok_or("close has no common preparation")?;
        let Some(RoleSource::Common(epoch)) = RoleSource::for_schedule(&state, assignment)? else { return Err("missing original common duty".into()) };
        if assignment != epoch.assignment { return Err("close belongs to another common duty".into()); }
        let pair = QualifiedExecPanel::from_common_state(&state, &epoch)?;
        let round = if matches!(purpose, RecoveryPurpose::Exec) { pair.exec() } else { pair.panel() };
        if point.daa_score >= round.deadline_exclusive_daa { return Err("common release deadline passed".into()); }
        kaspad_lib::request_common_release(directory.as_ref(), &epoch, purpose, close)?;
        println!("{}", serde_json::json!({"selectedParent":point.block,"assignment":assignment,"round":epoch.round_ref(purpose),"requestedClose":close}));
        return Ok(());
    }
    if command == "--t12-successor-custody" {
        let [header_root, action, directory, extra @ ..] = rest else { return Err("expected HEADER_COMMITMENT provision|check HOLDER_DIRECTORY".into()) };
        if header_root.parse::<Hash64>()? != committed || !params.palw_t12_initial_recovery_active_at(point.daa_score) {
            return Err("expected an active recovery state at the selected header commitment".into());
        }
        let receipt = state.tb1_initial_recovery()?.ok_or("selected state has no authorized successor")?;
        if action == "request-release" {
            use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
            let [purpose, close] = extra else { return Err("expected EXEC|PANEL CLOSE".into()); };
            let close = close.parse::<Hash64>()?;
            let (purpose, preparation) = match purpose.as_str() {
                "EXEC" => (RecoveryPurpose::Exec, state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close))),
                "PANEL" => (RecoveryPurpose::Panel, state.tb1_panel_close(close).and_then(|p| state.tb1_exec_close_receipt(p.exec_close()))
                    .map(|exec| exec.preparation)),
                _ => return Err("expected EXEC or PANEL".into()),
            };
            let (exec, panel) = state.tb1_exec_panel_preparation(preparation.ok_or("missing close")?, point.block)
                .ok_or("missing selected preparation")?;
            let round = if matches!(purpose, RecoveryPurpose::Exec) { exec.round() } else { panel.round() };
            if round.schedule_id != receipt.statement.successor.as_bytes() || point.daa_score >= round.deadline_exclusive_daa {
                return Err("close differs from the live successor duty".into());
            }
            kaspad_lib::request_successor_release(directory.as_ref(), &receipt, purpose, close)?;
            println!("{}", serde_json::json!({"selectedParent":point.block,"round":receipt.round_ref(purpose),"requestedClose":close}));
            return Ok(());
        }
        if action == "fund-complaint" {
            use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
            let [purpose, dealer, index, funding] = extra else { return Err("expected PURPOSE DEALER COMPLAINT_INDEX FUNDING_JSON".into()) };
            let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose.as_str()).ok_or("unknown VSS purpose")?;
            if point.blue_score != receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[0] {
                return Err("expected state at the successor exchange deadline".into());
            }
            let fee = paid_qf1::recovery_fee_input(&state, funding.as_ref())?;
            let tx = paid_qf1::fund_complaint(&params, directory.as_ref(), &receipt, purpose, dealer.parse()?, point.block, index.parse()?, fee)?;
            println!("{}", serde_json::json!({"exchangeEnd": point.block, "round": receipt.round_ref(purpose), "transaction": tx}));
            return Ok(());
        }
        if action == "fund-correction" {
            use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
            let [purpose, holder, funding] = extra else { return Err("expected PURPOSE HOLDER FUNDING_JSON".into()) };
            let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose.as_str()).ok_or("unknown VSS purpose")?;
            if point.blue_score != receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[1] {
                return Err("expected state at the successor complaint deadline".into());
            }
            let fee = paid_qf1::recovery_fee_input(&state, funding.as_ref())?;
            let tx = paid_qf1::fund_correction(&params, directory.as_ref(), &receipt, purpose, holder.parse()?, point.block, fee)?;
            println!("{}", serde_json::json!({"complaintEnd": point.block, "round": receipt.round_ref(purpose), "transaction": tx}));
            return Ok(());
        }
        if action == "fund-consistent" {
            use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
            let [purpose, dealer, funding] = extra else { return Err("expected PURPOSE DEALER FUNDING_JSON at the reveal deadline".into()) };
            let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose.as_str()).ok_or("unknown VSS purpose")?;
            if point.blue_score != receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[2] {
                return Err("expected the state at the authorized reveal deadline".into());
            }
            let fee = paid_qf1::recovery_fee_input(&state, funding.as_ref())?;
            let tx = paid_qf1::fund_consistency(&params, directory.as_ref(), &receipt, purpose, dealer.parse()?, point.block, fee)?;
            println!("{}", serde_json::json!({"successor":receipt.statement.successor, "round":receipt.round_ref(purpose), "transaction":tx}));
            return Ok(());
        }
        if action == "fund-ready" {
            let [purpose,dealer,root_hex,rpc_block,funding]=extra else {return Err("expected PURPOSE DEALER TRANSCRIPT_ROOT CONSISTENT_CUT_RPC_BLOCK FUNDING_JSON".into());};
            use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryPurpose,qualification::Tb1VssEnd};
            let purpose=RecoveryPurpose::ORDERED.into_iter().find(|p|p.name()==purpose.as_str()).ok_or("unknown Ready purpose")?;
            let rpc:kaspa_rpc_core::RpcBlock=serde_json::from_reader(fs::File::open(rpc_block)?.take(4<<20))?;
            let block:kaspa_consensus_core::block::Block=rpc.try_into()?;
            if block.hash()!=point.block || kaspa_consensus_core::hashing::header::hash(&block.header)!=point.block ||
                block.header.blue_score!=receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[3] {
                return Err("expected selected state at the consistent-phase deadline".into());
            }
            let end=Tb1VssEnd{end_anchor:point.block.as_bytes(),transcript_root:root_hex.parse::<Hash64>()?.as_bytes()};
            let fee = paid_qf1::recovery_fee_input(&state, funding.as_ref())?;
            let tx=paid_qf1::fund_ready(&params,directory.as_ref(),&receipt,purpose,dealer.parse()?,end,fee)?;
            println!("{}",serde_json::json!({"successor":receipt.statement.successor,"round":receipt.round_ref(purpose),"transaction":tx}));
            return Ok(());
        }
        if action == "complaints" {
            use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
            let [purpose, dealer, rpc_block] = extra else { return Err("expected PURPOSE DEALER EXCHANGE_CUT_RPC_BLOCK".into()) };
            let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name()==purpose.as_str()).ok_or("unknown VSS purpose")?;
            let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_reader(fs::File::open(rpc_block)?.take(4 << 20))?;
            let block: kaspa_consensus_core::block::Block = rpc.try_into()?;
            let h = &block.header;
            if h.hash != point.block || kaspa_consensus_core::hashing::header::hash(h) != point.block ||
                h.blue_score != receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[0] {
                return Err("expected the state and header at the authorized exchange cut".into());
            }
            let messages = kaspad_lib::successor_complaints(directory.as_ref(), &receipt, purpose, dealer.parse()?, point.block)?;
            println!("{}", serde_json::json!({"exchangeEnd":point.block,"purpose":purpose.name(),
                "unsignedComplaints":messages.iter().map(|m| faster_hex::hex_string(m)).collect::<Vec<_>>()}));
            return Ok(());
        }
        if !extra.is_empty() { return Err("unexpected successor custody arguments".into()); }
        if action == "check-joint" {
            let joint = state.tb1_successor_joint_ready()?.ok_or("missing joint Ready in selected state")?;
            let qualification = kaspa_consensus_core::palw_tb1::qualification::SuccessorExecPanelQualification::from_ready(
                &state, &receipt, &joint,
            )?;
            let (holder, [exec, panel]) = kaspad_lib::check_successor_joint_custody(directory.as_ref(), &receipt, &joint)?;
            println!("{}", serde_json::json!({"plan":joint.plan, "jointReadyBlock":joint.block, "selectedState":point.block,
                "execQualificationRoot":Hash64::from_bytes(qualification.exec.root()), "panelQualificationRoot":Hash64::from_bytes(qualification.panel.root()),
                "qualificationPairCommitment":Hash64::from_bytes(qualification.rounds().commitment()),
                "holder":holder, "verifiedExecDealers":exec, "verifiedPanelDealers":panel}));
            return Ok(());
        }
        let initialize = match action.as_str() {
            "provision" => true,
            "check" => false,
            _ => return Err("unknown successor custody action".into()),
        };
        if initialize && receipt.plan.rounds.iter().any(|r| point.daa_score >= r.release_from_daa) {
            return Err("successor dealer preparation is too late for this state".into());
        }
        let (slot, [exec, panel, role], [exec_checks, panel_checks, role_checks]) = kaspad_lib::successor_dealer_custody(directory.as_ref(), &receipt, initialize)?;
        println!("{}", serde_json::json!({"successor":receipt.statement.successor, "stateBlock":point.block, "seat":slot, "dealerCustody":"verified",
            "crossChecks":{"EXEC":exec_checks,"PANEL":panel_checks,"ROLE":role_checks},
            "availableDealerInputs":{"EXEC":exec, "PANEL":panel, "ROLE":role}}));
        return Ok(());
    }
    if command == "--read-legacy-market" && rest.is_empty() {
        return legacy_duty::market(&params, &state, committed);
    }
    if command == "--read-legacy-retirement" {
        return legacy_duty::retirement(&params, &state, committed, rest);
    }
    if command == "--read-legacy-duty" {
        return legacy_duty::observe(&params, &state, committed, rest);
    }
    if command == "--read-moe2-worker-outputs" {
        return moe2_archive::observe(&state, &params, committed, rest);
    }
    if matches!(command, "--paid-service" | "--paid-service-ready" | "--paid-enroll" | "--paid-propose" | "--paid-vote" | "--paid-register" | "--paid-ready") {
        return paid_bootstrap::phase(&params, &state, committed, config.as_ref(), command, rest);
    }
    if command == "--read-paid-before-original" {
        return paid_qf1::before_original(&params, &state, committed, rest);
    }
    if command == "--read-paid-end" {
        let [header_root, args @ ..] = rest else { return Err("missing paid End header commitment".into()) };
        if header_root.parse::<Hash64>()? != committed { return Err("paid End selected header commitment differs".into()); }
        return paid_qf1::inspect_end(&params, &state, args);
    }
    if command == "--read-paid-qf1" {
        return paid_qf1::inspect(&params, &state, rest);
    }
    if command == "--read-t12-hex64-final" {
        return paid_qf1::inspect_public_final(&params, &state, committed, rest);
    }
    if command == "--execute-t12-hex64" {
        let [selected_root, request] = rest else { return Err("expected selected header commitment and execution request".into()) };
        if selected_root.parse::<Hash64>()? != committed { return Err("testnet-12 header commitment differs".into()); }
        return paid_qf1::hex64::execute(&params, &state, request.as_ref());
    }
    if command == "--execute-paid-qf1" {
        return paid_qf1::execute(&params, &state, config.as_ref(), rest);
    }
    if command == "--read-moe3-queue" {
        return moe3_award::queue(&state, committed, rest);
    }
    if command == "--read-moe3-service" {
        return moe3_award::service(&state, committed, rest);
    }
    if command == "--read-t12-sell-payout" {
        return moe3_award::sell_payout(&state, committed, rest);
    }
    if command == "--read-t12-position" {
        return moe3_award::public_position(&state, &params, committed, rest);
    }
    if matches!(command, "--read-moe3-market" | "--read-t12-market") {
        return moe3_award::market(&state, committed, rest);
    }
    if command == "--read-moe3-award" {
        return moe3_award::observe(&state, &params, committed, rest);
    }
    if command == "--prepare-producer" {
        let (index, seed_file) = match rest {
            [file] => (4, file),
            [slot, file] => (slot.parse::<usize>()?, file),
            _ => return Err("expected [seat] fresh seed file".into()),
        };
        if !(4..8).contains(&index) {
            return Err("seat overlaps holder funding or lies outside the fixture roster".into());
        }
        let close = state.tb1_exec_close_receipt(point.block).ok_or("missing retained EXEC close")?;
        let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let card = kaspa_consensus_core::config::drill::palw_t12_drill_cards_v1(&salt)
            .into_iter()
            .nth(index)
            .ok_or("missing producer seat")?;
        let bond = kaspa_consensus_core::config::drill::palw_t12_drill_premine_outpoint_v1(&salt, card.premine_index);
        let record =
            state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(bond)).ok_or("producer bond missing at EXEC close")?;
        if record.pubkey != card.bond.pubkey || !matches!(record.status, kaspa_consensus_core::palw_state_v2::PalwBondStatusV2::Active)
        {
            return Err("producer seat is not active under the enrolled key".into());
        }
        let fee = palw_t12_drill_fee_float_outpoint_v1(&salt, index as u32);
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(seed_file)?;
        file.write_all(faster_hex::hex_string(&card.bond.seed).as_bytes())?;
        file.sync_all()?;
        println!(
            "{}",
            serde_json::json!({"committedRoot":committed.to_string(),"freeze":Hash64::from_bytes(close.freeze_id).to_string(),
            "class":bundle.base_class_id.to_string(), "bond":format!("{}:{}",bond.transaction_id,bond.index),
            "fee":format!("{}:{}",fee.transaction_id,fee.index), "publicKey":faster_hex::hex_string(&card.bond.pubkey),
            "address":card.bond.address(params.prefix()).to_string()})
        );
        return Ok(());
    }
    if command == "--read-certificate-pair" {
        let [close] = rest else { return Err("expected original EXEC close block".into()) };
        let close = close.parse::<Hash64>()?;
        let pair = state.tb1_certificate_pair(close).map(|(exec, panel_close, panel)| serde_json::json!({
            "execCertificate":exec.to_string(), "panelClose":panel_close.to_string(), "panelCertificate":panel.to_string(),
        }));
        println!("{}", serde_json::json!({"point":point.block.to_string(), "committedRoot":committed.to_string(),
            "execClose":close.to_string(), "certificates":pair}));
        return Ok(());
    }
    if command == "--read-verifier-cut" {
        let close = state.tb1_exec_close_receipt(point.block).ok_or("missing retained EXEC close")?;
        let (exec, _) = state.tb1_exec_panel_preparation(close.preparation, point.block).ok_or("missing retained EXEC round")?;
        let policy = bundle.state.rfc0018_v1().ok_or("missing certification policy")?.certification;
        let deadline = exec.round().deadline_exclusive_daa;
        let maturity = |registered: u64| registered.saturating_add(policy.verifier_maturity_daa);
        let ages = || state.bonds_iter().map(|(_, bond)| maturity(bond.registered_daa));
        // Only age is considered. This is an upper bound on eligible bonds,
        // since the live draw also checks status, collateral and operator.
        println!(
            "{}",
            serde_json::json!({
                "committedRoot": committed.to_string(), "point":point.block.to_string(), "daa":point.daa_score,
                "execDeadlineExclusive":deadline, "registeredBonds":state.bonds_iter().count(),
                "verifierMaturityDaa":policy.verifier_maturity_daa, "firstBondAgeEligibleDaa":ages().min(),
                "ageEligibleByDeadline":ages().filter(|&daa| daa < deadline).count(), "draws":policy.m, "quorum":policy.k
            })
        );
        return Ok(());
    }
    if command == "--read-close" {
        let close = state.tb1_exec_close_receipt(point.block).ok_or("missing retained EXEC close")?;
        println!(
            "{}",
            serde_json::json!({"committedRoot":committed.to_string(), "block":point.block.to_string(), "preparation":close.preparation.to_string(),
            "freeze":Hash64::from_bytes(close.freeze_id).to_string()})
        );
        return Ok(());
    }
    let (preparation, build_args) = if command == "--build-t12-hex64-close" {
        let [selected_root, preparation, request] = rest else { return Err("expected header commitment, preparation and request".into()) };
        if selected_root.parse::<Hash64>()? != committed { return Err("testnet-12 header commitment differs".into()); }
        (preparation.parse()?, std::slice::from_ref(request))
    } else { (point.block, rest) };
    if command == "--build-t12-hex64-close" {
        let rounds = state.tb1_prepared_mining_pair(preparation, point.block)?.ok_or("no selected TB1 PREPARED")?;
        return paid_qf1::build(&params, &state, preparation, &rounds, build_args);
    }
    let (exec, panel) = state.tb1_exec_panel_preparation(preparation, point.block).ok_or("no retained TB1 preparation")?;
    let (eq, pq) = (exec.qualification(), panel.qualification());
    let rounds = QualifiedExecPanel::new(exec.round(), &eq, panel.round(), &pq)?;
    if command == "--build-paid-qf1-close" {
        return paid_qf1::build(&params, &state, preparation, &rounds, build_args);
    }
    if command == "--build-close" {
        let [parent, funding_tx, output, accepting_daa] = rest else {
            return Err("expected close parent and preparation change txid/output/accepting DAA".into());
        };
        return build_close(
            &params,
            point.block,
            &rounds,
            parent.parse()?,
            funding_tx.parse()?,
            serde_json::from_str(output)?,
            accepting_daa.parse()?,
        );
    }
    println!(
        "{}",
        serde_json::json!({"committedRoot":committed.to_string(),"marker":Hash64::from_bytes(rounds.commitment()).to_string(),
        "rounds":[Hash64::from_bytes(exec.round().id()).to_string(),Hash64::from_bytes(panel.round().id()).to_string()],
        "qualificationRoots":[Hash64::from_bytes(eq.root()).to_string(),Hash64::from_bytes(pq.root()).to_string()],
        "dealers":[eq.dealers(),pq.dealers()]})
    );
    Ok(())
}

/// One signed TIR registration, funded from the actual preparation transaction's change.
fn build_close(
    params: &kaspa_consensus_core::config::params::Params,
    preparation: Hash64,
    rounds: &kaspa_consensus_core::palw_tb1::qualification::QualifiedExecPanel,
    parent: Hash64,
    funding_tx: Hash64,
    output: kaspa_rpc_core::RpcTransactionOutput,
    accepting_daa: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_tb1::{
            exec_close_carrier::ExecCloseCarrier,
            exec_registration::{SignedExecRegistration, input_set_root},
            freeze::Tb1MiningClosure,
        },
        tx::TransactionOutpoint,
    };
    use libcrux_ml_dsa::ml_dsa_87;
    use misaka_palw_remote::tb1_exposure::exec_input::{ExecInputTerms, REGISTRATION_DOMAIN};
    const MODEL_ROOT: &str = "8e31580dc81f6548b9e440c9b6d45fe63bff1d42ed2dbb4b342bdb58fc4590f0b8210f10a2a23e6c352c866a4313004b547ec363997e5757d2bce31a6838eec4";
    const CLASS_ID: &str = "7a2616b4b132946d21b1d396c0a82f69a144fb7f692394314efb35e3f8bff1f231b857f174e1165ad92c65ce742e1bcc57dfb11e1e5eab02b67b8cf87436c625";
    const TOKENIZER: &str = "57c55fb228e8bb272c1d3e3a75eb8e7a238fe2e6a7ccc5e4cd6b874c1278fbc79342c2d466bc52d53000bb0de6de57cb196fc0a413c2751d45cfb69551615ac2";

    let mut target = [0; 33];
    target[1] = 0x80; // Private strict 256-bit ticket threshold. This test issues no ticket.
    let terms = ExecInputTerms {
        qf1: None,
        registration_anchor: preparation,
        candidate_set: [18; 64],
        beneficiary: [19; 64],
        model_root: MODEL_ROOT.parse().unwrap(),
        class_id: CLASS_ID.parse().unwrap(),
        tokenizer: TOKENIZER.parse().unwrap(),
        job_tokens: &[42, 108, 17],
        vocab: 49152,
        max_positions: 8192,
        decode_tokens: 1,
        max_leaves: 400_000,
        nonce: [20; 32],
        policy: [17; 64],
        difficulty: [21; 64],
        target,
        accounting: [22; 64],
        moe2_quote: None,
        open_daa: 0,
        deadline_exclusive_daa: rounds.panel().deadline_exclusive_daa.checked_add(25).ok_or("registration deadline overflow")?,
    };
    let owner = ml_dsa_87::generate_key_pair([82; 32]);
    let context = terms.registration_preimage(preparation, rounds, &owner.verification_key, 16)?;
    let key = kaspa_consensus_core::palw_tb1::exec_registration::registration_key(&context);
    let signature = ml_dsa_87::sign(&owner.signing_key, &key, REGISTRATION_DOMAIN, [83; 32]).map_err(|_| "owner signature")?;
    let funding_ref = funding_tx.as_bytes();
    let row = SignedExecRegistration { context: &context, owner_signature: &signature, slot: 7, funding_ref, quote_consent: None };
    let root = input_set_root(preparation, rounds.commitment(), &[(7, (key, funding_ref))].into()).map_err(|_| "input root")?;
    let closure =
        Tb1MiningClosure { round: *rounds.exec(), qual_root: rounds.exec_qual(), consumer_set_root: root, policy_root: terms.policy };
    let cap = params.max_block_mass as usize;
    let payload = ExecCloseCarrier::encode(&closure, preparation, Hash64::from_bytes(rounds.commitment()), &[row], 1, cap)
        .map_err(|_| "encode signed EXEC close")?;
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let payer = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, 0);
    if output.script_public_key != kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.payload) {
        return Err("preparation change does not belong to the fixture payer".into());
    }
    let funding = kaspa_consensus_core::tx::UtxoEntry::new(output.value, output.script_public_key, accepting_daa, false);
    let mut tx = kaspa_pq_validator_core::ValidatorKey::from_seed(payer.seed).build_tb1_exec_close_tx(
        payload,
        TransactionOutpoint::new(funding_tx, 0),
        &funding,
        1_000_000,
        cap,
    )?;
    tx.finalize();
    println!(
        "{}",
        serde_json::json!({"transaction":kaspa_rpc_core::RpcTransaction::from(&tx),"transactionId":tx.id().to_string(),
        "freeze":Hash64::from_bytes(closure.commitment(parent)).to_string(),"registrationKey":Hash64::from_bytes(key).to_string()})
    );
    Ok(())
}

fn describe(
    salt: &PalwDrillSaltV1,
    params: &kaspa_consensus_core::config::params::Params,
    plan: &Tb1BootstrapPlan,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    let rounds = plan.rounds(domain.as_bytes())?.map(|round| Hash64::from_bytes(round.id()).to_string());
    let heartbeat = PalwDrillKeyV1::derive(salt, PalwDrillKeyRoleV1::Heartbeat, 0);
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("paid plan requires native PALW clocks".into());
    };
    let minimum = kaspa_consensus_core::palw_producer_v2::palw_min_trace_retention_daa_at_v2(&bundle.state, plan.rounds[1][1]);
    let gate_c = kaspa_consensus_core::palw_rfc0018_v1::palw_gate_c_retention_extension_daa_v1(&bundle.state, plan.rounds[1][1]);
    Ok(
        serde_json::json!({"minimumTraceSpanDaa":minimum, "gateCRetentionExtensionDaa":gate_c,
        "heartbeatWorkLog2":params.heartbeat_work_log2_for_genesis(), "genesis":params.genesis.hash.to_string(), "genesisMs":params.genesis.timestamp,"pruningDepth":params.pruning_depth(),"finalityDepth":params.finality_depth(),"registrationFromDaa":params.private_moe2_registration_from(),"windows":plan.rounds, "rounds":rounds,
        "consensusParamsId": params.consensus_params_id().to_string(), "pay":heartbeat.address(kaspa_addresses::Prefix::Testnet).to_string()}),
    )
}

/// Replay a previously accepted native floor attempt using only its selected header
/// to derive the job. The retained capture is consulted after execution.
fn replay_attempt(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_attempt_v2::{attempt_id_v2, palw_attempt_job_v1, palw_network_domain_v2_for, palw_nonce_bucket_v1},
        palw_backend::PalwExecutionBackendV1,
        palw_mode_v2::PalwConsensusMode,
    };
    let [config, block_path, block_id, claim_id, capture, extra @ ..] = args else {
        return Err("expected CONFIG RPC_BLOCK BLOCK_ID CLAIM_ID CAPTURE [ANSWER]".into());
    };
    let params = fixture_params(&PalwDrillSaltV1::from_bytes([31; 32]).unwrap(), config.as_ref(), "tb1-short-v1")?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing native policy".into()) };
    let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_reader(fs::File::open(block_path)?.take(4 << 20))?;
    let block: kaspa_consensus_core::block::Block = rpc.try_into()?;
    let header = &block.header;
    if header.hash != block_id.parse()? || kaspa_consensus_core::hashing::header::hash(header) != header.hash
        || header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_COMMITTED_V2 {
        return Err("unexpected accepted header".into());
    }
    let env = kaspa_consensus_core::palw_attempt_material_v3::native_attempt_base_v3(&header.palw_commitment)?;
    env.validate_signature_v2(kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1)?;
    let a = env.attempt;
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if attempt_id_v2(&a) != claim_id.parse()? || a.class_id != bundle.base_class_id || a.network_domain != domain {
        return Err("unexpected claim, class or genesis domain".into());
    }
    let class = misaka_palw_base0::classes::resolve_class_v1(&bundle.court, a.class_id, a.artifact_root, &[])?;
    let backend = misaka_palw_base0::backend::Base0Backend::new(class)
        .with_step_ladder_cap(bundle.court.max_step_leaf_count()).with_prompt_ids_form(params.palw_prompt_ids_form_v1());
    let pre_pow = kaspa_consensus_core::hashing::header::pre_pow_hash_64(header);
    if a.challenge != kaspa_consensus_core::palw_attempt_v2::challenge_v2(domain, pre_pow, header.timestamp, header.nonce, a.class_id, &a.executor_bond) {
        return Err("attempt challenge differs from accepted header".into());
    }
    let anchor = backend.job_anchor_v1(domain, pre_pow, a.class_id, &a.executor_bond, palw_nonce_bucket_v1(header.nonce))
        .ok_or("missing job anchor")?;
    let (job, prompt) = backend.job_for_anchor(anchor)?;
    let job = palw_attempt_job_v1(job, params.palw_prefill_draw_active_at(header.daa_score));
    let answer_bytes = match extra {
        [] => None,
        [path] => {
            let mut bytes = Vec::new();
            fs::File::open(path)?.take((1 << 20) + 1).read_to_end(&mut bytes)?;
            if bytes.len() > 1 << 20 {
                return Err("oversize fixture answer".into());
            }
            let answer = kaspa_consensus_core::palw_attempt_v2::palw_attempt_answer_decode_v1(&bytes).ok_or("invalid answer envelope")?;
            if answer.anchor != anchor || !answer.prompt_token_ids.iter().map(|&id| id as usize).eq(prompt.iter().copied()) {
                return Err("answer names another job".into());
            }
            if backend.output_root_for_context_v1(&job, &answer.output_token_ids) != Some(a.output_root) {
                return Err("answer ids differ from signed output".into());
            }
            Some(bytes.len())
        }
        _ => return Err("expected at most one answer".into()),
    };
    let run = backend.execute(&job, &prompt)?;
    if (run.trace_root, run.output_root, run.execution_root, run.trace_manifest_root, run.trace_chunk_count)
        != (a.trace_root, a.output_root, a.execution_root, a.trace_manifest_root, a.trace_chunk_count) {
        return Err("replayed roots or chunk count differ from signed attempt".into());
    }
    let mut stored = Vec::new();
    fs::File::open(capture)?.take(run.material.len() as u64 + 1).read_to_end(&mut stored)?;
    if stored != run.material {
        return Err("replayed material differs from retained capture".into());
    }
    println!("{}", serde_json::json!({"claim":claim_id,"block":block_id,"acceptedDaa":header.daa_score,"anchor":anchor.to_string(),
        "traceRoot":a.trace_root.to_string(),"outputRoot":a.output_root.to_string(),"executionRoot":a.execution_root.to_string(),
        "manifestRoot":a.trace_manifest_root.to_string(),"chunks":a.trace_chunk_count,"matchedBytes":stored.len(),"matchedAnswerBytes":answer_bytes}));
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--t12-prepare-common-keys") {
        let args: Vec<_> = std::env::args_os().skip(2).collect();
        let [custody] = args.as_slice() else { return Err("expected CUSTODY_DIRECTORY".into()) };
        println!("{}", kaspad_lib::prepare_common_role_keys(Path::new(custody))?);
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--t12-sign-recovery") {
        return recovery_signing::run(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--paid-resume-seats") {
        return paid_bootstrap::resume_seats(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--build-moe3-source-request") {
        return moe3_award::source_request(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--read-moe3-funding") {
        return moe3_award::funding(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--material-holder") {
        let args = std::env::args().skip(2).collect::<Vec<_>>();
        let (config, profile, role, directory) = match args.as_slice() {
            [config, role, directory] => (config, "tb1-short-v1", role, directory),
            [config, profile, role, directory] => (config, profile.as_str(), role, directory),
            _ => return Err("expected CONFIG [PROFILE] request|answer NEW_DIRECTORY".into()),
        };
        let slot = match role.as_str() {
            "request" => 0,
            "answer" => 1,
            _ => return Err("unknown fixture material role".into()),
        };
        let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let config = Path::new(config);
        let params = fixture_params(&salt, config, profile)?;
        let policy: Tb1PanelPolicy = borsh::from_slice(&fs::read(config.join("panel.borsh"))?)?;
        let seed = [5; 32]; // First candidate in the fixture's key schedule.
        let actor = actor_id(&libcrux_ml_dsa::ml_dsa_87::generate_key_pair(seed).verification_key);
        if Some(policy.id()) != params.private_tb1_panel_policy() || !policy.candidates.iter().any(|&(id, weight)| id == actor && weight > 0) {
            return Err("material seat is absent from the pinned PANEL policy".into());
        }
        let payer = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, slot);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.payload);
        let dir = Path::new(directory);
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        let write = |name, bytes: &[u8]| fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join(name))?.write_all(bytes);
        write("ready-fee.seed", &payer.seed)?;
        if slot == 0 {
            write("panel-material.seed", &seed)?;
        }
        println!("{}", serde_json::json!({"actor":actor,"genesisHash":params.genesis.hash,"consensusParamsId":params.consensus_params_id().to_string(),
            "scriptPublicKey":script}));
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--replay-attempt") {
        return replay_attempt(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--describe") {
        let args = std::env::args().skip(2).collect::<Vec<_>>();
        let [config, profile] = args.as_slice() else { return Err("expected CONFIG PROFILE".into()) };
        let config = Path::new(config);
        let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
        let params = fixture_params(&salt, config, profile)?;
        let mut bytes = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(config.join("plan.borsh"))?
            .take(16385)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 16384 {
            return Err("oversize TB1 plan".into());
        }
        let plan: Tb1BootstrapPlan = borsh::from_slice(&bytes)?;
        if params.private_tb1_bootstrap_plan() != Some(plan.id()) {
            return Err("plan changed".into());
        }
        println!("{}", describe(&salt, &params, &plan)?);
        return Ok(());
    }
    if let Some(command) = std::env::args().nth(1).filter(|c| {
        matches!(c.as_str(), "--read-legacy-market" | "--read-legacy-retirement" | "--read-legacy-duty" | "--read-moe2-worker-outputs" | "--read-moe3-queue" | "--read-moe3-service" | "--read-moe3-market" | "--read-moe3-award" | "--read-preparation" | "--build-paid-qf1-close" | "--execute-paid-qf1" | "--t12-common-role-control" | "--t12-fund-short-freeze" | "--t12-fund-common-ready" | "--t12-fund-common-vss" | "--t12-fund-common-recovery" | "--t12-fund-recovery" | "--t12-fund-release-batch" | "--t12-bind-common-role-keys" | "--t12-role-lease-inventory" | "--t12-record-joint-ready" | "--read-t12-market" | "--read-t12-sell-payout" | "--read-t12-position" | "--read-t12-hex64-final" | "--execute-t12-hex64" | "--build-t12-hex64-close" | "--t12-vote-hex64" | "--t12-propose-hex64" | "--t12-enroll-mad2" | "--t12-review-mad2-enrollment" | "--t12-assign-model-capital" | "--t12-common-release-request" | "--t12-successor-custody" | "--read-paid-end" | "--read-paid-qf1" | "--read-paid-before-original" | "--paid-service" | "--paid-service-ready" | "--paid-enroll" | "--paid-propose" | "--paid-vote" | "--paid-register" | "--paid-ready" | "--build-close" | "--read-close" | "--read-verifier-cut" | "--read-certificate-pair" | "--prepare-producer")
    }) {
        return read_state(&command, &std::env::args().skip(2).collect::<Vec<_>>());
    }
    let path = std::env::args_os().nth(1).ok_or("usage: tb1-ready-fixture NEW_DIRECTORY")?;
    let path = Path::new(&path);
    let (quorum, windows) = match std::env::args().skip(3).collect::<Vec<_>>().as_slice() {
        [] => (false, [[17, 25, 48], [64, 78, 120]]),
        [mode] if mode == "--quorum" => (true, [[17, 25, 48], [64, 78, 120]]),
        // Leave room for both closes to cross the normal pruning horizon.
        // These fixed cuts only allow maturity; native settlement still decides release.
        [mode] if mode == "--maturity-quorum" => (true, [[17, 25, 200_000], [240_000, 300_000, 600_000]]),
        _ => return Err("unknown fixture funding or schedule mode".into()),
    };
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let keys = [1, 2, 3, 4, 5, 6, 7, 8].map(|i| libcrux_ml_dsa::ml_dsa_87::generate_key_pair([i; 32]).verification_key);
    let mut candidates = [4, 5, 6].map(|i| (actor_id(&keys[i]), 1));
    candidates.sort();
    let profile = std::env::args().nth(2).unwrap_or_else(|| "tb1-v1".to_owned());
    let fast = profile == "fow1-paid-qf1-fast-v1";
    let paid = fast || profile == "fow1-paid-qf1-v1";
    if fast && std::env::args().nth(3).as_deref() != Some("--quorum") {
        return Err("fast paid rehearsal requires --quorum and its fixed schedule".into());
    }
    let public_final = paid || profile == "fow1-public-final-v1";
    let seats = if public_final { 1 } else { 2 };
    let panel = Tb1PanelPolicy { candidates, seats, material_provider: keys[7].as_slice().try_into()?, max_originals: 1 };
    // MODEL_ADMISSION and MODEL_SAFETY have dedicated fixture keys, separate
    // from the TB1 holders, provider and the G14 replay candidates.
    use kaspa_consensus_core::palw_tb1::{mad2_admission::control, mad2_authority};
    let admission_terms = if public_final {
        let keys = |first: u8| (first..first + 4).map(|i| libcrux_ml_dsa::ml_dsa_87::generate_key_pair([i; 32]).verification_key).collect::<Vec<_>>();
        let safety = keys(191);
        let assignment = control::assignment(1, 1, safety.iter().map(|key| key.as_slice())).ok_or("invalid fixture safety roster")?;
        Some(mad2_authority::assignment_terms(assignment, 1, 1, 1, &keys(170))?)
    } else {
        None
    };
    // Allow DAA to start and the BFT registration to activate before exchange.
    let prefix = if paid { 48 } else { 0 };
    let windows = if prefix > 0 { [[17, 25, 200_000], [240_000, 300_000, 600_000]] } else { windows };
    let plan = Tb1BootstrapPlan {
        isolation: admission_terms.as_deref().map(mad2_authority::assignment_digest).unwrap_or(Hash64::from_bytes([17; 64])),
        holder_keys: [0, 1, 2, 3].map(|i| keys[i].as_slice().try_into().unwrap()),
        exchange_blue: prefix + 1,
        complaint_blue: prefix + 3,
        reveal_blue: prefix + 4,
        consistent_blue: prefix + 6,
        ready_blue: prefix + 13,
        rounds: if fast { kaspad_lib::private_integration::PRIVATE_PAID_FAST_ROUNDS } else { windows.map(|round| round.map(|height| height + prefix)) },
    };
    // Validate the committed fast profile before producing any holder files.
    let fast_params = if fast { Some(kaspad_lib::private_integration::private_paid_qf1_fast_plan_params(&salt, &plan, &panel)?) } else { None };
    if path == Path::new("--describe-paid-plan") {
        if !paid || !quorum { return Err("expected --describe-paid-plan PAID_PROFILE --quorum".into()); }
        let params = if let Some(params) = fast_params {
            params
        } else {
            kaspad_lib::private_integration::private_paid_qf1_plan_params(&salt, &plan, &panel)?
        };
        println!("{}", describe(&salt, &params, &plan)?);
        return Ok(());
    }
    fs::create_dir(path)?;
    let encoded = borsh::to_vec(&plan)?;
    fs::write(path.join("plan.borsh"), &encoded)?;
    fs::write(path.join("panel.borsh"), borsh::to_vec(&panel)?)?;
    if let Some(terms) = admission_terms {
        fs::write(path.join("admission-enrollment.payload"), mad2_authority::enrollment_payload(&plan, &terms)?)?;
    }
    let params = match fast_params { Some(params) => params, None => fixture_params(&salt, path, &profile)? };
    let genesis_utxos = palw_t12_drill_genesis_utxos_v1(&salt);
    let mut splits = Vec::new();
    let mut verifier_fees = Vec::new();
    for i in 0..4 {
        let holder = path.join(format!("holder-{i}"));
        fs::create_dir(&holder)?;
        fs::create_dir(holder.join("outbox"))?;
        fs::write(holder.join("plan.borsh"), &encoded)?;
        let fee_key = PalwDrillKeyV1::derive(&salt, PalwDrillKeyRoleV1::Bond, i);
        for (name, bytes) in
            [("signing.seed", [i as u8 + 1; 32]), ("storage.key", [i as u8 + 56; 32]), ("ready-fee.seed", fee_key.seed)]
        {
            fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(holder.join(name))?.write_all(&bytes)?;
        }
        let mut points: [[Option<String>; 4]; 2] = Default::default();
        let p = palw_t12_drill_fee_float_outpoint_v1(&salt, i);
        let mut preparation = None;
        let mut publication = None;
        let mut panel_close = None;
        let mut panel_material = None;
        let mut panel_answers = Vec::new();
        if quorum {
            // Three holders per dealer and three dealers per round, with a
            // distinct spendable child of the holder's fee float for each row.
            let assigned: Vec<_> = points
                .iter_mut()
                .flat_map(|round| round[..3].iter_mut().enumerate())
                .filter(|(dealer, _)| *dealer != i as usize)
                .collect();
            let mut split = kaspa_pq_validator_core::ValidatorKey::from_seed(fee_key.seed).build_funded_split_tx(
                p,
                &genesis_utxos[&p],
                1_000_000,
                assigned.len() + if i == 0 { 6 } else { 0 } + usize::from(params.private_paid_qf1())
                    + if fast { [4, 2, 2, 0][i as usize] } else { 0 },
                params.storage_mass_parameter,
            )?;
            split.finalize();
            if params.private_paid_qf1() {
                // The last change output belongs to this bond and is independent of TB1 custody.
                verifier_fees.push(format!("{}:{}", split.id(), split.outputs.len() - 1));
            }
            if i == 0 {
                fs::write(holder.join("panel.borsh"), borsh::to_vec(&panel)?)?;
                fs::create_dir(path.join("provider-outbox"))?;
                panel_close = Some(
                    serde_json::json!({"outpoint":format!("{}:{}",split.id(),assigned.len()+5),"assignments":"../provider-outbox"}),
                );
                let outboxes = [0, 1, 2, 3].map(|slot| format!("../holder-{slot}/outbox"));
                let batches = [1, 2].map(|offset| format!("{}:{}", split.id(), assigned.len() + offset));
                let certificates = [3, 4].map(|offset| format!("{}:{}", split.id(), assigned.len() + offset));
                publication =
                    Some(serde_json::json!({"outboxes":outboxes,"batch_outpoints":batches,"certificate_outpoints":certificates}));
                preparation =
                    Some(serde_json::json!({"outpoint": format!("{}:{}", split.id(), assigned.len()), "dealer_masks":[7,7]}));
            }
            if fast {
                let start = assigned.len() + if i == 0 { 6 } else { 0 };
                let pair = |offset: usize| [start + offset, start + offset + 1].map(|index| format!("{}:{index}", split.id()));
                if i == 0 {
                    for (offset, actor) in [(0, "public_last_chunk"), (2, "public_end")] {
                        panel_answers.push(serde_json::json!({"actor":actor,"discover_original":true,"outpoints":pair(offset)}));
                    }
                } else if i == 1 || i == 2 {
                    panel_material = Some(serde_json::json!({"public_request":true,"end_record":i == 2,"after_public_last_chunk":i == 2,"outpoints":pair(0)}));
                }
            }
            for (index, (_, point)) in assigned.into_iter().enumerate() {
                *point = Some(format!("{}:{index}", split.id()));
            }
            splits.push(serde_json::json!({"id":split.id().to_string(), "transaction":kaspa_rpc_core::RpcTransaction::from(&split)}));
        } else {
            points[(i % 2) as usize][i as usize] = Some(format!("{}:{}", p.transaction_id, p.index));
        }
        fs::write(
            holder.join("ready-fees.json"),
            {
                let mut fees = serde_json::json!({"outpoints":points,"maximum_fee_sompi":1_000_000,"preparation":preparation,"publication":publication,"panel_close":panel_close});
                if fast {
                    fees["panel_material"] = serde_json::json!(panel_material);
                    fees["panel_answers"] = serde_json::json!(panel_answers);
                }
                serde_json::to_vec(&fees)?
            },
        )?;
        enroll_private_tb1_holder(&params, &holder)?;
    }
    let mut meta = describe(&salt, &params, &plan)?;
    if params.private_paid_qf1() {
        let split=paid_bootstrap::fees(&params,&salt)?;
        let dir=path.join("paid");fs::create_dir(&dir)?;
        fs::write(dir.join("split.json"),serde_json::to_vec(&split)?)?;
        let card=kaspa_consensus_core::config::drill::palw_t12_drill_cards_v1(&salt);
        let mut panel=serde_json::Map::new();
        let write_seed=|name:&str, seed:[u8;32]| -> std::io::Result<()> {
            let mut file=fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join(name))?;
            file.write_all(&seed)?;file.sync_all()
        };
        write_seed("funding.seed",card[4].bond.seed)?;
        write_seed("producer.seed",card[5].bond.seed)?;
        write_seed("owner.seed",[82;32])?;
        for i in 5..=7u8 {
            let actor=actor_id(&libcrux_ml_dsa::ml_dsa_87::generate_key_pair([i;32]).verification_key);
            let name=format!("panel-{i}.seed");write_seed(&name,[i;32])?;
            panel.insert(actor.to_string(),serde_json::json!(dir.join(name).canonicalize()?));
        }
        let mut floor_seats = Vec::new();
        if verifier_fees.len() != 4 {
            return Err("paid fixture needs a four-holder funded quorum".into());
        }
        verifier_fees.push(format!("{}:19", split["id"].as_str().ok_or("invalid paid split ID")?));
        for i in 0..8usize {
            let key_path = dir.join(format!("floor-{i}.hex"));
            let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key_path)?;
            file.write_all(faster_hex::hex_string(&card[i].bond.seed).as_bytes())?;
            file.sync_all()?;
            let bond = kaspa_consensus_core::config::drill::palw_t12_drill_premine_outpoint_v1(&salt,card[i].premine_index);
            let fee = verifier_fees.get(i).cloned().unwrap_or_else(|| {
                let point = palw_t12_drill_fee_float_outpoint_v1(&salt, i as u32);
                format!("{}:{}", point.transaction_id, point.index)
            });
            floor_seats.push(serde_json::json!({"bond":format!("{}:{}",bond.transaction_id,bond.index),"key":key_path.canonicalize()?,
                "fee":fee,"address":card[i].bond.address(params.prefix()).to_string()}));
        }
        let outpoint=|i:usize| kaspa_consensus_core::config::drill::palw_t12_drill_premine_outpoint_v1(&salt,card[i].premine_index);
        meta["paid"]=serde_json::json!({"fundingBond":outpoint(4),"producerBond":outpoint(5),"panelKeys":panel,"floorSeats":floor_seats,"prefix":prefix,"split":split});
    }
    meta["splits"] = serde_json::json!(splits);
    println!("{meta}");
    Ok(())
}
