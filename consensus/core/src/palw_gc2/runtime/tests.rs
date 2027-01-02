use super::*;

pub(super) fn fixture() -> (Runtime, WorkContext, Vec<u32>) {
    // Isolated pure-runtime fixture. It exercises no native admission and
    // cannot be constructed by the public anchored-input API.
    let h = Hash64::from_u64_word;
    let prompt = vec![270, 271, 272];
    let mut target = [0; 33];
    target[32] = 1;
    let terms = RegistrationTerms {
        version: 1,
        protocol_profile: h(1),
        original_contract: h(2),
        model_descriptor: h(3),
        rule: h(4),
        decoder: h(5),
        runtime_semantics: h(6),
        input_generator: byte_seed_alphabet().commitment().unwrap(),
        prompt: SeedTokenAlphabet::prompt_commitment(&prompt).unwrap(),
        resource_envelope: h(7),
        expiry_policy: h(8),
    };
    let runtime = Runtime {
        decoder: RegisteredDecoder {
            descriptor: terms.model_descriptor,
            class_id: h(9),
            vocab: 512,
            max_positions: 128,
            frame_tokens: SEED_TOKENS,
            spec: DecoderSpec {
                program_digest: [10; 64],
                inventory_root: h(11).as_bytes(),
                inventory_leaves: 1,
                tokenizer_id: [12; 64],
                max_new_tokens: 4,
                eos: Some(2),
                block: 0,
                layer: 0,
                node: 0,
                slot: 0,
                width: 65,
            },
        },
        terms,
        registration: h(13),
        preparation: h(14),
        qualified_rounds: h(15),
        model: h(11),
        target,
        job_tokens: 3,
        max_leaves: 71,
        owner: ml_dsa_87::generate_key_pair([0x61; 32]).verification_key,
        court: None,
        local: None,
        split: None,
        numerical_program_and_artifact: h(16),
        registration_open_daa: 10,
        registration_deadline: 100,
        accepted_forfeiture: None,
    };
    let work = WorkContext {
        network_id: h(17),
        genesis_hash: h(18),
        protocol_profile: terms.protocol_profile,
        original_contract: terms.original_contract,
        registration_id: runtime.registration,
        registration_slot_key: h(19),
        execution_anchor: h(20),
        execution_anchor_state: h(21),
        execution_anchor_order: h(22),
        model_artifact: runtime.model,
        model_descriptor: terms.model_descriptor,
        rule: terms.rule,
        decoder: terms.decoder,
        runtime_semantics: terms.runtime_semantics,
        input_generator: terms.input_generator,
        prompt: terms.prompt,
        exec_round: runtime.preparation,
        exec_slot: 0,
        exec_entropy_commitment: runtime.qualified_rounds,
        ticket_target: target,
        resource_envelope: terms.resource_envelope,
        expiry_policy: terms.expiry_policy,
    };
    (runtime, work, prompt)
}

#[test]
fn gc2_runtime_consumes_every_seed_byte_and_never_the_container_label() {
    let (runtime, work, prompt) = fixture();
    let entropy = Hash64::from_u64_word(31);
    let input = runtime.input_from_authenticated(&work, entropy, &prompt).unwrap();
    let expected: Vec<_> = input.effective_seed().as_byte_slice().iter().map(|byte| 3 + u32::from(*byte)).collect();
    assert_eq!(&input.tokens()[..64], expected);
    assert_eq!(&input.tokens()[64..], prompt);
    assert_eq!(input.tokens().len(), 67);
    assert_eq!(input.canonical_attempt(), work.attempt_context_key(entropy).unwrap());
    assert_eq!(input.container_label(), super::super::container_attempt_label(input.canonical_attempt()));
    assert_ne!(input.container_label().as_slice(), &input.effective_seed().as_byte_slice()[..32]);
    let mut changed = work;
    changed.execution_anchor_order = Hash64::from_u64_word(32);
    let other = runtime.input_from_authenticated(&changed, entropy, &prompt).unwrap();
    assert_ne!(input.canonical_attempt(), other.canonical_attempt());
    assert_ne!(input.tokens(), other.tokens());
    assert_ne!(input.work_key(), other.work_key());
}

#[test]
fn gc2_runtime_rejects_self_reported_semantics_wrong_prompt_and_short_geometry() {
    let (mut runtime, work, prompt) = fixture();
    let entropy = Hash64::from_u64_word(31);
    let mutations: [fn(&mut WorkContext); 5] = [
        |w: &mut WorkContext| w.runtime_semantics = Hash64::from_u64_word(100),
        |w: &mut WorkContext| w.resource_envelope = Hash64::from_u64_word(101),
        |w: &mut WorkContext| w.prompt = Hash64::from_u64_word(102),
        |w: &mut WorkContext| w.input_generator = Hash64::from_u64_word(103),
        |w: &mut WorkContext| w.registration_id = Hash64::from_u64_word(104),
    ];
    for mutate in mutations {
        let mut changed = work;
        mutate(&mut changed);
        assert!(matches!(runtime.input_from_authenticated(&changed, entropy, &prompt), Err(RuntimeError::Binding)));
    }
    assert!(matches!(runtime.input_from_authenticated(&work, entropy, &[270, 271, 273]), Err(RuntimeError::Input)));
    assert_eq!(runtime.required_trace_capacity(), 71);
    assert_eq!(runtime.job_input_offset(), 64);
    runtime.check_work_counts([67, 4, 8, 71]).unwrap();
    runtime.check_work_counts([67, 1, 2, 68]).unwrap();
    assert_eq!(runtime.check_work_counts([69, 4, 8, 73]), Err(RuntimeError::Geometry));
    runtime.decoder.max_positions = 69;
    assert!(matches!(runtime.input_from_authenticated(&work, entropy, &prompt), Err(RuntimeError::Input)));
}

#[test]
fn gc2_original_annex_signs_full_canonical_attempt_and_entire_body() {
    let (runtime, work, prompt) = fixture();
    let input = runtime.input_from_authenticated(&work, Hash64::from_u64_word(31), &prompt).unwrap();
    let original = Hash64::from_u64_word(40);
    let counts = [67, 4, 8, 71];
    let roots = [
        input.input_commitment(runtime.decoder.descriptor).1,
        Hash64::from_u64_word(41),
        Hash64::from_u64_word(42),
        Hash64::from_u64_word(43),
    ];
    let ticket = [0; 32];
    let subject = runtime.certification_subject(&input, original, counts, roots, ticket).unwrap();
    assert_eq!(subject.attempt, input.canonical_attempt());
    let binding = runtime.original_binding(&input, original, counts, roots, ticket).unwrap();
    assert_eq!(borsh::to_vec(&binding).unwrap().len(), OriginalBinding::WIRE_BYTES);
    let owner = ml_dsa_87::generate_key_pair([0x61; 32]);
    let signature =
        ml_dsa_87::sign(&owner.signing_key, binding.message().unwrap().as_byte_slice(), ORIGINAL_BINDING_DOMAIN, [0x62; 32]).unwrap();
    runtime.verify_original_binding(&input, original, counts, roots, ticket, &binding, signature.as_slice()).unwrap();

    let mut different_attempt = binding;
    let mut bytes = different_attempt.attempt.as_bytes();
    bytes[63] ^= 1;
    different_attempt.attempt = Hash64::from_bytes(bytes);
    assert_eq!(
        runtime.verify_original_binding(&input, original, counts, roots, ticket, &different_attempt, signature.as_slice()),
        Err(RuntimeError::Binding)
    );
    let mut changed_roots = roots;
    changed_roots[3] = Hash64::from_u64_word(50);
    assert_eq!(
        runtime.verify_original_binding(&input, original, counts, changed_roots, ticket, &binding, signature.as_slice()),
        Err(RuntimeError::Binding)
    );
    changed_roots[0] = Hash64::from_u64_word(51);
    assert_eq!(runtime.certification_subject(&input, original, counts, changed_roots, ticket), Err(RuntimeError::Original));
    let wrong_domain =
        ml_dsa_87::sign(&owner.signing_key, binding.message().unwrap().as_byte_slice(), b"legacy-original", [0x63; 32]).unwrap();
    assert_eq!(
        runtime.verify_original_binding(&input, original, counts, roots, ticket, &binding, wrong_domain.as_slice()),
        Err(RuntimeError::Signature)
    );
}

#[test]
fn gc2_selected_replay_recomputes_full_input_and_rejects_substitutions() {
    use crate::palw_gc2::original::OriginalAnnex;
    use crate::palw_tb1::qf1_original_carrier::{Qf1OriginalCarrier, signing_id};
    let (runtime, work, prompt) = fixture();
    let entropy = Hash64::from_u64_word(31);
    let input = runtime.input_from_authenticated(&work, entropy, &prompt).unwrap();
    let counts = [67, 4, 8, 71];
    let roots = [
        input.input_commitment(runtime.decoder.descriptor).1,
        Hash64::from_u64_word(41),
        Hash64::from_u64_word(42),
        Hash64::from_u64_word(43),
    ];
    let ticket = [0; 32];
    let body: [u8; 320] = borsh::to_vec(&(counts, roots, ticket)).unwrap().try_into().unwrap();
    let claim =
        signing_id(&work.network_id.as_bytes(), &work.registration_id.as_bytes(), work.exec_slot, &input.container_label(), &body);
    let reference = Moe2AwardReference {
        claim,
        attempt: input.container_label(),
        close: work.execution_anchor,
        slot: work.exec_slot,
        reservation: Hash64::from_u64_word(44),
    };
    let source = OriginalSource {
        version: 1,
        work,
        computation: *input.computation(),
        authenticated_exec: entropy,
        subject: runtime.certification_subject(&input, claim, counts, roots, ticket).unwrap(),
        original_block: Hash64::from_u64_word(45),
        open_daa: 10,
        deadline: 100,
        reservation: reference.reservation,
        funding_ref: Hash64::from_u64_word(46),
        forfeiture: None,
    };
    let binding = runtime.original_binding(&input, claim, counts, roots, ticket).unwrap();
    let owner = ml_dsa_87::generate_key_pair([0x61; 32]);
    let signature =
        ml_dsa_87::sign(&owner.signing_key, binding.message().unwrap().as_byte_slice(), ORIGINAL_BINDING_DOMAIN, [0x62; 32]).unwrap();
    let original = Qf1OriginalCarrier {
        body: &body,
        signature: &[0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
        gc2: Some(OriginalAnnex {
            binding,
            signature: signature.as_slice().try_into().unwrap(),
            job_tokens: Some(crate::palw_gc2::original::JobTokenOpening::from_tokens(&prompt).unwrap()),
        }),
    };
    let replay = runtime.input_from_selected_source(&source, reference, source.original_block, &original, &prompt).unwrap();
    assert_eq!(replay.canonical_attempt(), input.canonical_attempt());
    assert_eq!(replay.tokens(), input.tokens());
    assert_eq!(runtime.registration_open_daa(), 10);
    assert_eq!(runtime.accepted_forfeiture(), None);
    assert_eq!(runtime.decoder().frame_tokens, 64);
    assert!(runtime.input_from_selected_source(&source, reference, Hash64::from_u64_word(47), &original, &prompt).is_err());
    assert!(runtime.input_from_selected_source(&source, reference, source.original_block, &original, &[270, 271, 273]).is_err());
    let mut substituted = source;
    let mut attempt = substituted.subject.attempt.as_bytes();
    attempt[63] ^= 1;
    substituted.subject.attempt = Hash64::from_bytes(attempt);
    assert!(runtime.input_from_selected_source(&substituted, reference, source.original_block, &original, &prompt).is_err());
    substituted = source;
    substituted.computation.input_and_initial_state = Hash64::from_u64_word(48);
    assert!(runtime.input_from_selected_source(&substituted, reference, source.original_block, &original, &prompt).is_err());
    substituted = source;
    substituted.open_daa += 1;
    assert!(runtime.input_from_selected_source(&substituted, reference, source.original_block, &original, &prompt).is_err());
    let old = Qf1OriginalCarrier { gc2: None, body: &body, signature: original.signature };
    assert!(runtime.input_from_selected_source(&source, reference, source.original_block, &old, &prompt).is_err());
}

#[test]
fn gc2_proposal_context_is_exact_bounded_and_has_no_version_fallback() {
    let (_, work, _) = fixture();
    let h = Hash64::from_u64_word;
    let mut proposal = WorkProposalV1 {
        version: 1,
        selected_header: h(50),
        selected_point: h(51),
        selected_root: h(52),
        selected_daa: 20,
        selected_blue: 30,
        accepted_child: h(53),
        execution_close: work.execution_anchor,
        reservation: h(54),
        protocol_profile: work.protocol_profile,
        genesis: work.genesis_hash,
        open_daa: 10,
        deadline_exclusive_daa: 100,
        work_context: faster_hex::hex_string(&borsh::to_vec(&work).unwrap()),
        authenticated_exec: h(55),
    };
    assert_eq!(proposal.context().unwrap(), work);
    proposal.work_context.push_str("00");
    assert_eq!(proposal.context(), Err(RuntimeError::Encoding));
    proposal.work_context.truncate(proposal.work_context.len() - 2);
    proposal.version = 2;
    assert_eq!(proposal.context(), Err(RuntimeError::Encoding));
}

#[test]
fn gc2_runtime_local_capacity_is_not_invalid_input_geometry() {
    assert_eq!(input_error(super::super::Gc2IdentityError::AllocationUnavailable), RuntimeError::Capacity);
    assert_eq!(input_error(super::super::Gc2IdentityError::InputCapacity), RuntimeError::Input);
    assert_eq!(input_error(super::super::Gc2IdentityError::PromptCommitment), RuntimeError::Input);
}
