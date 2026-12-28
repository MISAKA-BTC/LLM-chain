//! Keep at most the live and last withdrawn credit. A historical receipt
//! describes an earlier acceptance and never contributes a current balance.
use super::*;
use kaspa_consensus_core::evm::model_market::{MISAKA_MODEL_WRITER, send_action_claim_legacy_position_calldata};
use kaspa_rpc_core::pq_account::Migration;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PositionReceipt {
    root: Hash64,
    claim: Migration,
    binding: Hash64,
}

pub(super) fn matches_call(row: &Migration, id: &str, call: &EvmRequest<'_>) -> bool {
    row.valid() && format!("0x{}", row.transaction) == id
        && call.destination == Some(MISAKA_MODEL_WRITER.as_bytes()) && call.value == [0; 32]
        && call.data == send_action_claim_legacy_position_calldata(&row.model, &row.recipient).as_slice()
}

impl PositionReceipt {
    pub(super) fn new(scope: Hash64, acceptance: Acceptance, root: Hash64, claim: Migration) -> Result<Self, CliError> {
        if !acceptance.succeeded || acceptance.index != claim.transaction_index
            || root == Hash64::default() || acceptance.block == Hash64::default() || !claim.valid()
        {
            return Err(error("invalid saved POSITION acceptance"));
        }
        let binding = digest(&("falcon-position-credit-v1", scope, acceptance, root, claim))?;
        Ok(Self { root, claim, binding })
    }

    fn display(self, acceptance: Acceptance) -> Value {
        json!({"block":acceptance.block, "stateRoot":self.root, "receipt":self.claim.display()})
    }
}

pub(super) fn validate(saved: Observation, id: &str, call: &EvmRequest<'_>) -> CliResult {
    for (row, acceptance, evidence, migration) in [
        (saved.position, saved.accepted, saved.evidence, saved.migration),
        (saved.withdrawn_position, saved.withdrawn, saved.withdrawn_evidence, saved.withdrawn_migration),
    ] {
        let Some(row) = row else { continue };
        let accepted = acceptance.ok_or_else(|| error("saved POSITION receipt lacks its acceptance"))?;
        if evidence.is_none() || migration != Some(digest(&[row.claim.display()])?)
            || !matches_call(&row.claim, id, call)
            || PositionReceipt::new(saved.scope, accepted, row.root, row.claim)? != row
        {
            return Err(error("saved POSITION credit differs from this original call or receipt"));
        }
    }
    Ok(())
}

pub(super) fn attach(
    next: &mut Observation, previous: Option<Observation>, current: Option<PositionReceipt>, id: &str, call: &EvmRequest<'_>,
) -> Result<Value, CliError> {
    next.position = current;
    validate(*next, id, call)?;
    if let Some(old) = previous {
        for (prior, row) in [(old.accepted, old.position), (old.withdrawn, old.withdrawn_position)] {
            if row.is_some() && prior.is_some() && prior == next.accepted && row != current {
                return Err(error("same selected POSITION receipt now has a different state root or credit"));
            }
        }
    }
    let display = |(row, a): (PositionReceipt, Acceptance)| row.display(a);
    Ok(json!({
        "previous":previous.and_then(|s| s.position.zip(s.accepted)).map(display),
        "lastWithdrawn":next.withdrawn_position.zip(next.withdrawn).map(display),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::pq_account::Outcome;

    #[test]
    fn position_credit_history_survives_restart_repeated_removal_and_reselection() {
        let h = Hash64::from_u64_word;
        let scope = h(3);
        let claim = Migration {
            transaction:[8; 32].into(), transaction_index:2, log_index:3, sequence:1,
            model:h(9), recipient:h(10), outcome:Outcome::Credited(11),
        };
        let id = format!("0x{}", claim.transaction);
        let payload = send_action_claim_legacy_position_calldata(&claim.model, &claim.recipient);
        let call = EvmRequest {
            nonce:0, destination:Some(MISAKA_MODEL_WRITER.as_bytes()), value:[0; 32],
            gas_limit:0, max_fee:0, priority_fee:0, data:&payload,
        };
        let a = Acceptance { block:h(2), index:2, succeeded:true, gas_used:7 };
        let fact = PositionReceipt::new(scope,a,h(4),claim).unwrap();
        let fingerprint = Some(digest(&[claim.display()]).unwrap());
        let mut first = advance(scope,None,Some(a),None,Some(h(5)),fingerprint).unwrap().0;
        let history = attach(&mut first,None,Some(fact),&id,&call).unwrap();
        assert!(history["previous"].is_null() && history["lastWithdrawn"].is_null());
        let raw = serde_json::to_vec(&first).unwrap();
        let first: Observation = serde_json::from_slice(&raw).unwrap();
        validate(first,&id,&call).unwrap();
        assert!(validate(first,&format!("0x{}", "ab".repeat(32)),&call).is_err());
        let mut other = first;
        other.position.as_mut().unwrap().claim.recipient = h(80);
        assert!(validate(other,&id,&call).is_err());
        let mut removed = advance(scope,Some(first),None,Some(false),None,None).unwrap().0;
        let history = attach(&mut removed,Some(first),None,&id,&call).unwrap();
        assert_eq!(history["previous"],history["lastWithdrawn"]);
        assert_eq!(history["lastWithdrawn"]["receipt"]["creditedAtoms"], "1100000000");
        assert_eq!(history["lastWithdrawn"]["block"],a.block.to_string());
        let mut absent = advance(scope,Some(removed),None,Some(false),None,None).unwrap().0;
        let history = attach(&mut absent,Some(removed),None,&id,&call).unwrap();
        assert!(history["previous"].is_null());
        assert_eq!(history["lastWithdrawn"]["receipt"]["creditedRecipient"],h(10).to_string());
        let mut reselected = advance(scope,Some(absent),Some(a),None,Some(h(5)),fingerprint).unwrap().0;
        let wrong = PositionReceipt::new(scope,a,h(6),claim).unwrap();
        assert!(attach(&mut reselected,Some(absent),Some(wrong),&id,&call).is_err());
        attach(&mut reselected,Some(absent),Some(fact),&id,&call).unwrap();
        assert!(serde_json::to_vec(&reselected).unwrap().len() < MAX_OBSERVATION_BYTES);
        let b = Acceptance { block:h(7), ..a };
        let denied = Migration { outcome:Outcome::Refused(4), ..claim };
        let refused = PositionReceipt::new(scope,b,h(8),denied).unwrap();
        let mut replacement = advance(scope,Some(reselected),Some(b),Some(false),Some(h(11)),Some(digest(&[denied.display()]).unwrap())).unwrap().0;
        let history = attach(&mut replacement,Some(reselected),Some(refused),&id,&call).unwrap();
        assert_eq!(history["lastWithdrawn"]["receipt"]["creditedWhole"], "11");
        assert!(replacement.position.unwrap().claim.display()["creditedRecipient"].is_null());
        assert!(PositionReceipt::new(scope,Acceptance { succeeded:false, ..b },h(8),denied).is_err());
    }
}
