//! Add a registered model to a bond's current allocation without overwriting another pending assignment.
use super::{fund, randomness, read, recovery_fee_input, seed};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_bond_budget_v1::{
        PALW_CAPITAL_ASSIGNMENT_MLDSA87_CONTEXT_V1, PalwCapitalAssignmentRowV1, palw_capital_assignment_message_v1,
    },
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwBondStatusV2, PalwChainStateV2, PalwConsensusObjectV2},
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    model: Hash64,
    descriptor: Hash64,
    bond: TransactionOutpoint,
    expected_sequence: u64,
    amount_sompi: u64,
    owner_seed: PathBuf,
}

fn additional(
    row: &PalwCapitalAssignmentRowV1,
    model: Hash64,
    amount: u64,
    available: u64,
    limit: usize,
) -> Result<Vec<(Hash64, u64)>, &'static str> {
    if row.pending.is_some() {
        return Err("prior assignment is still seasoning");
    }
    if amount == 0 || row.effective.len() >= limit {
        return Err("zero assignment or model limit reached");
    }
    let total = row.effective.iter().try_fold(amount, |total, &(_, v)| total.checked_add(v)).ok_or("capital sum overflow")?;
    if total > available {
        return Err("insufficient unassigned collateral");
    }
    let index = row.effective.binary_search_by_key(&model, |&(m, _)| m).err().ok_or("bond already assigns capital to this model")?;
    let mut assignments = row.effective.clone();
    assignments.insert(index, (model, amount));
    Ok(assignments)
}

pub(crate) fn assign(
    params: &Params,
    state: &PalwChainStateV2,
    request: &Path,
    fees: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let input: Request = serde_json::from_slice(&read(request, 64 << 10)?)?;
    let point = state.last_point().ok_or("missing selected point")?;
    let daa = point.daa_score;
    let cut = params.palw_current_protocol_cut();
    let approval = state.effective_admission_at_cut(input.model, daa, cut).ok_or("missing effective MAD2 decision")?;
    if !approval.yes
        || approval.proposal.descriptor != input.descriptor
        || !state.model_mining_authorized_at_cut(input.model, daa, cut)
        || state.moe3_market(input.model).is_none()
    {
        return Err("expected an authorized descriptor and active MOE3 market".into());
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("expected PALW V2".into());
    };
    let mirror = bundle.state.bond_budget().ok_or("budget inactive")?;
    let epoch = mirror.allocation_epoch_at(daa).ok_or("allocation epoch inactive")?;
    let policy = mirror.allocation_at(daa).ok_or("allocation policy inactive")?;
    let bond = PalwBondKeyV2(input.bond);
    let record = state.bond(&bond).filter(|r| matches!(r.status, PalwBondStatusV2::Active)).ok_or("missing active bond")?;
    let row = state.bond_budget().and_then(|book| book.assignment_row(&bond)).cloned().unwrap_or_default();
    if row.sequence != input.expected_sequence {
        return Err("selected assignment sequence changed".into());
    }
    let sequence = row.sequence.checked_add(1).ok_or("assignment sequence exhausted")?;
    let assignments = additional(&row, input.model, input.amount_sompi, record.collateral, usize::from(policy.max_models_per_bond))?;
    let fee = recovery_fee_input(state, fees)?;
    let key = ml_dsa_87::generate_key_pair(seed(&input.owner_seed)?);
    if key.verification_key.as_slice() != record.pubkey.as_slice() {
        return Err("incorrect bond owner key".into());
    }
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let message = palw_capital_assignment_message_v1(domain, &bond, &assignments, sequence);
    let signature =
        ml_dsa_87::sign(&key.signing_key, message.as_byte_slice(), PALW_CAPITAL_ASSIGNMENT_MLDSA87_CONTEXT_V1, randomness()?)
            .map_err(|_| "assignment signing failed")?
            .as_slice()
            .to_vec();
    let object = PalwConsensusObjectV2::BondCapitalAssignedV1 { bond, assignments, sequence, signature };
    let bytes = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object })?;
    let funding_amount = fee.output.value;
    let tx = fund(&Config::new(params.clone()), fee, bytes)?;
    let paid = funding_amount.checked_sub(tx.outputs.first().ok_or("missing change")?.value).ok_or("invalid change")?;
    println!(
        "{}",
        serde_json::json!({"selectedParent":point.block,"model":input.model,"descriptor":input.descriptor,"bond":input.bond,
        "sequence":sequence,"assignedSompi":input.amount_sompi,"feeSompi":paid,"selectedEpoch":epoch,
        "seasoningEpochs":policy.seasoning_epochs,"transaction":tx})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_existing_amounts_and_pending_epoch() {
        let id = Hash64::from_u64_word;
        let row = PalwCapitalAssignmentRowV1 { sequence: 7, effective: vec![(id(1), 13), (id(3), 17)], ..Default::default() };
        assert_eq!(additional(&row, id(2), 20, 50, 3), Ok(vec![(id(1), 13), (id(2), 20), (id(3), 17)]));
        assert!(additional(&row, id(2), 21, 50, 3).is_err());
        assert!(additional(&row, id(3), 1, 50, 3).is_err());
        assert!(additional(&row, id(2), 1, 50, 2).is_err());
        let pending = PalwCapitalAssignmentRowV1 { pending: Some(Vec::new()), pending_since_epoch: 5, ..row };
        assert!(additional(&pending, id(2), 20, 50, 3).is_err());
    }
}
