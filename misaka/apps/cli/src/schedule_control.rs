//! Offline preparation only. The native lifecycle reader checks canonical state
//! again when it encounters the funded transaction.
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
    credits: Vec<Credit>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credit {
    work: Hash64,
    purpose: ExecPurpose,
}

fn opening(mut request: Request, policy: &SchedulePolicy) -> Result<ReserveOpening, CliError> {
    let mut members = BTreeMap::new();
    for row in request.credits {
        if members.insert(row.work, row.purpose).is_some() {
            return Err(error("duplicate work in SCHEDULE reservation"));
        }
    }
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

pub(super) fn reserve(input: &Path, profile: &Path, output: &Path) -> CliResult {
    let request = serde_json::from_reader(BufReader::new(File::open(input).map_err(error)?)).map_err(error)?;
    let policy = serde_json::from_reader(BufReader::new(File::open(profile).map_err(error)?)).map_err(error)?;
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
