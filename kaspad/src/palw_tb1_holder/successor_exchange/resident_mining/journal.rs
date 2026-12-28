//! Read-only index over the original signed groups. Never release an input
//! on a reorg or infer a new fee grant from a missing publication.
use super::*;
use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct SignedGroups {
    spent: HashMap<TransactionOutpoint, Hash64>,
    sealed: HashMap<(u8, Hash64), Hash64>,
}

impl SignedGroups {
    // EXEC is parent-bound. A material request and its replies may advance
    // to another coordinate. An Original and Final have one exact outcome.
    pub(super) fn permits(&self, kind: u8, subject: Hash64, group: Hash64) -> bool {
        self.sealed.get(&(kind, subject)).is_none_or(|prior| *prior == group)
    }

    pub(super) fn has_original(&self, offer: Hash64) -> bool {
        self.sealed.contains_key(&(3, offer))
    }

    pub(super) fn check_input(&self, point: TransactionOutpoint, group: Hash64) -> io::Result<()> {
        if self.spent.get(&point).is_some_and(|prior| *prior != group) {
            return Err(invalid("SigningStateUncertain: resident groups share a fee input"));
        }
        Ok(())
    }

    pub(super) fn check(&self, row: &Saved) -> io::Result<()> {
        if !self.permits(row.kind, row.subject, row.group) {
            return Err(invalid("SigningStateUncertain: resident Original, Final or Award changed after signing"));
        }
        let mut seen = HashSet::new();
        for tx in &row.transactions {
            let [input] = tx.inputs.as_slice() else {
                return Err(invalid("SigningStateUncertain: resident carrier lost its single input"));
            };
            if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || input.signature_script.is_empty()
                || !seen.insert(input.previous_outpoint)
            {
                return Err(invalid("SigningStateUncertain: invalid signed resident carrier or repeated input"));
            }
            self.check_input(input.previous_outpoint, row.group)?;
        }
        Ok(())
    }

    // Only after checking the entire row and making it durable.
    pub(super) fn remember(&mut self, row: &Saved) {
        if matches!(row.kind, 1 | 3 | 5) {
            self.sealed.insert((row.kind, row.subject), row.group);
        }
        for tx in &row.transactions {
            self.spent.insert(tx.inputs[0].previous_outpoint, row.group);
        }
    }
}

// A group ID commits to the unsigned payloads, not to the fee payer's
// transaction bytes. Compare every signed member, in publication order.
// Check the saved source, never treat this mailbox as a receipt.
pub(super) fn check_notice(packet: &serde_json::Value, row: &Saved, genesis: Hash64, profile: Hash64) -> io::Result<Hash64> {
    let damaged = || invalid("SigningStateUncertain: resident mailbox differs from its signed journal");
    let hash = |value: &serde_json::Value| serde_json::from_value::<Hash64>(value.clone()).map_err(|_| damaged());
    let parent = hash(&packet["selectedParent"])?;
    let deadline = packet["deadlineExclusive"].as_u64().ok_or_else(damaged)?;
    let stage = &packet["stage"];
    let subject = match (row.kind, stage["kind"].as_str()) {
        (0, Some("exec")) => hash(&stage["cycle"])?,
        (1, Some("final")) => {
            let terms: kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms =
                serde_json::from_value(stage["terms"].clone()).map_err(|_| damaged())?;
            terms.check_group(&row.transactions).map_err(|_| damaged())?;
            if terms.deadline_exclusive != deadline {
                return Err(damaged());
            }
            terms.claim
        }
        (2, Some("supply")) | (4, Some("work_fault" | "material_request")) | (5, Some("award")) => hash(&stage["claim"])?,
        (3, Some("original")) => hash(&stage["offer"])?,
        _ => return Err(damaged()),
    };
    let members = packet["transactions"].as_array().ok_or_else(damaged)?;
    if packet.as_object().is_none_or(|fields| fields.len() != 9)
        || stage.as_object().is_none_or(|fields| fields.len() != 2)
        || packet["version"].as_u64() != Some(2)
        || hash(&packet["genesis"])? != genesis
        || hash(&packet["profile"])? != profile
        || hash(&packet["groupId"])? != row.group
        || parent == Hash64::default()
        || matches!(deadline, 0 | u64::MAX)
        || subject != row.subject
        || members.len() != row.transactions.len()
    {
        return Err(damaged());
    }
    for (encoded, tx) in members.iter().zip(&row.transactions) {
        if *encoded != serde_json::to_value(kaspa_rpc_core::RpcTransaction::from(tx))? {
            return Err(damaged());
        }
    }
    Ok(parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionInput;

    fn row(group: u64, subject: u64, kind: u8, fee: u64) -> Saved {
        let h = Hash64::from_u64_word;
        let mut tx = Transaction::default();
        tx.subnetwork_id = SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.inputs.push(TransactionInput::new(TransactionOutpoint::new(h(fee), 0), vec![1], 0, 0));
        tx.finalize();
        Saved { group: h(group), subject: h(subject), kind, lease: h(7), payloads: vec![vec![]], transactions: vec![tx] }
    }

    #[test]
    fn replay_keeps_signed_duty_and_inputs_without_sealing_other_jobs() {
        let first = row(1, 10, 3, 20);
        let mut index = SignedGroups::default();
        index.check(&first).unwrap();
        index.remember(&first);
        assert!(index.has_original(first.subject));
        assert!(!index.has_original(Hash64::from_u64_word(11)));
        index.check(&first).unwrap();
        assert!(index.check(&row(2, 10, 3, 21)).is_err());
        assert!(index.check(&row(2, 11, 3, 20)).is_err());
        index.check(&row(2, 11, 3, 21)).unwrap();
        let mut pair = row(3, 10, 2, 22);
        pair.transactions.push(pair.transactions[0].clone());
        assert!(index.check(&pair).is_err());
        pair.transactions.pop();
        index.check(&pair).unwrap();
        index.remember(&pair);
        index.check(&row(4, 10, 2, 23)).unwrap();
        index.remember(&row(5, 10, 1, 24));
        assert!(index.check(&row(6, 10, 1, 25)).is_err());
        let award = row(7, 10, 5, 26);
        index.check(&award).unwrap();
        index.remember(&award);
        index.check(&award).unwrap();
        assert!(index.check(&row(8, 10, 5, 27)).is_err());
        assert!(index.check(&row(8, 11, 5, 26)).is_err());
        index.check(&row(8, 11, 5, 27)).unwrap();
    }

    #[test]
    fn same_payload_id_cannot_hide_a_changed_fee_signature_in_the_outbox() {
        let h = Hash64::from_u64_word;
        let mut saved = row(1, 10, 3, 20);
        let packet = serde_json::json!({
            "version":2, "payerPolicy":h(7), "genesis":h(1), "profile":h(2), "groupId":saved.group,
            "selectedParent":h(3), "deadlineExclusive":10,
            "stage":{"kind":"original","offer":saved.subject},
            "transactions":[kaspa_rpc_core::RpcTransaction::from(&saved.transactions[0])]
        });
        assert_eq!(check_notice(&packet, &saved, h(1), h(2)).unwrap(), h(3));
        assert!(check_notice(&packet, &saved, h(1), h(4)).is_err());
        let mut another = packet.clone();
        another["stage"] = serde_json::json!({"kind":"award","claim":saved.subject});
        assert!(check_notice(&another, &saved, h(1), h(2)).is_err());
        let mut award = saved.clone();
        award.kind = 5;
        assert_eq!(check_notice(&another, &award, h(1), h(2)).unwrap(), h(3));
        another["deadlineExclusive"] = serde_json::json!(u64::MAX);
        assert!(check_notice(&another, &award, h(1), h(2)).is_err());
        saved.transactions[0].inputs[0].signature_script[0] ^= 1;
        assert!(check_notice(&packet, &saved, h(1), h(2)).is_err());
    }
}
