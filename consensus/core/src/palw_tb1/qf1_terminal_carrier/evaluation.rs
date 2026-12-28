//! Local preflight for a non-paying G14 evaluation. No template, payment,
//! signature, Court decision or voting authority is created by this reader.
use super::{
    Block, Hash64, Moe2AwardSource, NativeDecodeErrorV1, PalwChainStateV2, Qf1TerminalCarrier, Qf1TerminalRuling,
    authenticate_certified_original, replay,
};
use crate::{
    config::params::Params,
    palw_tb1::{
        exec_registration::{ExecRegistration, ExecRegistrationProfile},
        panel_reply_carrier::{PanelReplayDuty, actor_id},
        verify_accepted_body,
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;

impl Params {
    /// Local submission policy only. The public terminal fold currently
    /// admits winner-bound replies and disclosures exclusively.
    pub fn palw_qf1_evaluation_transport_at(&self, daa: u64) -> bool {
        self.private_moe2_registration_from().is_some_and(|from| daa >= from)
            && self.palw_current_protocol_active_at(daa)
            && self.palw_fow1_public_final_active_at(daa)
            && self.palw_tb1_panel_policy_at(daa).is_some()
    }
}

#[test]
fn ordinary_mainnet_has_no_nonpaying_submission_window() {
    use crate::config::params::MAINNET_PARAMS;
    for daa in [0, 1, u64::MAX] {
        assert!(!MAINNET_PARAMS.palw_qf1_evaluation_transport_at(daa));
    }
}

fn check_body(block: &Block, expected: Hash64) -> Result<(), replay::ReplayFailure> {
    verify_accepted_body(block, expected).map_err(|error| match error {
        NativeDecodeErrorV1::Decode(()) => replay::ReplayFailure::from("invalid QF1 evaluation source body"),
        NativeDecodeErrorV1::Resource(why) => replay::ReplayFailure(NativeDecodeErrorV1::Resource(why)),
    })
}

// The exclusions are the ones recorded at Original intake, not a fresh
// selection. A legacy one-seat draw alone never identifies a G14 receipt.
fn independent(draw: &PanelReplayDuty, receipt: (Hash64, u64), exclusions: (Hash64, Option<Hash64>), executor: Hash64) -> bool {
    let [actor] = draw.selected.as_slice() else { return false };
    let (owner, producer) = exclusions;
    (draw.original_block, draw.deadline) == receipt
        && draw.certificate != Hash64::default()
        && *actor != Hash64::default()
        && owner == executor
        && *actor != owner
        && Some(*actor) != producer
}

impl ExecRegistration<'_> {
    /// The same non-paying contract must be used for replay, approval and disclosure.
    pub fn is_qf1_evaluation_only(&self) -> bool {
        matches!(self.profile, ExecRegistrationProfile::Qf1Local { .. })
            && !self.ticket_qualified_panel
            && self.gc2_terms.is_none()
            && self.fast_final.is_none()
            && self.court_policy.is_none()
            && self.post_final.is_none()
            && self.deferred_award.is_none()
            && self.local_evidence_policy.is_none()
            && self.split_filing_policy.is_none()
    }
}

impl Qf1TerminalCarrier<'_> {
    /// Reopen the selected, non-paying Original and apply the same disclosure
    /// relation as block intake. Returns only the two unsigned payloads. The
    /// caller still pins the branch, verifies its own assigned seat, checks
    /// its outbox, and obtains independent authorization for any fee.
    #[allow(clippy::too_many_arguments)]
    pub fn checked_evaluation_filing_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, NativeDecodeErrorV1<&'static str>> {
        Self::evaluation_filing(chain, state, claim, block, close, evidence, network_params, candidate_daa)
            .map_err(replay::ReplayFailure::into_native)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluation_filing(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        params: &Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, replay::ReplayFailure> {
        let point = state.last_point().ok_or("missing evaluation parent")?;
        let receipt = state.qf1_original_receipt(claim).ok_or("missing evaluation receipt")?;
        let (origin, deadline) = receipt;
        // In particular, do not refile while a Court verdict, disclosure or
        // mismatch notice is already pending on this selected Original.
        if !params.palw_qf1_evaluation_transport_at(candidate_daa)
            || candidate_daa < point.daa_score
            || candidate_daa >= deadline
            || !state.qf1_filing_open_at(claim, candidate_daa)
            || !state.qf1_evaluation_reply_open(claim)
            || state.fow1_public_original(claim).is_some()
            || state.qf1_deadlines(claim).is_some()
            || state.qf1_winner_service_rate(claim)?.is_some()
            || state.fast_final_contract_exists(claim).map_err(|_| "invalid evaluation contract")?
        {
            return Ok(None);
        }
        let Some(exclusions) = state.g14_excluded_actors(claim) else { return Ok(None) };
        let draw = state.qf1_bound_panel_draw(chain, claim, point.block).ok_or("invalid selected evaluation draw")?;
        let packet = Qf1TerminalCarrier::decode(evidence).map_err(|_| "invalid evaluation carrier")?;
        if packet.original_block != origin {
            return Err("evaluation carrier belongs to a different Original".into());
        }
        check_body(block, origin)?;
        if !params.palw_current_protocol_active_at(block.header.daa_score)
            || !params.palw_fow1_public_final_active_at(block.header.daa_score)
            || block.header.daa_score > point.daa_score
        {
            return Ok(None);
        }
        let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| e.reason())?;
        let reference = source.reference;
        if reference.claim != claim || reference.close == origin || state.qf1_source_close(claim).is_some_and(|c| c != reference.close)
        {
            return Err("evaluation source differs from the accepted reference".into());
        }
        check_body(close, reference.close)?;
        let (original, registration, funding, context) = authenticate_certified_original(&chain, state, source, close, block)
            .map_err(crate::palw_qf1::hex64_input::selected_gc2::authentication_error)?;
        if !registration.is_qf1_evaluation_only() {
            return Ok(None);
        }
        let (indexed, intake) = state
            .qf1_original_for_slot(reference.close, reference.slot)
            .map_err(|_| "invalid evaluation slot")?
            .ok_or("missing evaluation slot")?;
        if indexed != claim
            || (intake.original_block, intake.deadline) != receipt
            || intake.registration != Hash64::from_bytes(registration.key)
            || intake.funding_ref != Hash64::from_bytes(funding)
            || registration.deadline_exclusive_daa != deadline
            || !independent(&draw, receipt, exclusions, actor_id(&MLDSA87VerificationKey::new(*registration.owner)))
        {
            return Err("evaluation differs from the selected G14 intake".into());
        }
        Self::check_filing_capacity(params, state, claim, packet.disclosure.len())?;
        let (refuted, _, _, _) = Qf1TerminalRuling::judge_disclosure(
            chain,
            reference,
            origin,
            original,
            &registration,
            packet,
            candidate_daa,
            None,
            Some((state, context, close)),
            None,
        )?;
        Ok(refuted.then(|| [evidence.to_vec(), reference.encode().to_vec()]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_qf1::{TreeBuilder, TreeKind, TreeRoot, terminal::stop_index},
        palw_tb1::{
            qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalCarrier},
            qf1_terminal_carrier::Qf1TerminalRelation,
        },
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn evaluation_requires_exactly_one_seat_outside_both_frozen_roles() {
        let draw = PanelReplayDuty {
            chain: [1; 64],
            original: h(2),
            original_block: h(3),
            certificate: h(4),
            deadline: 11,
            duty: [5; 64],
            selected: vec![h(6)],
        };
        let exclusions = (h(7), Some(h(8)));
        let receipt = (h(3), 11);
        assert!(independent(&draw, receipt, exclusions, h(7)));
        assert!(independent(&draw, receipt, (h(7), None), h(7)));
        assert!(!independent(&draw, receipt, exclusions, h(9)));
        assert!(!independent(&draw, (h(3), 12), exclusions, h(7)));
        assert!(!independent(&draw, (h(4), 11), exclusions, h(7)));
        for selected in [vec![], vec![h(7)], vec![h(8)], vec![h(6), h(9)]] {
            assert!(!independent(&PanelReplayDuty { selected, ..draw.clone() }, receipt, exclusions, h(7)));
        }
    }

    // These fixtures exercise the local relation only. They are neither
    // selected-history receipts nor candidates for the admission path.
    fn terms() -> ExecRegistration<'static> {
        ExecRegistration {
            key: [1; 64],
            context_bytes: 0,
            profile: ExecRegistrationProfile::Qf1Local { descriptor: h(2), source: h(3) },
            gc2_terms: None,
            court_v3: None,
            fast_final: None,
            ticket_qualified_panel: false,
            post_final: None,
            deferred_award: None,
            split_filing_policy: None,
            local_evidence_policy: None,
            court_policy: None,
            preparation: h(4),
            qualified_rounds: h(5),
            registration_anchor: h(6),
            candidate_set: h(7),
            beneficiary: h(8),
            model_root: h(9),
            class_id: h(10),
            tokenizer: h(11),
            job: h(12),
            policy: h(13),
            difficulty: h(14),
            accounting: h(15),
            owner: &[0; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
            nonce: [7; 32],
            target: [0; 33],
            job_tokens: 1,
            vocab: crate::palw_qf1::VOCAB,
            max_positions: crate::palw_qf1::CONTEXT,
            decode_tokens: 2,
            max_leaves: 100,
            open_daa: 1,
            deadline_exclusive_daa: 11,
            quote: None,
        }
    }

    #[test]
    fn evaluation_preflight_is_not_a_second_path_for_paid_or_intent_inputs() {
        let (accepted, descriptor, source) = (h(1), h(2), h(3));
        assert!(terms().is_qf1_evaluation_only());
        assert!(!(ExecRegistration { ticket_qualified_panel: true, ..terms() }).is_qf1_evaluation_only());
        for profile in [
            ExecRegistrationProfile::Qf1BallotIntent { accepted, descriptor, source },
            ExecRegistrationProfile::PrivatePaidQf1 { accepted, descriptor, source },
            ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, source },
            ExecRegistrationProfile::TirByte3,
        ] {
            assert!(!(ExecRegistration { profile, ..terms() }).is_qf1_evaluation_only());
        }
    }

    #[test]
    fn shared_disclosure_judge_requires_an_authenticated_contradiction_in_the_original_window() {
        let reference = Moe2AwardReference { claim: h(2), attempt: [3; 32], close: h(4), slot: 5, reservation: Hash64::default() };
        let token = 27u32;
        let mut stop = [0; 18];
        stop[0] = 3;
        stop[1..5].copy_from_slice(&13u32.to_le_bytes());
        stop[5..9].copy_from_slice(&1u32.to_le_bytes());
        stop[9..13].copy_from_slice(&1u32.to_le_bytes());
        stop[13..17].copy_from_slice(&token.to_le_bytes());
        stop[17] = 1;
        let answer = TreeRoot::build(reference.attempt, TreeKind::Answer, std::iter::once(token.to_le_bytes().as_slice()), 1).unwrap();
        let counts = [1u64, 1, 1, 100];
        let index = stop_index(counts).unwrap();
        let mut trace = TreeBuilder::new(reference.attempt, TreeKind::Trace, 100, 100, Some(index)).unwrap();
        for i in 0..100 {
            trace.push(if i == index { &stop[..] } else { &[0] }).unwrap();
        }
        let (trace, path) = trace.finish().unwrap();
        let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
        for (bytes, count) in body[..32].chunks_exact_mut(8).zip(counts) {
            bytes.copy_from_slice(&count.to_le_bytes());
        }
        body[96..160].copy_from_slice(&answer.digest);
        body[224..288].copy_from_slice(&trace.digest);
        let mut wire = [token.to_le_bytes().as_slice(), &stop, path.as_flattened()].concat();
        let judge = |daa, limit, disclosure: &[u8]| {
            let original =
                Qf1OriginalCarrier { body: &body, signature: &[0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN], gc2: None };
            let packet = Qf1TerminalCarrier { original_block: h(3), relation: Qf1TerminalRelation::Stop, disclosure };
            Qf1TerminalRuling::judge_disclosure(
                [1; 64],
                reference,
                h(3),
                original,
                &ExecRegistration { decode_tokens: limit, ..terms() },
                packet,
                daa,
                None,
                None,
                None,
            )
            .map(|(refuted, _, _, end)| (refuted, end))
            .map_err(|why| replay::legacy_reason(why.into_native()))
        };
        assert_eq!(judge(10, 2, &wire), Ok((true, 11)));
        assert_eq!(judge(10, 1, &wire), Ok((false, 11)));
        assert!(judge(11, 2, &wire).is_err());
        assert!(judge(0, 2, &wire).is_err());
        wire[4] ^= 1;
        assert!(judge(10, 2, &wire).is_err());
    }
}
