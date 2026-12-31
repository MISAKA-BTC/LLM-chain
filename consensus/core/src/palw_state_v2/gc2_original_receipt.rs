//! Local state representation of a selected, version-specific Original and
//! its G14 approval. The ordinary G14 rows by themselves have no GC2 meaning.
use super::{PalwChainStateV2, PalwStateV2Error, TransitionBuilder, qf1_terminal_court::TABLE};
use crate::{
    Hash64,
    palw_gc2::{CertificationSubject, WorkContext, work_weight},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::publication::gc2::SelectedOriginalReceipt,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{self, ErrorKind};

mod consumed_owner;
pub(super) use consumed_owner::retain_attempt_consumption;
mod final_owner;
mod g14;
pub(super) use g14::retain_g14;
mod source;
pub(crate) use consumed_owner::{CONSUMED_ATTEMPT, matches_source as consumption_matches_source, read as read_attempt_consumption};
pub(crate) use final_owner::{FINAL_ATTEMPT, final_attempt_key};
pub(crate) use g14::g14_approval;
pub use source::Gc2ForfeitureAuthorization;
pub(super) use source::retain_source;
pub(crate) use source::{
    MAX_AUTHORIZATION_READ_BYTES, OriginalSource, SOURCE_PREFIX, authorization_read_bound, forfeiture_contract,
    forfeiture_sweep_preflight, read_source,
};
#[cfg(test)]
pub(crate) use source::{forfeiture_authorization_preflight, tests};

pub(super) const PREFIX: &[u8] = b"gc2/selected-original/v1/";

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct OriginalOpening {
    pub work: WorkContext,
    pub subject: CertificationSubject,
    pub original_block: Hash64,
    pub g14_block: Hash64,
    pub g14_approval: Hash64,
}

impl OriginalOpening {
    fn receipt(&self, id: Hash64, route: &PalwKernelRouteStateV1) -> io::Result<SelectedOriginalReceipt> {
        let original: Option<(Hash64, u64)> = route.aux_row(TABLE, &[b"R".as_slice(), id.as_byte_slice()].concat());
        let approval: Option<Hash64> = route.aux_row(TABLE, &[b"A".as_slice(), id.as_byte_slice()].concat());
        if self.subject.original_id != id
            || original.map(|(block, _)| block) != Some(self.original_block)
            || approval != Some(self.g14_block)
        {
            return Err(io::Error::new(ErrorKind::InvalidData, "GC2 receipt disagrees with its selected Original or G14"));
        }
        g14::check_opening(self, route)?;
        work_weight(&self.work.ticket_target, &self.subject.ticket).map_err(|_| ErrorKind::InvalidData)?;
        Ok(SelectedOriginalReceipt {
            execution_context: self.work.execution_context_id().map_err(|_| ErrorKind::InvalidData)?,
            subject: self.subject.subject_id().map_err(|_| ErrorKind::InvalidData)?,
            original_block: self.original_block,
            g14_block: self.g14_block,
            g14_approval: self.g14_approval,
        })
    }
}

pub(super) fn read_opening(route: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<OriginalOpening>> {
    let key = [PREFIX, id.as_byte_slice()].concat();
    route
        .aux
        .get(&(TABLE, key))
        .map(|raw| {
            let opening = borsh::from_slice::<OriginalOpening>(raw)?;
            opening.receipt(id, route)?;
            Ok(opening)
        })
        .transpose()
}

impl PalwChainStateV2 {
    pub fn gc2_selected_original_receipt(&self, id: Hash64) -> io::Result<Option<SelectedOriginalReceipt>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let key = [PREFIX, id.as_byte_slice()].concat();
        route.aux.get(&(TABLE, key)).map(|raw| borsh::from_slice::<OriginalOpening>(raw)?.receipt(id, route)).transpose()
    }
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    source::validate_snapshot(route)?;
    final_owner::validate_snapshot(route)?;
    consumed_owner::validate_snapshot(route)?;
    for ((_, key), raw) in
        route.aux.range((TABLE, PREFIX.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(PREFIX))
    {
        let id = Hash64::from_bytes(key[PREFIX.len()..].try_into().map_err(|_| ErrorKind::InvalidData)?);
        borsh::from_slice::<OriginalOpening>(raw)?.receipt(id, route)?;
    }
    Ok(())
}

/// Storage primitive for the signed admission owner. No production transition
/// calls this until it authenticates the GC2 pre-EXEC contract. The journal
/// preserves old bytes on disconnect and an exact repeat generates no delta.
pub(super) fn retain_original(builder: &mut TransitionBuilder<'_>, opening: &OriginalOpening) -> Result<(), PalwStateV2Error> {
    let mismatch = || PalwStateV2Error::DeltaMismatch("GC2 Original opening conflicts with selected admission");
    let route = builder.state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let id = opening.subject.original_id;
    opening.receipt(id, route).map_err(|_| mismatch())?;
    let key = [PREFIX, id.as_byte_slice()].concat();
    if let Some(raw) = route.aux.get(&(TABLE, key.clone())) {
        return if &borsh::from_slice::<OriginalOpening>(raw).map_err(|_| mismatch())? == opening { Ok(()) } else { Err(mismatch()) };
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(opening))
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_mode_v2::PalwConsensusMode,
        palw_state_v2::{PalwBlockContextV2, PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2},
    };

    #[test]
    fn gc2_original_receipt_journal_replays_without_promoting_legacy_rows() {
        let h = Hash64::from_u64_word;
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            panic!("expected consensus v2");
        };
        let extras = PalwTransitionExtrasV1::default();
        let mut parent = PalwChainStateV2::genesis();
        let mut target = [0; 33];
        target[0] = 1;
        let work = WorkContext {
            network_id: h(1),
            genesis_hash: h(2),
            protocol_profile: h(3),
            original_contract: h(4),
            registration_id: h(5),
            registration_slot_key: h(6),
            execution_anchor: h(7),
            execution_anchor_state: h(8),
            execution_anchor_order: h(9),
            model_artifact: h(10),
            model_descriptor: h(11),
            rule: h(12),
            decoder: h(13),
            runtime_semantics: h(14),
            input_generator: h(15),
            prompt: h(16),
            exec_round: h(17),
            exec_slot: 1,
            exec_entropy_commitment: h(18),
            ticket_target: target,
            resource_envelope: h(19),
            expiry_policy: h(20),
        };
        let id = h(30);
        let opening = OriginalOpening {
            work,
            subject: CertificationSubject {
                attempt: h(21),
                work_key: h(22),
                original_id: id,
                roots: [h(23); 4],
                counts: [2; 4],
                ticket: [3; 32],
            },
            original_block: h(31),
            g14_block: h(32),
            g14_approval: h(33),
        };
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let original_key = [b"R".as_slice(), id.as_byte_slice()].concat();
        let approval_key = [b"A".as_slice(), id.as_byte_slice()].concat();
        route.aux.insert((TABLE, original_key), borsh::to_vec(&(opening.original_block, 400u64)).unwrap());
        route.aux.insert((TABLE, approval_key.clone()), borsh::to_vec(&opening.g14_block).unwrap());
        parent.kernel_route = Some(route);
        assert_eq!(parent.gc2_selected_original_receipt(id).unwrap(), None);

        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        retain_original(&mut builder, &opening).unwrap();
        retain_original(&mut builder, &opening).unwrap();
        let changed = OriginalOpening { g14_approval: h(100), ..opening.clone() };
        assert!(retain_original(&mut builder, &changed).is_err());
        let mut ineligible = opening.clone();
        ineligible.work.ticket_target = [0; 33];
        ineligible.work.ticket_target[32] = 1;
        assert!(retain_original(&mut builder, &ineligible).is_err());
        assert_eq!(builder.entries.len(), 1);
        let expected = builder.state.gc2_selected_original_receipt(id).unwrap().unwrap();
        assert_eq!(expected.subject, opening.subject.subject_id().unwrap());

        let point = PalwBlockContextV2 { block: opening.g14_block, daa_score: 35, blue_score: 35, subsidy: 0 };
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        assert_eq!(child.gc2_selected_original_receipt(id).unwrap(), Some(expected));
        let bytes = borsh::to_vec(child.kernel_route.as_ref().unwrap()).unwrap();
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&bytes).unwrap();
        let retained_key = (TABLE, [PREFIX, id.as_byte_slice()].concat());
        let retained = restored.aux.insert(retained_key.clone(), borsh::to_vec(&ineligible).unwrap()).unwrap();
        assert!(validate_snapshot(&restored).is_err());
        restored.aux.insert(retained_key, retained);
        restored.aux.remove(&(TABLE, approval_key));
        assert!(validate_snapshot(&restored).is_err());
        let reverted = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
        assert_eq!(reverted.gc2_selected_original_receipt(id).unwrap(), None);
        assert_eq!(reverted.kernel_route, parent.kernel_route);
    }
}
