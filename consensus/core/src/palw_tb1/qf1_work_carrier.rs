//! Bounded work preimages for a certified QF1 award candidate.
use super::exec_registration::ExecRegistrationProfile;
use super::qf1_original_carrier::{authenticate_admitted_original, check_original_target};
use crate::{
    Hash64,
    block::Block,
    palw_artifact::PalwArtifactOpeningV1,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::{NativeDecodeErrorV1, preflight_native_value_v1, reserve_native_requests_v1},
    palw_qf1::{
        CONTEXT, WorkInput,
        input_court::{ExecInputBinding, frame_root},
        readout_court::{MAX_PROGRAM_DISCLOSURE_BYTES, ReadoutRegistration},
    },
    palw_security_certification_v1::Fow1CertificationSubjectV1,
    palw_state_v2::PalwChainStateV2,
    palw_tir_court_v1::TirInventoryOpeningVerifierV1,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

pub const TAG: &[u8; 8] = b"TB1QFW01";
/// Request the successful Final for the separately carried source and work disclosure.
pub const FINAL_TAG: &[u8; 8] = b"FOW1FN01";
const MAX_DISCLOSURE_BYTES: usize =
    MAX_PROGRAM_DISCLOSURE_BYTES + 4 * CONTEXT as usize + crate::palw_qf1::tir_court::MAX_DISCLOSURE_BYTES;

/// Reviewed terms saved alongside the three signed public Final carriers.
#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinalPacketTerms {
    pub claim: Hash64,
    pub marker: Hash64,
    pub deadline_exclusive: u64,
}

impl FinalPacketTerms {
    pub fn from_review(
        state: &PalwChainStateV2,
        reference: Moe2AwardReference,
        daa: u64,
        marker: [u8; 64],
    ) -> Result<Self, &'static str> {
        let row = reference.parent_reservation(state, daa)?;
        let deadline_exclusive = row.origin.moe2_exec_expiry().ok_or("missing Final reservation expiry")?;
        Ok(Self { claim: reference.claim, marker: Hash64::from_bytes(marker), deadline_exclusive })
    }

    pub fn check_group(&self, transactions: &[Transaction]) -> Result<(), &'static str> {
        let [request, source, disclosure] = transactions else {
            return Err("expected three Final carriers");
        };
        if transactions.iter().any(|tx| tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE)
            || request.payload.as_slice() != FINAL_TAG
            || Moe2AwardReference::decode(&source.payload).map_err(|err| err.reason())?.claim != self.claim
            || self.deadline_exclusive == 0
            || self.marker == Hash64::default()
        {
            return Err("Final packet differs from its claim or reservation terms");
        }
        work_disclosure(std::slice::from_ref(disclosure)).map(|_| ())
    }
}

/// Public program preimage available to EXEC registration before release.
pub fn write_program_disclosure(
    bytes: &mut Vec<u8>,
    layout: &crate::palw_tir_class_v1::PalwTirLayoutV1,
    metadata: &crate::palw_qf1::ReadoutMetadata,
) -> Result<(), &'static str> {
    use borsh::BorshSerialize;
    let layout_len = borsh::object_length(layout).map_err(|_| "invalid QF1 layout encoding")?;
    if layout_len > u16::MAX as usize {
        return Err("oversize QF1 work preimage");
    }
    let encode = |_| "QF1 work disclosure encoding failed";
    (layout_len as u32).serialize(bytes).map_err(encode)?;
    layout.serialize(bytes).map_err(encode)?;
    metadata.serialize(bytes).map_err(encode)?;
    Ok(())
}

/// Encode the existing lifecycle payload from the registered model's public preimages.
pub fn disclosure_payload(
    layout: &crate::palw_tir_class_v1::PalwTirLayoutV1,
    metadata: &crate::palw_qf1::ReadoutMetadata,
    job: &[u32],
    opening: &PalwArtifactOpeningV1,
) -> Result<Vec<u8>, &'static str> {
    use borsh::BorshSerialize;
    if job.len() > CONTEXT as usize {
        return Err("oversize QF1 work preimage");
    }
    let mut payload = TAG.to_vec();
    write_program_disclosure(&mut payload, layout, metadata)?;
    for token in job {
        payload.extend_from_slice(&token.to_le_bytes());
    }
    let opening_len = borsh::object_length(opening).map_err(|_| "invalid QF1 inventory encoding")?;
    if opening_len > (TAG.len() + MAX_DISCLOSURE_BYTES).saturating_sub(payload.len()) {
        return Err("oversize QF1 work disclosure");
    }
    opening.serialize(&mut payload).map_err(|_| "QF1 work disclosure encoding failed")?;
    Ok(payload)
}

/// Read only metadata carried by this award candidate.
pub fn work_disclosure(transactions: &[Transaction]) -> Result<&[u8], &'static str> {
    let mut carriers = transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.strip_prefix(TAG));
    let wire = carriers.next().ok_or("missing QF1 work disclosure")?;
    if carriers.next().is_some() || wire.is_empty() || wire.len() > MAX_DISCLOSURE_BYTES {
        return Err("invalid QF1 work disclosure carriage");
    }
    Ok(wire)
}

/// Identity resolved from one selected parent, source and candidate disclosure.
/// The settlement fold checks the binding before it can use the supplied key.
pub struct CertifiedQf1Work<'a> {
    parent: Hash64,
    source: Moe2AwardReference,
    disclosure: &'a [u8],
    key: Hash64,
    model: ReadoutRegistration,
    program_disclosure_len: usize,
    certification_subject: Fow1CertificationSubjectV1,
    chain: [u8; 64],
    panel_payees: Vec<super::panel_payee::Payee>,
}

impl CertifiedQf1Work<'_> {
    pub fn key(&self) -> Hash64 {
        self.key
    }

    pub fn certification_subject(&self) -> Fow1CertificationSubjectV1 {
        self.certification_subject
    }

    /// Read signed destinations from the accepted EXEC body before deriving monetary outputs.
    pub fn bind_panel_payees(
        &mut self,
        parent: &PalwChainStateV2,
        close: &Block,
    ) -> Result<bool, NativeDecodeErrorV1<super::panel_payee::PayeeError>> {
        use super::panel_payee::{PayeeError, read_committed_close};
        if parent.last_point().map(|p| p.block) != Some(self.parent) {
            return Err(NativeDecodeErrorV1::Decode(PayeeError::History));
        }
        if parent.minimal_selected_work(self.source.claim).map_err(|_| NativeDecodeErrorV1::Decode(PayeeError::History))?.is_some() {
            parent
                .verified_minimal_approval(self.source.claim)
                .map_err(|_| NativeDecodeErrorV1::Decode(PayeeError::History))?
                .ok_or(NativeDecodeErrorV1::Decode(PayeeError::History))?;
            self.panel_payees.clear();
            return Ok(false);
        }
        let receipt = parent.tb1_exec_close_receipt(self.source.close).ok_or(NativeDecodeErrorV1::Decode(PayeeError::History))?;
        self.panel_payees = read_committed_close(parent, &self.chain, self.source.close, &receipt.freeze_id, close)?;
        Ok(!self.panel_payees.is_empty())
    }

    /// Resolve entitled seats in the approved draw order using the EXEC close's signed directions.
    pub fn panel_reward_bonds(&self, state: &PalwChainStateV2) -> Result<Vec<crate::palw_state_v2::PalwBondKeyV2>, &'static str> {
        if state.minimal_selected_work(self.source.claim).map_err(|_| "invalid minimal review reward source")?.is_some() {
            state
                .verified_minimal_approval(self.source.claim)
                .map_err(|_| "invalid independent review reward evidence")?
                .ok_or("minimal review reward lacks native dual approval")?;
            return Ok(Vec::new());
        }
        super::panel_payee::selected_bonds(
            state,
            &self.chain,
            self.source.claim,
            self.certification_subject.producer(),
            &self.panel_payees,
        )
    }

    pub fn panel_reward_outputs(
        &self,
        state: &PalwChainStateV2,
        panel_now: u64,
    ) -> Result<Vec<(crate::palw_state_v2::PalwBondKeyV2, u64)>, &'static str> {
        if panel_now == 0 {
            return Ok(Vec::new());
        }
        if state.minimal_selected_work(self.source.claim).map_err(|_| "invalid minimal review reward source")?.is_some() {
            return Err("minimal full replays are paid only by their original fixed fee account");
        }
        super::panel_payee::payments(self.panel_reward_bonds(state)?, panel_now)
    }

    /// Selected parent, registered instance and exact public Readout preimage
    /// authenticated while resolving this winning Original.
    pub fn registered_readout(&self) -> (Hash64, &ReadoutRegistration, &[u8]) {
        (self.parent, &self.model, &self.disclosure[..self.program_disclosure_len])
    }

    pub fn check_binding(
        &self,
        parent: Hash64,
        source: Moe2AwardReference,
        disclosure: &[u8],
        key: Hash64,
    ) -> Result<(), &'static str> {
        if (self.parent, self.source, self.disclosure, self.key) != (parent, source, disclosure, key) {
            return Err("MOE2 award differs from its certified QF1 work binding");
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum WorkError {
    History,
    Carriage(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkPurpose {
    LegacyAward,
    Final,
    Moe3Award,
}

impl WorkPurpose {
    /// All three purposes construct a payment-capable work identity. Replay
    /// and Court readouts intentionally remain available through their own API.
    fn check_paid_profile(self, profile: ExecRegistrationProfile, ticket_qualified: bool) -> Result<(), &'static str> {
        profile.paid_input()?;
        let registered = matches!(profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. });
        if ticket_qualified && !registered {
            return Err("winner-only work requires a registered HEX64 Original");
        }
        if registered && (self == Self::LegacyAward || (self == Self::Moe3Award && !ticket_qualified)) {
            return Err("HEX64 settlement requires a registered winner-only MOE3 contract");
        }
        Ok(())
    }
}

/// Verify the disclosure used to consume a public Final and its original winning Ticket.
pub fn resolve_moe3_award_work<'a>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &'a [u8],
) -> Result<CertifiedQf1Work<'a>, NativeDecodeErrorV1<WorkError>> {
    resolve_work(chain, parent, source, close, original, disclosure, WorkPurpose::Moe3Award)
}

/// Reconstruct the numerical key from the exact winning Original and public
/// inputs. This authenticates an identity and leaves Final and Gate C to their owners.
pub fn resolve_certified_work<'a>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &'a [u8],
) -> Result<CertifiedQf1Work<'a>, NativeDecodeErrorV1<WorkError>> {
    resolve_work(chain, parent, source, close, original, disclosure, WorkPurpose::LegacyAward)
}

/// Open the work under the contract of the accepted Original for Final validation.
pub fn resolve_final_work<'a>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &'a [u8],
) -> Result<CertifiedQf1Work<'a>, NativeDecodeErrorV1<WorkError>> {
    resolve_work(chain, parent, source, close, original, disclosure, WorkPurpose::Final)
}

/// Resolve the Original under its registered admission contract and return a Final transition.
pub fn final_from_disclosure(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    point: crate::palw_state_v2::PalwBlockContextV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &[u8],
    protocol_cut: Option<u64>,
) -> Result<Option<([u8; 64], crate::palw_state_v2::Qf1TerminalUpdate)>, NativeDecodeErrorV1<WorkError>> {
    let work = resolve_final_work(chain, parent, source, close, original, disclosure)?;
    Ok(crate::palw_state_v2::Qf1TerminalUpdate::successful_fow1_final(parent, selected_parent, point, &work, protocol_cut))
}

fn resolve_work<'a>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &'a [u8],
    purpose: WorkPurpose,
) -> Result<CertifiedQf1Work<'a>, NativeDecodeErrorV1<WorkError>> {
    use NativeDecodeErrorV1::{Decode, Resource};
    if disclosure.is_empty() || disclosure.len() > MAX_DISCLOSURE_BYTES {
        return Err(Decode(WorkError::Carriage("invalid QF1 work disclosure carriage")));
    }
    let history = |error| match error {
        Resource(why) => Resource(why),
        Decode(()) => Decode(WorkError::History),
    };
    let (original_block, _) =
        parent.qf1_original_receipt(source.reference.claim).ok_or(Decode(WorkError::Carriage("missing QF1 Original receipt")))?;
    super::verify_accepted_body(original, original_block).map_err(history)?;
    super::verify_accepted_body(close, source.reference.close).map_err(history)?;
    decode_work(chain, parent, source, close, original, disclosure, purpose).map_err(|error| match error {
        Resource(why) => Resource(why),
        Decode(why) => Decode(WorkError::Carriage(why)),
    })
}

fn decode_work<'a>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    original: &Block,
    disclosure: &'a [u8],
    purpose: WorkPurpose,
) -> Result<CertifiedQf1Work<'a>, NativeDecodeErrorV1<&'static str>> {
    use NativeDecodeErrorV1::{Decode, Resource};
    let original_block = original.hash();
    let accepted_daa = original.header.daa_score;
    let original_transactions = &original.transactions;
    let (original, registration, context) = authenticate_admitted_original(chain, parent, source, close, original)
        .map_err(crate::palw_qf1::hex64_input::selected_gc2::authentication_error)?;
    purpose.check_paid_profile(registration.profile, registration.ticket_qualified_panel).map_err(Decode)?;
    if let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile {
        let (model, record) = ReadoutRegistration::from_native(parent, &registration).map_err(Decode)?;
        let input = crate::palw_qf1::hex64_input::CertifiedInput::open_selected(
            parent,
            source.reference,
            original_block,
            &original,
            close,
            descriptor,
            &registration,
            disclosure,
        )?;
        let (counts, roots) = original.counts_and_roots();
        input.decoder().check_work_counts(registration.job_tokens, registration.max_leaves, counts).map_err(Decode)?;
        if input.commitment(&source.reference.attempt).map_err(Decode)? != (counts[0], roots[0]) {
            return Err(Decode("HEX64 Final input differs from the certified job"));
        }
        let key = input.work_key(record.graph_ir_root).map_err(Decode)?;
        let subject = Fow1CertificationSubjectV1::from_qf1(
            chain,
            original_block,
            accepted_daa,
            source.reference,
            &registration.key,
            registration.beneficiary,
            registration.class_id,
            key,
            registration.deadline_exclusive_daa,
        )
        .with_original_producer(parent, original_transactions)
        .map_err(Decode)?;
        let owner = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*registration.owner);
        let producer = subject.producer().and_then(|bond| parent.bond(&bond)).ok_or(Decode("missing HEX64 producer"))?;
        let producer_key: [u8; 2592] = producer.pubkey.as_slice().try_into().map_err(|_| Decode("invalid HEX64 producer key"))?;
        let producer_actor =
            super::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(producer_key));
        let (replay_duty, replay_actor) =
            if parent.minimal_selected_work(source.reference.claim).map_err(|_| Decode("invalid native minimal source"))?.is_some() {
                let source_work = parent
                    .minimal_selected_work(source.reference.claim)
                    .map_err(|_| Decode("invalid native minimal source"))?
                    .ok_or(Decode("missing native minimal source"))?;
                if source_work.work_key != key || source_work.original_block != original_block || source_work.four_roots != roots {
                    return Err(Decode("minimal Final disclosure changes its actual Original"));
                }
                parent
                    .minimal_final_replay_identity(source.reference.claim)
                    .map_err(|_| Decode("invalid native independent replay pair"))?
                    .ok_or(Decode("minimal Final requires both complete native approvals"))?
            } else {
                let draw = parent.qf1_panel_draw(source.reference.claim).ok_or(Decode("missing HEX64 replay duty"))?;
                let [actor] = draw.selected.as_slice() else { return Err(Decode("HEX64 Final requires one replay actor")) };
                (draw.duty, *actor)
            };
        if replay_actor == producer_actor || replay_actor == super::panel_reply_carrier::actor_id(&owner) {
            return Err(Decode("HEX64 Final replay actor is not independent"));
        }
        if purpose == WorkPurpose::Moe3Award {
            // authenticate_admitted_original has already recomputed the Ticket from the four signed
            // roots and compared it to this slot's frozen target. Settle only that Final.
            let expected = Some(Hash64::from_bytes(*subject.id()));
            let attempt_owner = match input.canonical_attempt() {
                Some(attempt) => parent.gc2_final_attempt_owner(attempt).map_err(|_| {
                    Resource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<CertifiedQf1Work<'_>>(
                        "selected GC2 Final",
                        "canonical Final owner index unavailable",
                    ))
                })?,
                None => parent.qf1_final_attempt_owner(&source.reference.attempt),
            };
            if parent.execution_close_role_assignment(source.reference.close).ok().flatten().is_none()
                || parent.fow1_public_original(source.reference.claim) != Some(original_block)
                || attempt_owner != expected
                || parent.qf1_final_work_owner(key) != expected
                || parent.fow1_public_final_receipt(subject.id()).is_none_or(|finality| {
                    finality.claim != source.reference.claim || finality.duty != replay_duty || finality.actor != replay_actor
                })
            {
                return Err(Decode("HEX64 award does not match its admitted winner and successful public Final"));
            }
        }
        return Ok(CertifiedQf1Work {
            parent: parent.last_point().ok_or(Decode("missing HEX64 Final parent"))?.block,
            source: source.reference,
            disclosure,
            key,
            model,
            program_disclosure_len: 0,
            certification_subject: subject,
            chain: *chain,
            panel_payees: Vec::new(),
        });
    }
    check_original_target(&original, &registration).map_err(Decode)?;
    let (model, record) = ReadoutRegistration::from_native(parent, &registration).map_err(Decode)?;
    let (space, binding, wire) = model.open_program(record, disclosure).map_err(Decode)?;
    if matches!(registration.profile, ExecRegistrationProfile::PrivatePaidQf1 { .. }) {
        let owner = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*registration.owner);
        let actor = super::panel_reply_carrier::actor_id(&owner);
        if parent.qf1_panel_draw(source.reference.claim).is_none_or(|draw| draw.selected.contains(&actor)) {
            return Err(Decode("private paid QF1 requires a replay seat distinct from the EXEC owner"));
        }
    }
    let program_disclosure_len = disclosure.len() - wire.len();
    let attempt = source.reference.attempt;
    let input = ExecInputBinding {
        tokenizer: registration.tokenizer,
        descriptor: model.descriptor,
        context_digest: Hash64::from_bytes(*blake2b_simd::blake2b(context).as_array()),
        job: registration.job,
        job_tokens: registration.job_tokens,
        max_leaves: registration.max_leaves,
    };
    let (tokens, wire) = input.open_frame(attempt, registration.decode_tokens, wire).map_err(Decode)?;
    let (counts, roots) = original.counts_and_roots();
    let x = frame_root(attempt, &tokens).map_err(Decode)?;
    if counts[0] != x.count() || roots[0].as_bytes() != x.digest {
        return Err(Decode("QF1 work input differs from the admitted Original"));
    }
    // The signed roots and Ticket authenticate the claimed counts. The registered
    // program determines how many trace leaves this job actually requires.
    crate::palw_qf1::readout_court::trace_shape(counts, registration.decode_tokens, &space, registration.max_leaves)
        .map_err(Decode)?;
    let shape = preflight_native_value_v1::<PalwArtifactOpeningV1>(wire, wire.len() as u64)
        .map_err(|_| Decode("invalid QF1 work inventory opening"))?;
    let _lease = reserve_native_requests_v1(shape.logical_requests_v1()).map_err(Resource)?;
    let opening = borsh::from_slice(wire).map_err(|_| Decode("invalid QF1 work inventory opening"))?;
    let index_requests = TirInventoryOpeningVerifierV1::index_requests(&space.program).map_err(Resource)?;
    let _index_lease = reserve_native_requests_v1(index_requests).map_err(Resource)?;
    let inventory = TirInventoryOpeningVerifierV1::new(&space.program, registration.model_root)
        .ok_or(Decode("invalid QF1 ordinary inventory geometry"))?;
    inventory.check(&opening).map_err(|_| Decode("QF1 work opening differs from the registered inventory"))?;
    let work = WorkInput::new(&tokens, registration.decode_tokens).map_err(|_| Decode("invalid QF1 work input"))?;
    let key = binding.work_model(record.graph_ir_root, registration.model_root).work_key(work);
    let certification_subject = Fow1CertificationSubjectV1::from_qf1(
        chain,
        original_block,
        accepted_daa,
        source.reference,
        &registration.key,
        registration.beneficiary,
        registration.class_id,
        key,
        registration.deadline_exclusive_daa,
    )
    .with_original_producer(parent, original_transactions)
    .map_err(Decode)?;
    Ok(CertifiedQf1Work {
        parent: parent.last_point().ok_or(Decode("missing QF1 work parent"))?.block,
        source: source.reference,
        disclosure,
        key,
        model,
        program_disclosure_len,
        certification_subject,
        chain: *chain,
        panel_payees: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluation_and_intent_never_open_final_or_award_work() {
        let accepted = Hash64::from_u64_word(1);
        let descriptor = Hash64::from_u64_word(2);
        let source = Hash64::from_u64_word(3);
        for purpose in [WorkPurpose::LegacyAward, WorkPurpose::Final, WorkPurpose::Moe3Award] {
            for profile in [
                ExecRegistrationProfile::Qf1Local { descriptor, source },
                ExecRegistrationProfile::Qf1BallotIntent { accepted, descriptor, source },
                ExecRegistrationProfile::TirByte3,
            ] {
                for ticket_qualified in [false, true] {
                    assert!(purpose.check_paid_profile(profile, ticket_qualified).is_err());
                }
            }
        }
        let legacy = ExecRegistrationProfile::PrivatePaidQf1 { accepted, descriptor, source };
        assert!(WorkPurpose::Final.check_paid_profile(legacy, false).is_ok());
        assert!(WorkPurpose::Final.check_paid_profile(legacy, true).is_err());
        assert!(WorkPurpose::LegacyAward.check_paid_profile(legacy, false).is_ok());
        let registered = ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, source };
        assert!(WorkPurpose::Final.check_paid_profile(registered, false).is_ok());
        assert!(WorkPurpose::LegacyAward.check_paid_profile(registered, true).is_err());
        assert!(WorkPurpose::Moe3Award.check_paid_profile(registered, false).is_err());
        assert!(WorkPurpose::Moe3Award.check_paid_profile(registered, true).is_ok());
    }
}
