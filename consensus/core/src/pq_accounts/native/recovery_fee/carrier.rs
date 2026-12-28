//! Recognize isolated envelopes before ordinary validation shortcuts.
//! These tags are private to the integration profile. Classification can
//! exclude a transaction from ordinary spending, never authorize one.
use super::{
    isolated_v1::{self, Witness},
    ledger::{Operation, claimed_owner},
    transport, transport_v2,
    transport_v2::owner,
};
use crate::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsolatedCarrier {
    OwnerV1,
    FreezeV1,
    ActivateV1,
    VoteV2,
    ApplyV2,
    OwnerWindow,
    SuccessorSpend,
    Invalid,
}

impl IsolatedCarrier {
    pub fn uses_v2_funds(self) -> bool {
        matches!(self, Self::VoteV2 | Self::ApplyV2 | Self::OwnerWindow | Self::SuccessorSpend)
    }
}

pub fn isolated_carrier(tx: &Transaction) -> Option<IsolatedCarrier> {
    use IsolatedCarrier::*;
    let lifecycle = tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE;
    let body = tx.payload.as_slice();
    let prefix = |label: &[u8]| lifecycle && body.starts_with(label);
    let witness = tx.inputs.iter().any(|i| {
        let script = &i.signature_script;
        script.starts_with(isolated_v1::LABEL)
            || script.starts_with(transport_v2::FEE_TAG)
            || script.starts_with(b"PQWFEE01")
            || script.starts_with(b"PQWSPN01")
    });
    if prefix(transport_v2::VOTE_TAG) || prefix(transport_v2::APPLY_TAG) {
        return Some(if !transport_v2::is_frame(tx) {
            Invalid
        } else if prefix(transport_v2::VOTE_TAG) {
            VoteV2
        } else {
            ApplyV2
        });
    }
    if prefix(b"PQWREQ01") || prefix(b"PQWCAN01") || prefix(b"PQWFIN01") {
        return Some(if owner::is_frame(tx) { OwnerWindow } else { Invalid });
    }
    if prefix(transport::LABEL) || prefix(b"AUTH_RECOVER/V1") {
        if transport::is_freeze_payload(body) && !witness {
            return Some(FreezeV1);
        }
        if super::is_isolated_v1_frame(tx)
            && let Ok(w) = Witness::decode(&tx.inputs[0].signature_script)
        {
            return Some(match w.terms.operation {
                Operation::AuthRecover if claimed_owner(body).is_some() => OwnerV1,
                Operation::CryptoRecoveryActivate if transport::is_activation_payload(body) => ActivateV1,
                _ => Invalid,
            });
        }
        return Some(Invalid);
    }
    if !witness {
        return None;
    }
    Some(if owner::spend::is_frame(tx) { SuccessorSpend } else { Invalid })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        constants::TX_VERSION,
        tx::{TransactionInput, TransactionOutpoint},
    };

    #[test]
    fn isolated_tags_distinguish_paid_ballot_from_application_and_mixed_frames() {
        use IsolatedCarrier::*;
        let id = Hash64::from_u64_word(10);
        let mut fee = transport_v2::FEE_TAG.to_vec();
        fee.resize(32_480, 0);
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(TransactionOutpoint::new(id, 0), fee, u64::MAX, 1)],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            transport_v2::apply_payload(id, 7),
        );
        assert_eq!(isolated_carrier(&tx), Some(ApplyV2));
        tx.payload = transport_v2::vote_payload(id, 1, &[0; 29_792]).unwrap();
        assert_eq!(isolated_carrier(&tx), Some(VoteV2));
        tx.inputs[0].signature_script[0..8].copy_from_slice(b"PQWFEE01");
        assert_eq!(isolated_carrier(&tx), Some(Invalid));
        tx.inputs[0].signature_script.clear();
        assert_eq!(isolated_carrier(&tx), Some(Invalid));
        tx.payload.clear();
        assert_eq!(isolated_carrier(&tx), None);
    }
}
