//! Real ML-DSA-87 authentication through the public RFC-0007 admission entry.
//! This independent target does not compile the entire core cfg(test) harness.
//! The private verify_rows boundary tests remain in mad2_quorum.rs.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    header::Header,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        mad2_admission::{self as admission, AdmissionDecision, AdmissionProposal},
        mad2_authority::{self as authority, AdmissionAuthorityReceipt},
        mad2_quorum,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

const ROW_BYTES: usize = 4 + MLDSA87_SIGNATURE_LEN;
const EPOCH: u64 = 7;
const ACCEPTING_DAA: u64 = 49;

fn transaction(payload: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

struct Fixture {
    f: u32,
    network: [u8; 64],
    keys: Vec<MLDSA87KeyPair>,
    authority: AdmissionAuthorityReceipt,
    anchor: Hash64,
    proposal: AdmissionProposal,
}

impl Fixture {
    fn new(f: u32) -> Self {
        let network = [42; 64];
        let keys: Vec<_> = (1..=3 * f + 1).map(|seed| ml_dsa_87::generate_key_pair([seed as u8; 32])).collect();
        let public_keys: Vec<_> =
            keys.iter().map(|key| MLDSA87VerificationKey::new(key.verification_key.as_slice().try_into().unwrap())).collect();
        let id = Hash64::from_u64_word;
        // Authenticate the fixed, unique MAD2 roster through the public
        // enrollment parser rather than manufacture an authority receipt.
        let terms = authority::assignment_terms(id(2), 8, EPOCH, f, &public_keys).unwrap();
        let plan = Tb1BootstrapPlan {
            isolation: authority::assignment_digest(&terms),
            holder_keys: std::array::from_fn(|slot| public_keys[slot].as_slice().try_into().unwrap()),
            exchange_blue: 1,
            complaint_blue: 2,
            reveal_blue: 3,
            consistent_blue: 4,
            ready_blue: 5,
            rounds: [[7, 20, 30], [8, 21, 31]],
        };
        plan.rounds(network).unwrap();
        let enrollment = Block::new(
            Header::from_precomputed_hash(id(1), vec![]),
            vec![transaction(authority::enrollment_payload(&plan, &terms).unwrap())],
        );
        let marker = authority::roster_marker(network, EPOCH, f, public_keys.iter().map(|key| key.as_slice()));
        let authority = AdmissionAuthorityReceipt::from_candidate(&enrollment, plan.id(), network, marker).unwrap();
        // Same field contract as the existing mad2_admission/tests.rs fixture.
        let proposal = AdmissionProposal {
            proposal_id: id(5),
            model: id(55),
            artifact_root: id(59),
            registration_ref: id(56),
            readout: kaspa_consensus_core::palw_qf1::ReadoutMetadata {
                manifest: id(57),
                final_norm: 1,
                scales: [id(58); kaspa_consensus_core::palw_qf1::ROLES],
            },
            descriptor: id(6),
            kernel_contract: id(7),
            measurement_ref: None,
            policy: authority.policy,
            policy_version: authority.version,
            generation: 2,
            deadline_exclusive: 50,
        };
        let opening = transaction(proposal.evidence_payload().unwrap());
        let opened = admission::opening(std::slice::from_ref(&opening), authority, ACCEPTING_DAA).unwrap();
        assert_eq!(opened, proposal);
        Self { f, network, keys, authority, anchor: id(3), proposal: opened }
    }

    fn quorum(&self) -> usize {
        (2 * self.f + 1) as usize
    }

    fn rows_offset(&self) -> usize {
        admission::QUORUM_TAG.len() + 8 + 4 + self.keys.len() * MLDSA87_PUBKEY_LEN + 64 + 1
    }

    fn message(&self, yes: bool) -> [u8; 64] {
        admission::ballot(self.proposal.commitment(self.authority), self.anchor, yes)
    }

    fn signed_payload(&self, yes: bool, count: usize, sign_context: &[u8]) -> Vec<u8> {
        assert!(count <= self.keys.len());
        let mut wire = admission::QUORUM_TAG.to_vec();
        wire.extend_from_slice(&EPOCH.to_be_bytes());
        wire.extend_from_slice(&self.f.to_be_bytes());
        for key in &self.keys {
            wire.extend_from_slice(key.verification_key.as_slice());
        }
        wire.extend_from_slice(self.anchor.as_byte_slice());
        wire.push(u8::from(yes));
        assert_eq!(wire.len(), self.rows_offset());
        for (slot, key) in self.keys.iter().take(count).enumerate() {
            let signature = ml_dsa_87::sign(&key.signing_key, &self.message(yes), sign_context, [88; 32]).unwrap();
            wire.extend_from_slice(&(slot as u32).to_be_bytes());
            wire.extend_from_slice(signature.as_slice());
        }
        wire
    }

    fn check(&self, wire: &[u8]) -> Option<AdmissionDecision> {
        self.check_at(wire, self.proposal, self.network, self.authority, ACCEPTING_DAA)
    }

    fn check_at(
        &self,
        wire: &[u8],
        pending: AdmissionProposal,
        network: [u8; 64],
        authority: AdmissionAuthorityReceipt,
        daa: u64,
    ) -> Option<AdmissionDecision> {
        admission::verify(|anchor| (anchor == self.anchor).then_some(pending), network, authority, daa, &[transaction(wire.to_vec())])
    }
}

#[test]
fn mad2_public_verify_checks_general_quorums_and_rejects_malformed_evidence() {
    for f in [1, 2] {
        let fixture = Fixture::new(f);
        let start = fixture.rows_offset();
        let quorum = fixture.quorum();
        let n = fixture.keys.len();
        for yes in [false, true] {
            let full = fixture.signed_payload(yes, n, admission::SIGN_DOMAIN);
            for count in quorum..=n {
                let payload = &full[..start + count * ROW_BYTES];
                let verified = fixture.check(payload).expect("a fixed n = 3f + 1 roster accepts q through n real votes");
                assert_eq!(verified.anchor, fixture.anchor);
                assert_eq!(verified.proposal, fixture.proposal);
                assert_eq!(verified.yes, yes);
                let marker: [u8; 64] = Sha3_512::new()
                    .chain_update(admission::QUORUM_DOMAIN)
                    .chain_update(fixture.message(yes))
                    .chain_update(&payload[start..])
                    .finalize()
                    .into();
                assert_eq!(verified.marker, marker, "the existing ordered-row marker contract is unchanged");
            }
        }

        let full = fixture.signed_payload(true, n, admission::SIGN_DOMAIN);
        let valid = full[..start + quorum * ROW_BYTES].to_vec();
        let mut invalid = vec![
            ("empty quorum", valid[..start].to_vec()),
            ("sub-quorum", valid[..start + (quorum - 1) * ROW_BYTES].to_vec()),
            ("partial signature", valid[..valid.len() - 1].to_vec()),
        ];
        let mut excessive = full.clone();
        excessive.extend_from_slice(&full[start..start + ROW_BYTES]);
        invalid.push(("more than n rows", excessive));
        let mut trailing = valid.clone();
        trailing.push(0);
        invalid.push(("trailing byte", trailing));
        let mut repeated = valid.clone();
        repeated[start + ROW_BYTES..start + 2 * ROW_BYTES].copy_from_slice(&valid[start..start + ROW_BYTES]);
        invalid.push(("repeated signer", repeated));
        let mut unordered = valid.clone();
        unordered[start..start + ROW_BYTES].copy_from_slice(&valid[start + ROW_BYTES..start + 2 * ROW_BYTES]);
        unordered[start + ROW_BYTES..start + 2 * ROW_BYTES].copy_from_slice(&valid[start..start + ROW_BYTES]);
        invalid.push(("unordered signers", unordered));
        let mut outside = valid.clone();
        let last = start + (quorum - 1) * ROW_BYTES;
        outside[last..last + 4].copy_from_slice(&(n as u32).to_be_bytes());
        invalid.push(("signer outside the roster", outside));
        let mut modified = valid.clone();
        modified[start + 4] ^= 1;
        invalid.push(("tampered signature", modified));
        let mut short_roster = valid.clone();
        short_roster.remove(admission::QUORUM_TAG.len() + 8 + 4);
        invalid.push(("truncated roster key", short_roster));
        let mut zero_faults = valid.clone();
        zero_faults[admission::QUORUM_TAG.len() + 8..admission::QUORUM_TAG.len() + 12].fill(0);
        invalid.push(("f = 0", zero_faults));
        let mut wrong_key = valid.clone();
        wrong_key[admission::QUORUM_TAG.len() + 12] ^= 1;
        invalid.push(("key outside the enrolled roster", wrong_key));
        let mut old_tag = valid.clone();
        old_tag[..8].copy_from_slice(mad2_quorum::TAG);
        invalid.push(("retained tag is not a current-ballot fallback", old_tag));
        let mut wrong_decision = valid.clone();
        wrong_decision[start - 1] = 2;
        invalid.push(("unknown decision", wrong_decision));
        let mut flipped_decision = valid.clone();
        flipped_decision[start - 1] = 0;
        invalid.push(("YES signature reused for NO", flipped_decision));
        for (reason, payload) in invalid {
            assert!(fixture.check(&payload).is_none(), "f = {f}: {reason} must be rejected");
        }
        let tx = transaction(valid);
        assert!(
            admission::verify(
                |anchor| (anchor == fixture.anchor).then_some(fixture.proposal),
                fixture.network,
                fixture.authority,
                ACCEPTING_DAA,
                &[tx.clone(), tx],
            )
            .is_none(),
            "multiple quorum carriers do not provide a fallback"
        );
    }
}

#[test]
fn mad2_public_verify_binds_context_and_matches_the_existing_signature_backend() {
    for f in [1, 2] {
        let fixture = Fixture::new(f);
        let valid = fixture.signed_payload(true, fixture.quorum(), admission::SIGN_DOMAIN);
        assert!(fixture.check(&valid).is_some());

        // The same ML-DSA-87 bytes and contexts accepted by the former CPU
        // dispatcher must be accepted by the production portable verifier.
        // Negative evidence is checked by both, without skipping signatures.
        for row in valid[fixture.rows_offset()..].chunks_exact(ROW_BYTES) {
            let slot = u32::from_be_bytes(row[..4].try_into().unwrap()) as usize;
            let key = &fixture.keys[slot].verification_key;
            let signature = MLDSA87Signature::new(row[4..].try_into().unwrap());
            let message = fixture.message(true);
            assert!(ml_dsa_87::verify(key, &message, admission::SIGN_DOMAIN, &signature).is_ok());
            assert!(ml_dsa_87::portable::verify(key, &message, admission::SIGN_DOMAIN, &signature).is_ok());
            assert!(ml_dsa_87::verify(key, &message, mad2_quorum::SIGN_DOMAIN, &signature).is_err());
            assert!(ml_dsa_87::portable::verify(key, &message, mad2_quorum::SIGN_DOMAIN, &signature).is_err());
            let mut corrupted: [u8; MLDSA87_SIGNATURE_LEN] = row[4..].try_into().unwrap();
            corrupted[0] ^= 1;
            let signature = MLDSA87Signature::new(corrupted);
            assert!(ml_dsa_87::verify(key, &message, admission::SIGN_DOMAIN, &signature).is_err());
            assert!(ml_dsa_87::portable::verify(key, &message, admission::SIGN_DOMAIN, &signature).is_err());
        }

        let wrong_context = fixture.signed_payload(true, fixture.quorum(), mad2_quorum::SIGN_DOMAIN);
        assert!(fixture.check(&wrong_context).is_none(), "valid signatures in the retained v1 context are not v2 ballots");
        assert!(fixture.check_at(&valid, fixture.proposal, [43; 64], fixture.authority, ACCEPTING_DAA).is_none());
        assert!(fixture.check_at(&valid, fixture.proposal, fixture.network, fixture.authority, 50).is_none());
        for changed in [
            AdmissionAuthorityReceipt { block: Hash64::from_u64_word(99), ..fixture.authority },
            AdmissionAuthorityReceipt { policy: Hash64::from_u64_word(99), ..fixture.authority },
            AdmissionAuthorityReceipt { version: fixture.authority.version + 1, ..fixture.authority },
        ] {
            assert!(fixture.check_at(&valid, fixture.proposal, fixture.network, changed, ACCEPTING_DAA).is_none());
        }
        for changed in [
            AdmissionProposal { proposal_id: Hash64::from_u64_word(99), ..fixture.proposal },
            AdmissionProposal { generation: fixture.proposal.generation + 1, ..fixture.proposal },
            AdmissionProposal { measurement_ref: Some(Hash64::from_u64_word(99)), ..fixture.proposal },
        ] {
            assert!(fixture.check_at(&valid, changed, fixture.network, fixture.authority, ACCEPTING_DAA).is_none());
        }
        let mut wrong_epoch = valid.clone();
        wrong_epoch[admission::QUORUM_TAG.len()..admission::QUORUM_TAG.len() + 8].copy_from_slice(&(EPOCH + 1).to_be_bytes());
        assert!(fixture.check(&wrong_epoch).is_none());
        let mut wrong_anchor = valid.clone();
        wrong_anchor[fixture.rows_offset() - 65] ^= 1;
        assert!(fixture.check(&wrong_anchor).is_none());
    }
}
