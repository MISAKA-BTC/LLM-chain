mod payments;
use super::*;
use kaspa_consensus_core::{
    BlockHash,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2},
};
use kaspa_database::{create_temp_db, prelude::*};
use misaka_palw_positive_contract::{
    assignment::{consents::*, rows::*, *},
    identity::*,
    messages::AggregateBudget,
    native::ruleset_id,
    rows::*,
};
fn d(n: u8) -> Digest {
    Digest([n; 64])
}
fn bond(n: u8) -> NativeOutpoint {
    NativeOutpoint { transaction: NativeHash64([n; 64]), index: n as u32 }
}
fn bundle() -> AssignmentAdmissionBundleV2 {
    let terms = AssignmentTermsV2 {
        version: 2,
        revision: 1,
        network: d(1),
        ruleset: d(2),
        branch_anchor: NativeHash64([3; 64]),
        mode: AssignmentModeV2::CanonicalTirAssignmentV1,
        registered_class: d(4),
        poster: bond(5),
        worker: bond(6),
        prover: bond(7),
        payer: PrincipalId(d(8)),
        refund_payload: d(9),
        poster_nonce: 0,
        derivation_policy: d(10),
        source_policy: d(11),
        reserve_schedule: d(12),
        worker_reward: 100,
        max_assignment_fee: 20,
        max_assignment_capital: 30,
        max_assignment_locked: 200,
        accept_before_daa: 100,
        result_before_daa: 200,
        reserve_until_daa: 500,
    };
    let assignment = terms.id();
    AssignmentAdmissionBundleV2 {
        terms,
        job_context: d(13),
        quote: d(14),
        source_catalog: d(15),
        funding: AssignmentFundingAuthorizationV2 {
            assignment,
            quote: d(14),
            payer: terms.payer,
            funding_output_index: 0,
            refund_payload: terms.refund_payload,
            max_fee: 20,
            max_capital: 30,
            max_reward: 100,
            max_locked: 200,
            admission_expiry: 100,
        },
        future_case: FutureCaseFundingBoundsV2 {
            assignment,
            payer: terms.payer,
            refund_payload: terms.refund_payload,
            worker: terms.worker,
            max_case_fee: 40,
            max_case_capital: 60,
            max_case_locked: 100,
            case_admission_before_daa: 200,
            service_before_daa: 450,
        },
        source_consent: d(16),
        prover_consent: d(17),
        cancellation_policy: d(18),
    }
}

fn origin(n: u32) -> AcceptedOrigin {
    AcceptedOrigin {
        accepting_block: NativeHash64([21; 64]),
        carrier_block: NativeHash64([22; 64]),
        carrier_transaction: NativeHash64([n as u8; 64]),
        accepted_tx_ordinal: n,
        event_ordinal: 0,
        accepted_daa: 10,
        accepted_blue_score: 11,
    }
}
fn material(n: u8) -> AcceptedMaterial {
    AcceptedMaterial { origin: origin(1), digest: d(n) }
}
fn assignment() -> AssignmentRow {
    let mut bundle = bundle();
    bundle.terms.ruleset = ruleset_id(d(31), d(32));
    bundle.funding.assignment = bundle.terms.id();
    bundle.future_case.assignment = bundle.terms.id();
    let source = AssignmentSourceConsentV2 {
        version: 2,
        revision: 1,
        assignment: bundle.terms.id(),
        worker: bundle.terms.worker,
        source_catalog: bundle.source_catalog,
        source_policy: bundle.terms.source_policy,
        budget: AggregateBudget {
            rounds: 10,
            unique_source_bytes: 10,
            transmitted_bytes: 20,
            additional_work: 10,
            retained_bytes: 10,
            retention_until: 500,
            fee: 20,
            witness_attempts: 2,
        },
        service_before_daa: 450,
    };
    let prover = AssignmentProverConsentV2 {
        version: 2,
        revision: 1,
        assignment: bundle.terms.id(),
        prover: bundle.terms.prover,
        positive_policy: d(32),
        max_attempts: 2,
        max_build_work: 10,
        max_submitted_bytes: 10,
        max_retained_bytes: 10,
        retention_until_daa: 500,
        build_before_daa: 400,
        max_service_fee: 20,
        cancellation_policy: bundle.cancellation_policy,
    };
    bundle.source_consent = source.id();
    bundle.prover_consent = prover.id();
    AssignmentRow {
        bundle,
        source_consent: source,
        prover_consent: prover,
        origin: origin(1),
        worker_key: [0; PUBKEY_BYTES],
        positive_policy: d(32),
        assignment_policy: d(33),
        fired_rules: d(31),
        job: d(34),
        input: d(35),
        context: bundle.job_context,
        registered_metadata: d(36),
        status: AssignmentStatusV2::Open,
        derivation: material(40),
        dependencies: AcceptedMaterial { origin: origin(1), digest: bundle.terms.empty_dependencies_id() },
        reservation: material(41),
        liability: material(42),
        last_event: origin(1),
        admission_material: AcceptedMaterial { origin: origin(1), digest: d(84) },
    }
}

fn limits() -> AssignmentJournalStoreLimitsV2 {
    AssignmentJournalStoreLimitsV2 {
        max_records: 4,
        max_delta_entries: 32,
        max_record_bytes: 4096,
        max_total_raw_bytes: 1 << 20,
        max_work: 1 << 24,
        max_retained_bytes: 1 << 24,
        max_batch_bytes: 1 << 20,
    }
}
fn row(body: NativeRowBody) -> (Vec<u8>, Vec<u8>) {
    let r = NativeRowValue::new(body).unwrap();
    (r.body.key().encode(), r.encode().unwrap())
}
fn entry(body: NativeRowBody) -> PalwDeltaEntryV2 {
    let (key, value) = row(body);
    PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(value) }
}
fn fixture() -> (AssignmentJournalFrameRow, Vec<u8>, PalwStateDeltaV2) {
    let a = assignment();
    let frame = assignment_frame_v2(a.id(), 0, d(0), AssignmentJournalEventKindV2::Open, a.origin, &open_payload(), 4096).unwrap();
    let head = frame.append_to(None, 500).unwrap();
    let raw = encode_assignment_journal_record_v2(frame.header, &open_payload(), 4096).unwrap();
    let delta = PalwStateDeltaV2 {
        point: PalwBlockContextV2 { block: BlockHash::from_u64_word(1), daa_score: 10, blue_score: 11, subsidy: 0 },
        entries: vec![
            entry(NativeRowBody::Assignment(a)),
            entry(NativeRowBody::AssignmentJournalFrame(frame)),
            entry(NativeRowBody::AssignmentJournalHead(head)),
        ],
    };
    (frame, raw, delta)
}
#[test]
fn retained_admission_must_reopen_the_identical_open_or_join_carrier() {
    use AssignmentJournalEventKindV2 as Kind;
    let admission_parent = AssignmentControlBoundaryV2::check_admission_parent_v2;
    let (frame, _, _) = fixture();
    let mut parent = frame.header;
    let event = AcceptedOrigin { event_ordinal: 1, ..parent.origin };
    let child = AssignmentJournalHeaderV2 { kind: Kind::MetadataReceipt, origin: event, ordinal: 1, previous: parent.id(), ..parent };
    admission_parent(&child, &parent).unwrap();
    parent.kind = Kind::JoinProver;
    admission_parent(&child, &parent).unwrap();
    for origin in [
        parent.origin,
        AcceptedOrigin { carrier_block: NativeHash64([88; 64]), ..event },
        AcceptedOrigin { carrier_transaction: NativeHash64([89; 64]), ..event },
        AcceptedOrigin { accepted_tx_ordinal: event.accepted_tx_ordinal + 1, ..event },
        AcceptedOrigin { accepted_daa: event.accepted_daa + 1, ..event },
    ] {
        assert!(admission_parent(&AssignmentJournalHeaderV2 { origin, ..child }, &parent).is_err());
    }
    for kind in [Kind::Settlement, Kind::MetadataReceipt, Kind::BindResult, Kind::Cancel, Kind::Expire] {
        assert!(admission_parent(&child, &AssignmentJournalHeaderV2 { kind, ..parent }).is_err());
    }
}

#[test]
fn snapshot_and_reverse_walk_pair_admissions_with_only_the_immediate_populated_operation() {
    use AssignmentJournalEventKindV2 as K;
    use misaka_palw_positive_contract::assignment::control_material::encode_assignment_control_v2;
    let a = assignment();
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        origin: a.origin,
        selected_parent: NativeHash64([88; 64]),
        pre_event_root: d(49),
        before_delta_end: 0,
        populated_inputs: d(52),
        input_count: 1,
        fee: 1,
    };
    let receipt = AssignmentMetadataReceiptV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        provider: principal(&a.worker_key),
        purpose: AssignmentMetadataPurposeV2::Admission,
        bytes: 5,
        work: 10,
        fee: 5,
        schedule: d(53),
    };
    for (n, kind, inner) in [(0, K::Open, open_payload()), (4, K::JoinProver, vec![2, 0, 1, 0, 13])] {
        let payload = encode_assignment_control_v2(&boundary.canonical_bytes().unwrap(), &inner, 4096).unwrap();
        let parent = assignment_frame_v2(a.id(), n, if n == 0 { d(0) } else { d(17) }, kind, a.origin, &payload, 4096).unwrap();
        let raw = encode_assignment_journal_record_v2(parent.header, &payload, 4096).unwrap();
        let view = AssignmentJournalRecordViewV2::decode(&raw, 4096).unwrap();
        let (prior, body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&view, 4096).unwrap();
        let origin = AcceptedOrigin { event_ordinal: 2, ..a.origin };
        let child = AssignmentJournalHeaderV2 {
            kind: K::MetadataReceipt,
            ordinal: n + 1,
            previous: parent.header.id(),
            origin,
            ..parent.header
        };
        let later = AssignmentControlBoundaryV2 { origin, pre_event_root: d(51), before_delta_end: 3, ..boundary };
        let pair = |header, control: AssignmentControlBoundaryV2, r| {
            let forward = control.check_admission_pair_v2(&header, &r, &parent.header, &prior, body.len() as u64);
            let reverse = control.check_admission_inputs_v2(&header, &r, &view);
            assert_eq!(forward.is_ok(), reverse.is_ok());
            forward.is_ok()
        };
        assert!(pair(child, later, receipt));
        assert!(!pair(AssignmentJournalHeaderV2 { ordinal: n + 2, ..child }, later, receipt));
        assert!(!pair(AssignmentJournalHeaderV2 { previous: d(77), ..child }, later, receipt));
        assert!(!pair(child, later, AssignmentMetadataReceiptV2 { bytes: 6, ..receipt }));
        for changed in [
            AssignmentControlBoundaryV2 { populated_inputs: d(55), ..later },
            AssignmentControlBoundaryV2 { fee: 2, ..later },
            AssignmentControlBoundaryV2 { selected_parent: NativeHash64([89; 64]), ..later },
            AssignmentControlBoundaryV2 { pre_event_root: prior.pre_event_root, ..later },
            AssignmentControlBoundaryV2 { before_delta_end: 0, ..later },
        ] {
            assert!(!pair(child, changed, receipt));
        }
    }
}

#[test]
fn retained_journal_matches_each_literal_control_to_its_original_subject_and_operation() {
    use AssignmentJournalEventKindV2::*;
    use misaka_palw_positive_contract::assignment::control_material::encode_assignment_control_v2;
    let a = assignment();
    let b = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        origin: origin(12),
        selected_parent: NativeHash64([88; 64]),
        pre_event_root: d(51),
        before_delta_end: 3,
        populated_inputs: d(52),
        input_count: 1,
        fee: 1,
    };
    // Join requires the full enrollment even when the subject prefix matches.
    let read = |kind, op, subject: AssignmentId| {
        let mut inner = vec![2, 0, 1, 0, op];
        if op == 13 {
            inner.extend_from_slice(&[2, 0, 1, 0]);
        }
        inner.extend_from_slice(&subject.0.0);
        let payload = encode_assignment_control_v2(&b.canonical_bytes().unwrap(), &inner, 4096).unwrap();
        let frame = assignment_frame_v2(a.id(), 1, d(17), kind, b.origin, &payload, 4096).unwrap();
        let raw = encode_assignment_journal_record_v2(frame.header, &payload, 4096).unwrap();
        retained_control(&AssignmentJournalRecordViewV2::decode(&raw, 4096).unwrap(), &mut Payments::default(), |_| {
            panic!("truncated Join read a row")
        })
    };
    for (kind, op) in [(BindResult, 9), (Cancel, 10), (Expire, 11), (Settlement, 12), (JoinProver, 13)] {
        assert_eq!(read(kind, op, a.id()).is_ok(), matches!(kind, BindResult));
        assert!(read(kind, op, AssignmentId(d(91))).is_err());
        assert!(read(kind, if op == 9 { 10 } else { 9 }, a.id()).is_err());
    }
}

#[test]
fn selected_close_requires_the_complete_original_policy_and_only_one_timely_record() {
    use AssignmentJournalEventKindV2::{Cancel, Expire};
    use kaspa_consensus_core::palw_positive_rows_v2::restore::PositiveAuxRowsV2;
    use misaka_palw_positive_contract::assignment::{
        control_material::encode_assignment_control_v2, role_actions::AssignmentCancellationV2,
    };
    let aux = PositiveAuxRowsV2::new();
    let mut a = assignment();
    let id = a.id();
    let before = a.bundle.terms.result_before_daa;
    let read = |p: &mut Payments<'_>, kind, now, body: &[u8]| {
        let b = AssignmentControlBoundaryV2 {
            version: 2,
            revision: 1,
            assignment: id,
            origin: AcceptedOrigin { accepted_daa: now, ..origin(2) },
            selected_parent: NativeHash64([88; 64]),
            pre_event_root: d(51),
            before_delta_end: 3,
            populated_inputs: d(52),
            input_count: 1,
            fee: 1,
        };
        let payload = encode_assignment_control_v2(&b.canonical_bytes().unwrap(), body, 65536).unwrap();
        let close = assignment_frame_v2(id, 1, d(17), kind, b.origin, &payload, 65536).unwrap();
        let raw = encode_assignment_journal_record_v2(close.header, &payload, 65536).unwrap();
        retained_control(&AssignmentJournalRecordViewV2::decode(&raw, 65536).unwrap(), p, |_| panic!("not a Join"))
    };
    let cancel = AssignmentCancellationV2 {
        assignment: id,
        original_bundle: a.bundle.id(),
        cancellation_policy: a.bundle.cancellation_policy,
        cancel_before_daa: before - 10,
    };
    let encode = |declaration: AssignmentCancellationV2| {
        let mut body = borsh::to_vec(&(2u16, 1u16, 10u8, declaration)).unwrap();
        // The archive checks fixed-size fields. Only execution can verify
        // their contents at the registered role prefix and authorize a refund.
        body.resize(body.len() + 2 * SIGNATURE_BYTES, 1);
        body
    };
    let literal = encode(cancel);
    let expiry = borsh::to_vec(&(2u16, 1u16, 11u8, id)).unwrap();
    for order in [PaymentOrder::Export, PaymentOrder::Reopen] {
        a.status = AssignmentStatusV2::Cancelled;
        let mut p = Payments::open(&aux, &a, 65536, 65536, order).unwrap();
        assert!(Payments::open(&aux, &a, 65536, p.work - 1, order).is_err());
        assert!(Payments::open(&aux, &a, 65536, p.work, order).unwrap().finish().is_err());
        let now = cancel.cancel_before_daa - 1;
        for wrong in [
            AssignmentCancellationV2 { assignment: AssignmentId(d(94)), ..cancel },
            AssignmentCancellationV2 { original_bundle: d(95), ..cancel },
            AssignmentCancellationV2 { cancellation_policy: d(96), ..cancel },
            AssignmentCancellationV2 { cancel_before_daa: before + 1, ..cancel },
        ] {
            assert!(read(&mut p, Cancel, now, &encode(wrong)).is_err());
        }
        assert!(read(&mut p, Cancel, now, &literal[..literal.len() - 1]).is_err());
        assert!(read(&mut p, Cancel, now + 1, &literal).is_err());
        assert!(read(&mut p, Expire, before, &expiry).is_err());
        read(&mut p, Cancel, now, &literal).unwrap();
        assert!(read(&mut p, Cancel, now, &literal).is_err());
        p.finish().unwrap();
        a.status = AssignmentStatusV2::ExpiredUnconsumed;
        let mut p = Payments::open(&aux, &a, 65536, 65536, order).unwrap();
        assert!(read(&mut p, Expire, before - 1, &expiry).is_err());
        assert!(read(&mut p, Expire, before, &[expiry.as_slice(), &[0]].concat()).is_err());
        read(&mut p, Expire, before, &expiry).unwrap();
        p.finish().unwrap();
    }
}

#[test]
fn assignment_store_requires_the_original_worker_and_the_whole_admission_in_one_batch() {
    use misaka_palw_positive_contract::assignment::control_material::{
        ASSIGNMENT_METADATA_CONTROL_BYTES_V2, encode_assignment_control_v2, encode_assignment_metadata_control_v2,
    };

    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let a = assignment();
    let at = AcceptedOrigin { event_ordinal: 1, ..a.origin };
    let boundary = AssignmentControlBoundaryV2 {
        version: 2,
        revision: 1,
        assignment: a.id(),
        origin: at,
        selected_parent: NativeHash64([88; 64]),
        pre_event_root: d(51),
        before_delta_end: 3,
        populated_inputs: d(52),
        input_count: 1,
        fee: 1,
    };
    let original = AssignmentControlBoundaryV2 { origin: a.origin, pre_event_root: d(49), before_delta_end: 0, ..boundary };
    let payload = encode_assignment_control_v2(&original.canonical_bytes().unwrap(), &open_payload(), 4096).unwrap();
    let open = assignment_frame_v2(a.id(), 0, d(0), AssignmentJournalEventKindV2::Open, a.origin, &payload, 4096).unwrap();
    let head = open.append_to(None, 500).unwrap();
    let first = encode_assignment_journal_record_v2(open.header, &payload, 4096).unwrap();
    let worker = principal(&a.worker_key);
    #[derive(Clone, Copy)]
    enum Change {
        None,
        NewWorker,
        BothWorkers,
        BothHeads,
        SwappedFrameAndHead,
        WrongBlock,
        WrongDaa,
        WrongBlueScore,
        InvoiceEnvelope,
        EmptyFee,
        GapBeforeParentHead,
        GapBeforeFrame,
        GapBeforeHead,
    }
    let attempt = |store: &mut DbPalwStateV2Store, provider, change: Change, reverse: bool, image: AssignmentControlBoundaryV2| {
        let boundary = image.canonical_bytes().unwrap();
        let receipt = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: head.assignment,
            purpose: AssignmentMetadataPurposeV2::Admission,
            provider,
            bytes: if matches!(change, Change::InvoiceEnvelope) { first.len() as u64 } else { 5 },
            work: 100,
            fee: if matches!(change, Change::EmptyFee) { 0 } else { 10 },
            schedule: d(53),
        };
        let max = ASSIGNMENT_METADATA_CONTROL_BYTES_V2 as u64;
        let payload = encode_assignment_metadata_control_v2(&boundary, &receipt, max).unwrap();
        assert!(encode_assignment_metadata_control_v2(&boundary, &receipt, max - 1).is_err());
        let ordinary = encode_assignment_control_v2(&boundary, &borsh::to_vec(&receipt).unwrap(), max).unwrap();
        assert_eq!(payload.as_slice(), ordinary.as_slice());
        let frame =
            assignment_frame_v2(head.assignment, 1, head.last_frame, AssignmentJournalEventKindV2::MetadataReceipt, at, &payload, max)
                .unwrap();
        let raw = encode_assignment_journal_record_v2(frame.header, &payload, 4096).unwrap();
        assert_eq!(raw.len(), ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 + ASSIGNMENT_METADATA_CONTROL_BYTES_V2);
        let mut updated = a.clone();
        updated.last_event = at;
        let mut prior = a.clone();
        let mut parent = head;
        if matches!(change, Change::NewWorker | Change::BothWorkers) {
            updated.worker_key[0] ^= 1;
        }
        if matches!(change, Change::BothWorkers) {
            prior.worker_key = updated.worker_key;
        }
        if matches!(change, Change::BothHeads) {
            parent.retention_until_daa += 1;
        }
        let replace = |old, new| {
            let (key, bytes) = row(new);
            PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: Some(row(old).1), new: Some(bytes) }
        };
        let (_, _, mut delta) = fixture();
        delta.point.block = BlockHash::from_bytes(at.accepting_block.0);
        delta.entries[1] = entry(NativeRowBody::AssignmentJournalFrame(open));
        delta.entries[2] = entry(NativeRowBody::AssignmentJournalHead(head));
        delta.entries.extend([
            replace(NativeRowBody::Assignment(prior), NativeRowBody::Assignment(updated)),
            entry(NativeRowBody::AssignmentJournalFrame(frame)),
            replace(
                NativeRowBody::AssignmentJournalHead(parent),
                NativeRowBody::AssignmentJournalHead(frame.append_to(Some(&parent), parent.retention_until_daa).unwrap()),
            ),
        ]);
        match change {
            Change::WrongBlock => delta.point.block = BlockHash::from_u64_word(1),
            Change::WrongDaa => delta.point.daa_score += 1,
            Change::WrongBlueScore => delta.point.blue_score += 1,
            Change::SwappedFrameAndHead => delta.entries.swap(4, 5),
            Change::GapBeforeParentHead | Change::GapBeforeFrame | Change::GapBeforeHead => {
                let index = if matches!(change, Change::GapBeforeParentHead) { 2 }
                    else if matches!(change, Change::GapBeforeFrame) { 4 } else { 5 };
                let mut unrelated = delta.entries[0].clone();
                if let PalwDeltaEntryV2::KernelRouteRow { table, .. } = &mut unrelated {
                    *table = KERNEL_AUX_TABLE.wrapping_add(1);
                }
                delta.entries.insert(index, unrelated);
            }
            _ => {}
        }
        let mut records = [first.as_slice(), raw.as_slice()];
        if reverse {
            records.reverse();
        }
        let mut batch = WriteBatch::default();
        batch.put(b"keep", b"unchanged");
        let before = batch.size_in_bytes();
        let result = store.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &records, limits());
        if result.is_err() {
            assert_eq!(batch.size_in_bytes(), before);
            return false;
        }
        assert!(batch.size_in_bytes() > before);
        true
    };
    assert!(!attempt(&mut store, PrincipalId(d(61)), Change::None, false, boundary));
    assert!(!attempt(&mut store, worker, Change::None, true, boundary));
    let mut replaced = a.worker_key;
    replaced[0] ^= 1;
    for change in [Change::NewWorker, Change::BothWorkers] {
        assert!(!attempt(&mut store, principal(&replaced), change, false, boundary));
    }
    for change in [
        Change::WrongBlock, Change::WrongDaa, Change::WrongBlueScore,
        Change::BothHeads, Change::InvoiceEnvelope, Change::EmptyFee, Change::SwappedFrameAndHead,
        Change::GapBeforeFrame, Change::GapBeforeHead,
    ] {
        assert!(!attempt(&mut store, worker, change, false, boundary));
    }
    let shifted = AssignmentControlBoundaryV2 { before_delta_end: 4, ..boundary };
    assert!(!attempt(&mut store, worker, Change::GapBeforeParentHead, false, shifted));
    for changed in [
        AssignmentControlBoundaryV2 { populated_inputs: d(99), ..boundary },
        AssignmentControlBoundaryV2 { input_count: 2, ..boundary },
        AssignmentControlBoundaryV2 { fee: 2, ..boundary },
        AssignmentControlBoundaryV2 { selected_parent: NativeHash64([87; 64]), ..boundary },
        AssignmentControlBoundaryV2 { pre_event_root: original.pre_event_root, ..boundary },
        AssignmentControlBoundaryV2 { before_delta_end: 2, ..boundary },
        AssignmentControlBoundaryV2 { before_delta_end: 4, ..boundary },
    ] {
        assert!(!attempt(&mut store, worker, Change::None, false, changed));
    }
    assert!(attempt(&mut store, worker, Change::None, false, boundary));
}

#[test]
fn assignment_material_survives_actual_database_close_reopen_and_raw_tamper_fails() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let path = db.path().to_path_buf();
    let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let (frame, raw, delta) = fixture();
    let mut batch = WriteBatch::default();
    batch.put(b"same-native-root", b"committed");
    let (quote, ticket) = store.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &[&raw], limits()).unwrap();
    assert_eq!(quote.records, 1);
    assert_eq!(quote.total_batch_bytes as usize, batch.size_in_bytes());
    assert!(store.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |_| ()).is_err());
    db.write(batch).unwrap();
    drop(ticket);
    drop(store);
    drop(db);
    let db = ConnBuilder::default().with_db_path(path).with_files_limit(10).build().unwrap();
    let mut reopened = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    assert!(reopened.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |bytes| bytes == raw).unwrap());
    assert_eq!(db.get(b"same-native-root").unwrap().unwrap(), b"committed");
    // Selected state can be rolled back separately; retained bytes have no
    // authority to create an assignment from an empty current executed view.
    let read_limits = AssignmentJournalReadLimitsV2 {
        max_frames: 4,
        max_record_bytes: 4096,
        max_total_raw_bytes: 1 << 20,
        max_work: 1 << 24,
        max_heap_bytes: 1 << 20,
    };
    assert!(matches!(
        reopened
            .visit_positive_assignment_journal_v2(&PalwChainStateV2::genesis(), frame.header.assignment, read_limits, |_, _| Ok(())),
        Err(StoreError::LocalResourceUnavailable(_))
    ));
    let mut corrupt = WriteBatch::default();
    corrupt.put(key(frame.header.id()), b"corrupt");
    db.write(corrupt).unwrap();
    let mut batch = WriteBatch::default();
    batch.put(b"before", b"unchanged");
    let before = batch.data().to_vec();
    assert!(reopened.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &[&raw], limits()).is_err());
    assert_eq!(before, batch.data());
}
#[test]
fn missing_literal_or_delta_and_capacity_errors_preserve_existing_batch() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let mut store = DbPalwStateV2Store::new(db, CachePolicy::Count(4));
    let (_, raw, delta) = fixture();
    let mut missing = delta.clone();
    missing.entries.pop();
    let mut tiny = limits();
    tiny.max_work = 1;
    for (delta, records, limits) in [
        (missing, vec![raw.as_slice()], limits()),
        (delta.clone(), vec![], limits()),
        (delta.clone(), vec![raw.as_slice(), raw.as_slice()], limits()),
        (delta, vec![raw.as_slice()], tiny),
    ] {
        let mut batch = WriteBatch::default();
        batch.put(b"before", b"unchanged");
        let before = batch.data().to_vec();
        assert!(store.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &records, limits).is_err());
        assert_eq!(before, batch.data());
    }
}

#[test]
fn typed_empty_material_outcome_cannot_publish_new_assignment_delta() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let (frame, _raw, delta) = fixture();
    let empty = kaspa_consensus_core::palw_state_v2::PositiveAssignmentMaterialOutcomeV2::default();
    let mut batch = WriteBatch::default();
    batch.put(b"utxo-atomic-material-no-drop", b"pending");
    let before = batch.data().to_vec();
    assert!(store.stage_positive_assignment_material_outcome_v2(&mut batch, &delta, &empty).is_err());
    assert_eq!(batch.data(), before);
    drop(batch);
    assert!(db.get(b"utxo-atomic-material-no-drop").unwrap().is_none());
    assert!(store.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |_| ()).is_err());
}
#[test]
fn orphan_assignment_refund_marker_cannot_join_the_utxo_batch() {
    use kaspa_consensus_core::{
        palw_settlement_once_v1::{
            PALW_SETTLEMENT_ONCE_ROW_VERSION_V1, PALW_SETTLEMENT_ONCE_TABLE_V1, PalwSettlementConsumerV1, PalwSettlementDebitV1,
            PalwSettlementLegV1, PalwSettlementObligationV1, PalwSettlementOnceRowV1,
        },
        tx::TransactionOutpoint,
    };
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let mut store = DbPalwStateV2Store::new(db, CachePolicy::Count(4));
    let (_, _, mut delta) = fixture();
    let outpoint = TransactionOutpoint::new(BlockHash::from_u64_word(17), 0);
    let marker = PalwSettlementOnceRowV1 {
        version: PALW_SETTLEMENT_ONCE_ROW_VERSION_V1,
        obligation: PalwSettlementObligationV1::with_party(PalwSettlementLegV1::AssignmentRefund, [1; 64], [2; 64], 0),
        consumer: PalwSettlementConsumerV1::AssignmentNativeUtxo,
        amount: 4,
        debit: PalwSettlementDebitV1::NativeUtxo { outpoint, amount: 4 },
        settled_daa: delta.point.daa_score,
    };
    let key = marker.obligation.id_v1().to_vec();
    marker.validate_v1(&key).unwrap();
    delta.entries = vec![PalwDeltaEntryV2::KernelRouteRow {
        table: PALW_SETTLEMENT_ONCE_TABLE_V1,
        key,
        old: None,
        new: Some(borsh::to_vec(&marker).unwrap()),
    }];
    let empty = kaspa_consensus_core::palw_state_v2::PositiveAssignmentMaterialOutcomeV2::default();
    let mut batch = WriteBatch::default();
    batch.put(b"utxo-pending", b"preserved");
    let before = batch.data().to_vec();
    assert!(store.stage_positive_assignment_material_outcome_v2(&mut batch, &delta, &empty).is_err());
    assert_eq!(batch.data(), before);
    delta.entries.clear();
    assert!(store.stage_positive_assignment_material_outcome_v2(&mut batch, &delta, &empty).unwrap().is_none());
    assert_eq!(batch.data(), before);
}

#[test]
fn staged_assignment_journal_and_utxo_batch_abort_together_without_write() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let (frame, raw, delta) = fixture();
    let mut batch = WriteBatch::default();
    batch.put(b"utxo-atomic-material-abort", b"pending");
    batch.put(b"state-root-atomic-material-abort", b"pending");
    let (_quote, ticket) = store.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &[&raw], limits()).unwrap();
    // Actual RocksDB staging does not publish journal or sibling native keys.
    assert!(store.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |_| ()).is_err());
    drop(batch);
    drop(ticket);
    assert!(db.get(b"utxo-atomic-material-abort").unwrap().is_none());
    assert!(db.get(b"state-root-atomic-material-abort").unwrap().is_none());
    assert!(store.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |_| ()).is_err());
}

fn open_payload() -> Vec<u8> {
    use misaka_palw_positive_contract::assignment::open_material::*;
    encode_assignment_open_v2(&[1], &[2, 0, 1, 0, 8], [&[2], &[3]], AssignmentOpenLimitsV2::within_payload(1024)).unwrap()
}

#[test]
fn retained_accepting_delta_survives_pruning_only_for_the_inflight_archive_owner() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let path = db.path().to_path_buf();
    let (frame, raw, delta) = fixture();
    let block = delta.point.block;
    let root = BlockHash::from_u64_word(22);
    let mut store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let mut batch = WriteBatch::default();
    let (_, journal) = store.stage_positive_assignment_journal_batch_v2(&mut batch, &delta, &[&raw], limits()).unwrap();
    let delta_ticket = store.insert_delta_batch_tracked_v1(&mut batch, block, root, &delta).unwrap();
    db.write(batch).unwrap();
    drop((journal, delta_ticket, store, db));
    let db = ConnBuilder::default().with_db_path(path).with_files_limit(10).build().unwrap();
    let mut store = DbPalwStateV2Store::new(db, CachePolicy::Count(4));
    let (owner, bytes, heap) = store.delta_of_retained_bounded_v2(block, 1 << 22, 1 << 24).unwrap();
    assert_eq!(store.state_root_of(block).unwrap(), root);
    assert_eq!(&*owner, &delta);
    assert!(bytes > 0 && heap > 0);
    assert!(store.delta_of_retained_bounded_v2(block, bytes - 1, heap).is_err());
    assert!(store.delta_of_retained_bounded_v2(block, bytes, heap - 1).is_err());
    // The in-flight reader owns the delta it already reversed. Another
    // reader cannot derive the missing delta from the surviving journal.
    store.delete_delta_for_tests(block).unwrap();
    assert!(store.delta_of_retained_bounded_v2(block, bytes, heap).is_err());
    assert!(store.with_positive_assignment_journal_record_v2(frame.header.id(), 4096, |bytes| bytes == raw).unwrap());
    assert_eq!(&*owner, &delta);
}

#[test]
fn pruning_assignment_reuses_identical_records_and_never_overwrites_a_conflicting_archive() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
    let (frame, raw, _) = fixture();
    let id = frame.header.id();
    db.put(key(id), &raw).unwrap();
    let mut batch = WriteBatch::default();
    batch.put(b"pruning-not-yet-published", b"pending");
    let size = batch.size_in_bytes();
    let mut incoming = snapshot::JournalBatch::new(&store, &mut batch);
    incoming.assignment(id, &raw).unwrap();
    assert!(incoming.assignment(id, &raw[1..]).is_err());
    drop(incoming);
    assert_eq!(batch.size_in_bytes(), size);
    drop(batch);
    assert_eq!(db.get(key(id)).unwrap().unwrap(), raw);
    assert!(db.get(b"pruning-not-yet-published").unwrap().is_none());
}
