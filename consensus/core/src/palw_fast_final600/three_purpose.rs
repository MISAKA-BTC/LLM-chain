//! Explicit three-purpose publication policy. Old pair contracts retain their
//! bytes and domains; this type is only used by an adopted version-2 policy.
use super::{ConsensusTimeMs, ExecutionRoundRefV2, PurposeV2, cycle::PreparationPhasesV1};
use crate::Hash64;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_512};

pub const PURPOSES: [PurposeV2; 3] = [PurposeV2::Exec, PurposeV2::G14, PurposeV2::GateC];
pub fn index(purpose: PurposeV2) -> Option<usize> {
    PURPOSES.iter().position(|p| *p == purpose)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationWindowV2 {
    pub freeze_open_ms: u64,
    pub freeze_close_ms: u64,
    pub release_open_ms: u64,
    pub release_close_ms: u64,
    pub certificate_close_ms: u64,
}
impl PublicationWindowV2 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(self.freeze_open_ms < self.freeze_close_ms
            && self.freeze_close_ms <= self.release_open_ms
            && self.release_open_ms < self.release_close_ms
            && self.release_close_ms <= self.certificate_close_ms
            && self.certificate_close_ms < u64::MAX)
        {
            return Err("three-purpose publication needs explicit finite ordered windows");
        }
        Ok(())
    }
    pub fn absolute(&self, preparation_start: u64) -> Result<Self, &'static str> {
        self.validate()?;
        let add = |n| preparation_start.checked_add(n).ok_or("publication clock overflows");
        Ok(Self {
            freeze_open_ms: add(self.freeze_open_ms)?,
            freeze_close_ms: add(self.freeze_close_ms)?,
            release_open_ms: add(self.release_open_ms)?,
            release_close_ms: add(self.release_close_ms)?,
            certificate_close_ms: add(self.certificate_close_ms)?,
        })
    }
}
/// All offsets are from signed preparation_start, not a machine wall clock.
/// Windows are (open, close]; accepted prior-block ordering is also mandatory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CyclePublicationPolicyV2 {
    pub version: u16,
    pub windows: [PublicationWindowV2; 3],
    pub original_open_ms: u64,
    pub original_close_ms: u64,
    pub max_live_cycles: u32,
    pub max_registration_bytes: u32,
    pub max_close_bytes: u32,
}
impl CyclePublicationPolicyV2 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 2
            || self.max_live_cycles == 0
            || self.max_registration_bytes == 0
            || self.max_close_bytes < self.max_registration_bytes
            || self.original_open_ms >= self.original_close_ms
            || self.original_close_ms == u64::MAX
        {
            return Err("three-purpose policy lacks finite explicit capacity or Original window");
        }
        for window in self.windows {
            window.validate()?;
        }
        if self.windows[0].certificate_close_ms > self.original_open_ms
            || self.windows[1..].iter().any(|w| w.freeze_open_ms < self.original_close_ms)
        {
            return Err("independent review cannot publish before its actual Original set freezes");
        }
        Ok(())
    }
    pub fn check_preparation(&self, phases: &PreparationPhasesV1) -> Result<(), &'static str> {
        self.validate()?;
        phases.validate()?;
        if phases.ready_end_ms > self.windows[0].freeze_open_ms {
            return Err("EXEC freeze precedes the signed joint Ready cut");
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/three-purpose/policy/v2", self)
    }
    pub fn window(&self, phases: &PreparationPhasesV1, start: u64, purpose: PurposeV2) -> Result<PublicationWindowV2, &'static str> {
        self.check_preparation(phases)?;
        let index = index(purpose).ok_or("legacy purpose is not a three-purpose round")?;
        self.windows[index].absolute(start.checked_sub(phases.lead_ms).ok_or("preparation clock underflows")?)
    }
    pub fn original_window(&self, phases: &PreparationPhasesV1, start: u64) -> Result<(u64, u64), &'static str> {
        self.check_preparation(phases)?;
        let prep = start.checked_sub(phases.lead_ms).ok_or("preparation clock underflows")?;
        Ok((
            prep.checked_add(self.original_open_ms).ok_or("Original clock overflows")?,
            prep.checked_add(self.original_close_ms).ok_or("Original clock overflows")?,
        ))
    }
    pub fn end(&self, phases: &PreparationPhasesV1, start: u64) -> Result<ConsensusTimeMs, &'static str> {
        let end = PURPOSES.into_iter().try_fold(0, |end, p| self.window(phases, start, p).map(|w| end.max(w.certificate_close_ms)))?;
        Ok(ConsensusTimeMs(end))
    }
}
pub fn digest<T: BorshSerialize>(domain: &[u8], value: &T) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(domain)
            .chain_update(borsh::to_vec(value).expect("bounded three-purpose contract"))
            .finalize()
            .into(),
    )
}

/// Native prior-queue projection, with three separately domain-bound contexts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct CyclePlanV2 {
    pub version: u16,
    pub lease: Hash64,
    pub cycle_sequence: u64,
    pub source_anchor: Hash64,
    pub registration_set: Hash64,
    pub contexts: [Hash64; 3],
}
impl CyclePlanV2 {
    pub fn round_refs(
        &self,
        lease: &super::cycle::CycleLeaseV1,
        profile: &super::FastFinalProfileV1,
    ) -> Result<[ExecutionRoundRefV2; 3], &'static str> {
        lease.validate(profile)?;
        let policy = profile.publication.ok_or("three-purpose publication policy absent")?;
        policy.check_preparation(&lease.phases)?;
        if self.version != 2
            || self.lease != lease.id()
            || !lease.admits_sequence(self.cycle_sequence)
            || self.source_anchor == Hash64::default()
            || self.registration_set == Hash64::default()
            || self.contexts.contains(&Hash64::default())
            || self.contexts[0] == self.contexts[1]
            || self.contexts[0] == self.contexts[2]
            || self.contexts[1] == self.contexts[2]
        {
            return Err("three-purpose plan changes its bounded signed lease or contexts");
        }
        let start_ms = profile.cycle_start(self.cycle_sequence)?;
        let end_exclusive_ms = policy.end(&lease.phases, start_ms)?.0.checked_add(1).ok_or("cycle end overflows")?;
        Ok(std::array::from_fn(|i| ExecutionRoundRefV2 {
            version: 2,
            network: lease.network,
            profile: lease.profile,
            role_assignment: lease.role_assignment,
            role_epoch: lease.role_epoch,
            cycle_sequence: self.cycle_sequence,
            purpose: PURPOSES[i],
            source_anchor: self.source_anchor,
            context_commitment: digest(
                b"MISAKA/PALW/three-purpose/context/v2",
                &(self.lease, self.registration_set, policy.id(), PURPOSES[i], self.contexts[i]),
            ),
            start_ms,
            end_exclusive_ms,
        }))
    }
}
crate::palw_native_resource_v1::native_struct!(PublicationWindowV2;freeze_open_ms,freeze_close_ms,release_open_ms,release_close_ms,certificate_close_ms);
crate::palw_native_resource_v1::wire::wire_struct!(PublicationWindowV2;u64,u64,u64,u64,u64);
crate::palw_native_resource_v1::native_struct!(CyclePublicationPolicyV2;version,windows,original_open_ms,original_close_ms,max_live_cycles,max_registration_bytes,max_close_bytes);
crate::palw_native_resource_v1::wire::wire_struct!(CyclePublicationPolicyV2;u16,[PublicationWindowV2;3],u64,u64,u32,u32,u32);
crate::palw_native_resource_v1::native_struct!(CyclePlanV2;version,lease,cycle_sequence,source_anchor,registration_set,contexts);
crate::palw_native_resource_v1::wire::wire_struct!(CyclePlanV2;u16,Hash64,u64,Hash64,Hash64,[Hash64;3]);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_purpose_bytes_and_domains_are_unchanged() {
        for (purpose, byte, domain) in [
            (PurposeV2::Exec, 0, b"EXEC".as_slice()),
            (PurposeV2::Panel, 1, b"PANEL"),
            (PurposeV2::Role, 2, b"ROLE"),
            (PurposeV2::GateC, 3, b"GC2"),
            (PurposeV2::G14, 4, b"G14"),
        ] {
            assert_eq!(borsh::to_vec(&purpose).unwrap(), vec![byte]);
            assert_eq!(purpose.domain(), domain);
        }
        assert_eq!(index(PurposeV2::Role), None);
        assert_eq!(index(PurposeV2::Panel), None);
        assert_eq!(index(PurposeV2::GateC), Some(2));
    }
    #[test]
    fn no_default_or_overflow_publication_window() {
        let w = PublicationWindowV2 {
            freeze_open_ms: 2,
            freeze_close_ms: 3,
            release_open_ms: 4,
            release_close_ms: 5,
            certificate_close_ms: 6,
        };
        assert!(w.validate().is_ok());
        assert!(w.absolute(u64::MAX - 5).is_err());
        assert!(PublicationWindowV2 { release_open_ms: 2, ..w }.validate().is_err());
    }
}


/// The common fields are a compatibility projection only. They never certify
/// a legacy PANEL round: this wrapper separately binds Gate C and its policy.
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize,BorshSerialize,BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CycleTermsV2 {
    pub version:u16,
    pub common:super::CycleTermsV1,
    /// common.panel_round names G14 ONLY inside this distinct version-2 frame.
    pub gate_c_round:Hash64,
    pub publication_policy:Hash64,
}
impl CycleTermsV2 {
    pub const WIRE_BYTES:usize=2+super::CycleTermsV1::WIRE_BYTES+2*64;
    pub fn validate(&self)->Result<(),&'static str> {
        self.common.validate()?;
        if self.version!=2 || self.gate_c_round==Hash64::default() || self.publication_policy==Hash64::default()
            || [self.common.exec_round,self.common.panel_round].contains(&self.gate_c_round) {
            return Err("three-purpose registration lacks an independent Gate C round");
        }
        Ok(())
    }
    pub fn check_profile(&self,profile:&super::FastFinalProfileV1,daa:u64)->Result<(),&'static str> {
        self.validate()?;self.common.check_profile(profile,daa)?;
        if profile.publication.map(|p|p.id())!=Some(self.publication_policy) {
            return Err("three-purpose registration changes adopted publication policy");
        }
        Ok(())
    }
    pub fn rounds(&self)->[Hash64;3]{[self.common.exec_round,self.common.panel_round,self.gate_c_round]}
    pub fn id(&self)->Hash64{digest(b"MISAKA/PALW/three-purpose/registered-cycle/v2",self)}
}
pub mod registration;
crate::palw_native_resource_v1::native_struct!(CycleTermsV2;version,common,gate_c_round,publication_policy);
crate::palw_native_resource_v1::wire::wire_struct!(CycleTermsV2;u16,super::CycleTermsV1,Hash64,Hash64);
