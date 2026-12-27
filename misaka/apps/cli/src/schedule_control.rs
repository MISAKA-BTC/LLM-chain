//! Manual preparation remains offline. The optional automatic mode observes
//! selected state and stages only pre-approved packets for the existing holder.
mod automatic;
use super::{CliError, CliResult, CreditTerminalAction, exit, paid_submission::persist_new};
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::exec_carrier::control::{ReserveOpening, terminal_payload},
    palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduleFreeze, SchedulePolicy},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufReader, Write},
    path::Path,
};

fn error(reason: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, reason.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    freeze: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    credits: Vec<Credit>,
    #[serde(default)]
    tx_budgets: Vec<TxRange>,
    automatic: Option<automatic::Settings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TxRange {
    budget: Hash64,
    first: u16,
    end_exclusive: u16,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credit {
    work: Hash64,
    purpose: ExecPurpose,
}

// Manual preparation and automatic replay must construct byte-identical
// sets. Neither the order of ranges nor the order of budgets is signed.
fn extend_tx_ranges(
    members: &mut BTreeMap<Hash64, ExecPurpose>,
    ranges: Vec<TxRange>,
    policy: &SchedulePolicy,
) -> CliResult {
    for range in ranges {
        if range.first >= range.end_exclusive {
            return Err(error("empty EXEC_TX permit range"));
        }
        for index in range.first..range.end_exclusive {
            let id =
                kaspa_consensus_core::palw_state_v2::exec_carrier::tx_budget::permit_id(range.budget, index, policy.allocation_policy)
                    .ok_or_else(|| error("EXEC_TX permit outside profile"))?;
            if members.insert(id, ExecPurpose::Transactions).is_some() || members.len() > policy.max_reservation_changes as usize {
                return Err(error("duplicate or excessive EXEC_TX reservation"));
            }
        }
    }
    Ok(())
}

fn opening(mut request: Request, policy: &SchedulePolicy) -> Result<ReserveOpening, CliError> {
    let mut members = BTreeMap::new();
    for row in request.credits {
        if members.insert(row.work, row.purpose).is_some() {
            return Err(error("duplicate work in SCHEDULE reservation"));
        }
    }
    extend_tx_ranges(&mut members, request.tx_budgets, policy)?;
    // The supplied root, when present, is an assertion about the canonical set.
    let asserted = request.freeze.remove("credit_set").map(serde_json::from_value::<Hash64>).transpose().map_err(error)?;
    request.freeze.insert("credit_set".into(), serde_json::to_value(Hash64::default()).map_err(error)?);
    let freeze: ScheduleFreeze = serde_json::from_value(serde_json::Value::Object(request.freeze)).map_err(error)?;
    if members.len() as u64 > freeze.end_slot_exclusive.saturating_sub(freeze.first_slot) {
        return Err(error("credit set exceeds the future slot range"));
    }
    let opening = ReserveOpening::new(freeze, members);
    if asserted.is_some_and(|root| root != opening.freeze.credit_set) {
        return Err(error("asserted SCHEDULE credit set differs from request"));
    }
    // Use the ledger codec to check the profile, slot window and count exactly
    // as the native reader does. Existing reservations are branch-local.
    ReserveOpening::decode(&opening.payload().map_err(error)?, policy).map_err(error)
}

pub(super) async fn reserve(ctx: &crate::node::Ctx, input: &Path, profile: &Path, output: &Path) -> CliResult {
    let mut request: Request = serde_json::from_reader(BufReader::new(File::open(input).map_err(error)?)).map_err(error)?;
    let policy = serde_json::from_reader(BufReader::new(File::open(profile).map_err(error)?)).map_err(error)?;
    if let Some(settings) = request.automatic.take() {
        if !request.credits.is_empty() || !request.tx_budgets.is_empty() {
            return Err(error("automatic SCHEDULE selection cannot mix manual credits"));
        }
        return automatic::run(ctx, settings, request.freeze, policy, output).await;
    }
    let opening = opening(request, &policy)?;
    let intent = opening.commitment().map_err(error)?;
    let packet = opening.payload().map_err(error)?;
    let destination = output.join(format!("reservation-{intent}.packet"));
    persist_new(&destination, |file| file.write_all(&packet).map_err(error))?;
    println!(
        "{}",
        serde_json::json!({"reservationIntent":intent,"reservation":opening.freeze.reservation,
        "creditSet":opening.freeze.credit_set,"credits":opening.credits.len(),"payloadBytes":packet.len(),"output":destination})
    );
    Ok(())
}

pub(super) fn terminal(
    action: CreditTerminalAction,
    network: Hash64,
    generation: u64,
    work: Hash64,
    reservation: Option<Hash64>,
    output: &Path,
) -> CliResult {
    let cancel = matches!(action, CreditTerminalAction::Cancel);
    if !cancel && reservation.is_none() {
        return Err(error("release requires the original reservation ID"));
    }
    if reservation == Some(Hash64::default()) {
        return Err(error("empty reservation ID"));
    }
    let packet = terminal_payload(cancel, network, generation, work, reservation).map_err(error)?;
    persist_new(output, |file| file.write_all(&packet).map_err(error))?;
    println!(
        "{}",
        serde_json::json!({"action":if cancel {"cancel"}else{"release"},"networkDomain":network,
        "policyGeneration":generation,"work":work,"reservation":reservation,"payloadBytes":packet.len(),"output":output})
    );
    Ok(())
}
