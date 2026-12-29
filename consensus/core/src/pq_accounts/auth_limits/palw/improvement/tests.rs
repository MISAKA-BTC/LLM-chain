use super::super::SIG;
use super::*;
use crate::{
    Hash64,
    palw_lifecycle_objects_v2::PalwLifecycleTxPayloadV2,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    pq_accounts::{
        auth_limits::{Scheme, native_static},
        native,
    },
    tx::{TransactionInput, TransactionOutpoint},
};

// Zero lengths and the first variant suffice for these shape fixtures.
// They confer no permission to enable a protocol or credit a payment.
fn empty<T: borsh::BorshDeserialize>() -> Box<T> {
    Box::new(T::deserialize(&mut &[0u8; 1024][..]).unwrap())
}

fn bond() -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(4), 0))
}

fn tx(object: Object, payers: u32) -> Transaction {
    let bytes = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
    let mut script = native::MAGIC.to_vec();
    script.resize(script.len() + misaka_pq_auth::account::KEY_PAIR_BYTES + SIG, 0);
    let inputs = (0..payers)
        .map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(5), i), script.clone(), 0, 1))
        .collect();
    Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes)
}

fn candidate(composite: bool) -> Object {
    let mut payload = empty::<PalwCandidateSubmissionV1>();
    if composite {
        let h = Hash64::from_u64_word;
        payload.artifact = PalwTirArtifactRefV1::Composite { parent_class: h(1), parent_root: h(2), adapter_root: h(3), p: 1 };
    }
    Object::CandidateSubmitted { payload, submitter: bond(), signature: vec![0; SIG] }
}

fn licence(key: usize, sig: usize) -> Object {
    let mut payload = empty::<material::PalwTeacherLicenceV1>();
    payload.rights_holder_key = vec![0; key];
    payload.domains = vec![1, 3];
    Object::TeacherLicenceRegistered { payload, signature: vec![0; sig] }
}

#[test]
fn improvement_carriage_prices_nine_signers_and_five_openings_or_deposits() {
    let sig = || vec![0; SIG];
    let artifact = material::PalwTeachingArtifactV1 {
        line_id: Hash64::default(),
        kind: state::PalwTeachingArtifactKindV1::Answer,
        task_id: Hash64::default(),
        teacher_type: state::PalwTeacherClassV1::OpenDistill,
        teacher_id: Hash64::default(),
        license_class: Hash64::default(),
        provenance_commitment: Hash64::default(),
        output_hash: Hash64::default(),
        verification_type: state::PalwVerificationTypeV1::Exact,
        answer_span: vec![1, 2],
        salt: Hash64::default(),
    };
    let rows = [
        (70, Object::ModelLineImprovementPolicySet { payload: empty(), signature: sig() }, 1),
        (71, Object::HardCaseSubmitted { payload: empty(), submitter: bond(), signature: sig() }, 1),
        (72, Object::DataUseOptIn { payload: empty(), signature: sig() }, 1),
        (73, Object::SetterSetCommitted { payload: empty(), setter: bond(), signature: sig() }, 1),
        (74, Object::SetterSetRevealed { payload: empty() }, 0),
        (75, Object::SetterKeysRevealed { payload: empty() }, 0),
        (76, Object::DatasetRegistered { payload: empty(), registrant: bond(), signature: sig() }, 1),
        (77, Object::TeachingArtifactCommitted { payload: empty(), teacher: bond(), signature: sig() }, 1),
        (78, Object::TeachingArtifactRevealed { payload: Box::new(artifact) }, 0),
        (79, licence(KEY, SIG), 1),
        (80, candidate(false), 1),
        (81, Object::LineageHeadRolledBack { payload: empty(), filer: bond(), signature: sig() }, 1),
        (82, Object::ImprovementPoolFunded { payload: empty() }, 0),
        (86, Object::HardCaseKeyRevealed { payload: empty() }, 0),
    ];
    for (tag, object, checks) in rows {
        let mut row = tx(object, 1);
        assert_eq!(row.payload[PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes().len()], tag);
        assert_eq!(native_static(&row).unwrap(), Scheme::MlDsa87.cost().times(checks + 1).unwrap(), "{tag}");
        row.payload.push(0);
        assert!(native_static(&row).is_err(), "{tag}");
        row.payload.truncate(row.payload.len() - 2);
        assert!(native_static(&row).is_err(), "{tag}");
    }
    for (key, sig) in [(KEY - 1, SIG), (KEY + 1, SIG), (KEY, SIG - 1), (KEY, SIG + 1)] {
        assert!(native_static(&tx(licence(key, sig), 1)).is_err());
    }
}

#[test]
fn only_an_active_composite_rechecks_the_submitter_before_admission_sizing() {
    let unit = Scheme::MlDsa87.cost();
    for (composite, active) in [(false, true), (true, false), (true, true), (true, false)] {
        for payers in [16, 17] {
            let row = tx(candidate(composite), payers);
            let mut meter = Block::default();
            meter.reserve_native(&row).unwrap();
            let again = composite && active;
            let refused = again && payers == 17;
            assert_eq!(meter.reserve_improvement_candidate_v1(&row, active).is_err(), refused);
            let charged = u64::from(payers) + 1 + u64::from(again && !refused);
            assert_eq!(meter.used(), unit.times(charged).unwrap());
        }
    }
}
