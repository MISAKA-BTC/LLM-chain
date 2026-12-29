//! Optional read accompanying a selected asset detail. The V1 detail and
//! saved checkpoints remain unchanged. A retained key grants no authority.
use super::*;
use kaspa_consensus_core::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    pq_accounts::{
        FalconSchedule,
        wallet::{Authority, FalconRegistration},
    },
};

pub const VIEW: &str = "paid-pq-falcon-registration-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Credentials {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    account: Option<Authority>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    registration: Option<FalconRegistration>,
}

impl Credentials {
    pub fn read(registry: &PalwKernelRouteStateV1, owner: Hash64, schedule: FalconSchedule) -> std::io::Result<Self> {
        Ok(Self { account: Authority::read(registry, owner, schedule)?, registration: FalconRegistration::retained(registry, owner)? })
    }

    fn state(&self, schedule: FalconSchedule, daa: u64) -> Result<&'static str, &'static str> {
        let Some(row) = self.registration else {
            return if self.account.is_some_and(|a| a.falcon.is_some()) { Err(INVALID) } else { Ok("unregistered") };
        };
        let account = self.account.ok_or(INVALID)?;
        if row.account_generation > account.generation
            || row.key_digest == Hash64::default()
            || row.suite == 0
            || row.account_generation == account.generation && account.dual_required
        {
            return Err(INVALID);
        }
        let state = if row.account_generation < account.generation {
            "prior-account"
        } else if (row.policy_generation, row.suite) != (schedule.generation, schedule.suite) {
            "prior-profile"
        } else if daa < schedule.register_from {
            return Err(INVALID);
        } else {
            "bound"
        };
        let expected = (state == "bound").then_some((row.key_generation, row.key_digest));
        if account.falcon != expected {
            return Err(INVALID);
        }
        Ok(state)
    }

    pub fn display(&self, schedule: FalconSchedule, daa: u64) -> Result<Value, &'static str> {
        let state = self.state(schedule, daa)?;
        Ok(json!({"state":state,"accountGeneration":self.account.map(|a|a.generation.to_string()),
            "accountCommitment":self.account.map(|a|a.key_commitment),
            "dualRequired":self.account.map(|a|a.dual_required),
            "registration":self.registration.map(|r|json!({"accountGeneration":r.account_generation.to_string(),
                "policyGeneration":r.policy_generation.to_string(),"suite":r.suite.to_string(),
                "keyGeneration":r.key_generation.to_string(),"keyDigest":r.key_digest})),
            "spendingAuthorized":false,"independentRecovery":null}))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Selected {
    pub genesis: Hash64,
    pub owner: Hash64,
    pub tip: Hash64,
    pub block: Hash64,
    pub root: Hash64,
    pub epoch: u64,
    pub generation: u64,
    pub daa: u64,
    pub credentials: Credentials,
}

impl Selected {
    pub fn display(&self, schedule: FalconSchedule) -> Result<Value, &'static str> {
        Ok(json!({"genesis":self.genesis,"owner":self.owner,"selected":self.tip,"block":self.block,"stateRoot":self.root,
            "importEpoch":self.epoch.to_string(),"virtualGeneration":self.generation.to_string(),"daa":self.daa.to_string(),
            "credentials":self.credentials.display(schedule,self.daa)?}))
    }
    fn check(&self, subject: &Snapshot, detail: &Detail, schedule: FalconSchedule) -> Result<(), &'static str> {
        if detail.view != super::VIEW
            || self.genesis != schedule.genesis
            || self.genesis != detail.genesis
            || (self.owner, self.tip) != (subject.owner, subject.selected)
            || (self.owner, self.tip, self.block, self.root, self.daa)
                != (detail.owner, detail.selected, detail.block, detail.state_root, detail.daa)
            || !detail.matches_publication(Some(self.epoch), Some(self.generation))
            || self.block == self.tip && self.credentials.account != subject.account
            || self.credentials.account.is_some_and(|a| a.key_commitment == Hash64::default())
        {
            return Err(INVALID);
        }
        self.credentials.state(schedule, self.daa)?;
        Ok(())
    }
}

/// Caller holds the same session, account snapshot and publication bracket
/// as the asset detail. Missing support is unknown, never an empty slot.
pub async fn observe(
    api: &dyn RpcApi,
    subject: &Snapshot,
    detail: &Detail,
    schedule: FalconSchedule,
) -> Result<Option<Selected>, &'static str> {
    let request =
        GetPalwFenceScheduleRequest { view: VIEW.into(), key: format!("{}:{}:{}", subject.selected, subject.owner, detail.block) };
    let first = match api.get_palw_fence_schedule(request.clone()).await {
        Ok(value) if value.found && value.available => value,
        Ok(_) => return Ok(None),
        Err(crate::error::RpcError::General(s) | crate::error::RpcError::RpcSubsystem(s))
            if s.contains(&format!("unknown view '{VIEW}' (fence-schedule,")) =>
        {
            return Ok(None);
        }
        Err(_) => return Err(INVALID),
    };
    let decode = |raw: GetPalwFenceScheduleResponse| {
        if !raw.available || !raw.found || raw.view_json.len() > 8192 || raw.now_daa != detail.daa {
            return Err(INVALID);
        }
        let read: Selected = serde_json::from_str(&raw.view_json).map_err(|_| INVALID)?;
        read.check(subject, detail, schedule)?;
        Ok(read)
    };
    let read = decode(first)?;
    if read != decode(api.get_palw_fence_schedule(request).await.map_err(|_| INVALID)?)? {
        return Err(INVALID);
    }
    Ok(Some(read))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_daa_reimport_does_not_preserve_old_registration_observations() {
        let h = Hash64::from_u64_word;
        let schedule = FalconSchedule { genesis: h(5), generation: 2, suite: 7, register_from: 10, spend_from: 11 };
        let subject = Snapshot {
            selected: h(1),
            owner: h(3),
            network: h(4),
            daa: 55,
            normal_active: true,
            address: EvmAddress::from_bytes(kaspa_consensus_core::pq_accounts::internal_address(h(4), h(3))),
            account: None,
            evm_exists: false,
            nonce: 0,
            balance: Default::default(),
            deposit_locked: false,
            position_or_settlement: false,
        };
        let detail = Detail {
            import_epoch: 42,
            virtual_generation: 9_007_199_254_740_993,
            view: super::super::VIEW.into(),
            genesis: h(5),
            selected: subject.selected,
            owner: subject.owner,
            address: subject.address,
            block: subject.selected,
            daa: 55,
            state_root: h(6),
            header_palw_root: h(7),
            header_evm_root: h(8),
            normal_active: true,
            freeze: None,
            positions: vec![],
            migrations: vec![],
        };
        let read = Selected {
            genesis: h(5),
            owner: h(3),
            tip: h(1),
            block: h(1),
            root: h(6),
            epoch: 42,
            generation: detail.virtual_generation,
            daa: 55,
            credentials: Credentials { account: None, registration: None },
        };
        assert!(read.check(&subject, &detail, schedule).is_ok());
        for stale in [
            Selected { epoch: 43, ..read },
            Selected { generation: read.generation + 1, ..read },
            Selected { block: h(9), ..read },
            Selected { root: h(10), ..read },
            Selected { owner: h(11), ..read },
        ] {
            assert!(stale.check(&subject, &detail, schedule).is_err());
        }
        assert!(serde_json::from_str::<Credentials>(r#"{"account":null}"#).is_err());
    }

    #[test]
    fn retained_generation_cannot_replace_a_rotated_account_or_schedule() {
        let h = Hash64::from_u64_word;
        let schedule = FalconSchedule { generation: 5, suite: 8, register_from: 11, spend_from: 14, genesis: h(2) };
        let old = FalconRegistration { account_generation: 12, policy_generation: 5, suite: 8, key_generation: 7, key_digest: h(6) };
        let mut account = Authority { generation: 13, key_commitment: h(1), dual_required: false, falcon: None };
        let read = |a| Credentials { account: Some(a), registration: Some(old) };
        assert_eq!(read(account).state(schedule, 11).unwrap(), "prior-account");
        account.falcon = Some((7, h(6)));
        assert!(read(account).state(schedule, 11).is_err());
        account.generation = 12;
        assert_eq!(read(account).state(schedule, 11).unwrap(), "bound");
        assert!(read(account).state(schedule, 10).is_err());
        let other = FalconSchedule { generation: 6, ..schedule };
        assert!(read(account).state(other, 11).is_err());
        account.falcon = None;
        assert_eq!(read(account).state(other, 11).unwrap(), "prior-profile");
        assert_eq!(read(account).display(other, 11).unwrap()["spendingAuthorized"], false);
    }
}
