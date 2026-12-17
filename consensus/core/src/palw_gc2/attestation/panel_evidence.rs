//! Authenticated signer attribution is independent of portable certificate identity.
use super::*;
use crate::palw_gc2::certificate::CertificateError;
use crate::palw_native_resource_v1::{NativeHeapV1, NativeRetainedV1, TirNativeRequestsV1, reserve_native_pending_requests_v1};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct VoteContextV2 {
    pub(crate) frozen: FrozenSelection,
    pub(crate) seed: Hash64,
    pub(crate) draw_result: Hash64,
}
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PanelVoteV2 {
    pub(crate) panel: Hash64,
    pub(crate) positions: Vec<PositionCommitment>,
    pub(crate) signature: [u8; 4627],
}
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct PanelEvidenceDataV2 {
    pub receipt: VerifiedSelectedReceipt,
    pub context: VoteContextV2,
    pub voters: Vec<PanelVoteV2>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedPanelEvidenceV2(pub(crate) Arc<NativeRetainedV1<PanelEvidenceDataV2>>);
crate::palw_native_resource_v1::native_struct!(PositionCommitment;index,duty_id,reservation);
crate::palw_native_resource_v1::native_struct!(VoteContextV2;frozen,seed,draw_result);
crate::palw_native_resource_v1::native_struct!(PanelVoteV2;panel,positions,signature);
crate::palw_native_resource_v1::native_struct!(PanelEvidenceDataV2;receipt,context,voters);
impl crate::palw_native_resource_v1::NativeHeapV1 for VerifiedPanelEvidenceV2 {
    fn native_heap_v1(&self, path: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        self.0.native_heap_v1(path)
    }
}
impl GateCAssignment<'_> {
    pub(crate) fn selected_panel_evidence(
        &self,
        receipt: VerifiedSelectedReceipt,
        votes: &[PositiveVote<'_>],
    ) -> Result<VerifiedPanelEvidenceV2, CertificateError> {
        let mut req = TirNativeRequestsV1::new();
        req.exact_v1::<PanelVoteV2>(votes.len() as u64)
            .and_then(|_| req.exact_v1::<PositionCommitment>(u64::from(receipt.certificate.approved_positions())))
            .and_then(|_| req.add_v1((std::mem::size_of::<PanelEvidenceDataV2>() + 128) as u64))
            .map_err(|_| CertificateError::Resource)?;
        let lease = reserve_native_pending_requests_v1(req.bytes_v1()).map_err(|_| CertificateError::Resource)?;
        let mut voters = Vec::new();
        voters.try_reserve_exact(votes.len()).map_err(|_| CertificateError::Resource)?;
        for vote in votes {
            let group = self.panels.get(&vote.panel_id).ok_or(CertificateError::Encoding)?;
            voters.push(PanelVoteV2 {
                panel: vote.panel_id,
                positions: group.positions.clone(),
                signature: vote.signature.as_slice().try_into().map_err(|_| CertificateError::Encoding)?,
            });
        }
        let data = PanelEvidenceDataV2 {
            receipt,
            context: VoteContextV2 { frozen: *self.selection, seed: self.seed_certificate, draw_result: self.draw_result },
            voters,
        };
        Ok(VerifiedPanelEvidenceV2(Arc::new(NativeRetainedV1::from_owner_reserved_v1(data, lease))))
    }
}
impl VoteContextV2 {
    pub(crate) fn verify(
        &self,
        work: &WorkContext,
        subject: &CertificationSubject,
        panel: &PanelRegistration,
        vote: &PanelVoteV2,
    ) -> bool {
        let Ok(selection) = self.frozen.selection_id() else {
            return false;
        };
        if vote.panel != panel.panel_id
            || vote.positions.is_empty()
            || vote.positions.windows(2).any(|p| p[0].index >= p[1].index)
            || vote.positions.iter().any(|p| {
                p.index >= self.frozen.threshold.seats()
                    || p.reservation
                        .duty_id(ReplayDuty::GateC, subject, self.frozen.assignment_id, panel, self.frozen.deadline_contract)
                        .ok()
                        != Some(p.duty_id)
            })
        {
            return false;
        }
        let replay = (
            work.network_id,
            work.genesis_hash,
            work.protocol_profile,
            self.frozen.execution_context_id,
            work.model_artifact,
            work.model_descriptor,
            work.rule,
            work.decoder,
            work.runtime_semantics,
            subject,
        );
        let duties = (
            selection,
            self.frozen.population_root,
            self.seed,
            self.frozen.material_manifest_root,
            self.draw_result,
            &vote.positions,
            panel,
        );
        let Ok(message) = commitment(b"MISAKA/PALW/GC2/full-replay-match/v1", &(replay, duties)) else {
            return false;
        };
        ml_dsa_87::portable::verify(
            &MLDSA87VerificationKey::new(panel.signing_key),
            message.as_byte_slice(),
            GATE_C_REPLAY_SIGNATURE_DOMAIN,
            &MLDSA87Signature::new(vote.signature),
        )
        .is_ok()
    }
}
