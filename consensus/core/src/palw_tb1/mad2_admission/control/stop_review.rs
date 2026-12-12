use super::{Action, AdmissionAuthorityReceipt, Control, Hash64};
use crate::{
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    tx::{Transaction, TransactionOutpoint},
};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub struct Review {
    control: Control,
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    assignment: Hash64,
    scope: (Hash64, Hash64),
    until: u64,
    daa: u64,
}

pub struct CheckedStop(Review);

impl Review {
    /// Reject unavailable, already stopped or changing contracts before opening any key.
    pub fn read(
        state: &PalwChainStateV2,
        params: &Params,
        model: Hash64,
        cause: Hash64,
        deadline: u64,
        fee: Option<TransactionOutpoint>,
    ) -> Option<Self> {
        let point = state.last_point()?;
        let daa = point.daa_score;
        if !(params.is_paid_devnet() || params.is_palw_testnet12_genesis())
            || !params.palw_common_admission_active_at(daa)
            || state.common_model_stopped(model)
            || cause == Hash64::default()
            || fee.is_some_and(|p| state.bond(&PalwBondKeyV2(p)).is_some() || state.qf1_supplier_input_reserved(p))
        {
            return None;
        }
        let profile = state.model_governance_profile_at(params, daa)?;
        let authority = state.mad2_admission_authority()?;
        let (predecessor, sequence) = state.model_safety_predecessor(model)?;
        let control = Control {
            model,
            artifact: state.class(&model)?.artifact_root,
            policy: authority.policy,
            version: authority.version,
            parent: point.block,
            predecessor,
            sequence,
            deadline,
            action: Action::Stop { cause },
        };
        let scope = state.model_safety_signing_scope(&control, params)?;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
        Some(Self {
            control,
            network,
            authority,
            assignment: control.role_assignment(profile),
            scope,
            until: profile.service_until_exclusive,
            daa,
        })
    }

    fn message(&self) -> Hash64 {
        Hash64::from_bytes(self.control.scoped_message(self.network, self.authority, self.assignment, self.scope))
    }

    pub fn view(&self) -> Value {
        let c = self.control;
        let Action::Stop { cause } = c.action else { unreachable!() };
        json!({"operation":"MODEL_STOP","model":c.model,"artifact":c.artifact,"cause":cause,
            "parent":c.parent,"daa":self.daa,"deadlineExclusive":c.deadline,"sequence":c.sequence,
            "predecessor":c.predecessor,"policy":c.policy,"version":c.version,"authority":self.authority.block,
            "roster":Hash64::from_bytes(self.authority.marker),"stopAssignment":self.assignment,
            "serviceUntilExclusive":self.until,"profile":self.scope.0,"rule":self.scope.1,
            "message":self.message(),"burnSompi":0})
    }

    /// The caller authenticates the pinned child header and its parent carriage.
    /// Neither the supplied JSON nor a parent-only review can select other terms.
    pub fn check_child(mut self, tip: Hash64, daa: u64, post_state: &Value) -> Option<CheckedStop> {
        if tip == self.control.parent || tip == Hash64::default() || daa < self.daa || daa >= self.control.deadline {
            return None;
        }
        self.control.parent = tip;
        self.daa = daa;
        (self.view() == *post_state).then_some(CheckedStop(self))
    }
}

impl CheckedStop {
    pub fn control(&self) -> Control {
        self.0.control
    }
    pub fn assignment(&self) -> Hash64 {
        self.0.assignment
    }
    pub fn scope(&self) -> (Hash64, Hash64) {
        self.0.scope
    }
    pub fn message(&self) -> Hash64 {
        self.0.message()
    }
    pub fn network(&self) -> [u8; 64] {
        self.0.network
    }
    pub fn view(&self) -> Value {
        self.0.view()
    }

    pub fn marker(&self, tx: &Transaction) -> Option<Hash64> {
        let r = self.0;
        let checked = super::verify_inner(
            std::slice::from_ref(tx),
            r.network,
            r.authority,
            |_| r.assignment,
            r.control.parent,
            r.daa,
            Some(|_: &Control| Some(r.scope)),
        )?;
        (checked.control == r.control).then(|| Hash64::from_bytes(checked.marker))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_tb1::{mad2_admission::control, mad2_quorum},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn scoped_stop_requires_exact_child_and_three_distinct_stop_signatures() {
        let h = Hash64::from_u64_word;
        let keys = (1..=4u8).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
        let assignment = control::assignment(1, 1, keys.iter().map(|k| k.verification_key.as_slice())).unwrap();
        let parent = Review {
            control: Control {
                model: h(1),
                artifact: h(2),
                policy: h(3),
                version: 1,
                parent: h(4),
                predecessor: None,
                sequence: 1,
                deadline: 44,
                action: Action::Stop { cause: h(5) },
            },
            network: [6; 64],
            authority: AdmissionAuthorityReceipt { block: h(7), marker: [8; 64], policy: h(3), version: 1 },
            assignment,
            scope: (h(9), h(10)),
            until: 100,
            daa: 41,
        };
        let mut live = parent;
        live.control.parent = h(11);
        live.daa = 42;
        let child = live.control.parent;
        assert!(parent.check_child(child, 42, &parent.view()).is_none());
        assert!(parent.check_child(child, 44, &live.view()).is_none());
        let mut changed = live;
        changed.control.sequence += 1;
        assert!(parent.check_child(child, 42, &changed.view()).is_none());
        let stop = parent.check_child(child, 42, &live.view()).unwrap();
        let carrier = |slots: &[u32], domain: &[u8]| {
            let mut bytes = control::SCOPED_TAG.to_vec();
            borsh::to_writer(&mut bytes, &live.control).unwrap();
            borsh::to_writer(&mut bytes, &live.scope).unwrap();
            bytes.extend(1u64.to_be_bytes());
            bytes.extend(1u32.to_be_bytes());
            for k in &keys {
                bytes.extend_from_slice(k.verification_key.as_slice());
            }
            bytes.extend(child.as_bytes());
            bytes.push(1);
            for &slot in slots {
                let sig = ml_dsa_87::sign(&keys[slot as usize].signing_key, &stop.message().as_bytes(), domain, [1; 32]).unwrap();
                bytes.extend(slot.to_be_bytes());
                bytes.extend_from_slice(sig.as_slice());
            }
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes)
        };
        let domain = live.control.scoped_domain();
        assert!(stop.marker(&carrier(&[0, 1, 3], domain)).is_some());
        assert!(stop.marker(&carrier(&[0, 1], domain)).is_none());
        assert!(stop.marker(&carrier(&[0, 1, 1], domain)).is_none());
        assert!(stop.marker(&carrier(&[0, 1, 3], mad2_quorum::SIGN_DOMAIN)).is_none());
    }
}
