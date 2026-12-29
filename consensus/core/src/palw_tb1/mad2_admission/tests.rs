use super::*;
use crate::palw_tb1::mad2_authority::roster_marker;
use libcrux_ml_dsa::ml_dsa_87;

fn transaction(payload: Vec<u8>) -> Transaction {
    Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
}

#[test]
fn assigned_votes_bind_optional_measurement_independently_of_case_id() {
    let network = [42; 64];
    let keys = (1..=4).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
    let id = Hash64::from_u64_word;
    let authority = AdmissionAuthorityReceipt {
        block: id(1),
        policy: id(2),
        version: 8,
        marker: roster_marker(network, 7, 1, keys.iter().map(|k| k.verification_key.as_slice())),
    };
    let anchor = id(3);
    for measurement_ref in [None, Some(id(4))] {
        let proposal = AdmissionProposal {
            proposal_id: id(5),
            model: id(55),
            artifact_root: id(59),
            registration_ref: id(56),
            readout: crate::palw_qf1::ReadoutMetadata { manifest: id(57), final_norm: 1, scales: [id(58); crate::palw_qf1::ROLES] },
            descriptor: id(6),
            kernel_contract: id(7),
            measurement_ref,
            policy: authority.policy,
            policy_version: authority.version,
            generation: 2,
            deadline_exclusive: 50,
        };
        let payload = proposal.evidence_payload().unwrap();
        let opening_tx = transaction(payload);
        assert_eq!(opening(std::slice::from_ref(&opening_tx), authority, 49), Some(proposal));
        assert_eq!(opening(&[opening_tx.clone(), opening_tx], authority, 49), None);
        for yes in [true, false] {
            let message = ballot(proposal.commitment(authority), anchor, yes);
            let mut wire = QUORUM_TAG.to_vec();
            wire.extend_from_slice(&7u64.to_be_bytes());
            wire.extend_from_slice(&1u32.to_be_bytes());
            for key in &keys {
                wire.extend_from_slice(key.verification_key.as_slice());
            }
            wire.extend_from_slice(anchor.as_byte_slice());
            wire.push(yes.into());
            for (i, key) in keys[..3].iter().enumerate() {
                let sig = ml_dsa_87::sign(&key.signing_key, &message, SIGN_DOMAIN, [88; 32]).unwrap();
                wire.extend_from_slice(&(i as u32).to_be_bytes());
                wire.extend_from_slice(sig.as_slice());
                let bytes = &wire[QUORUM_TAG.len()..];
                if i == 0 {
                    assert_eq!(evidence_signers(bytes, network, authority, &proposal, anchor, yes), Some((vec![0], None)));
                    assert!(evidence_signers(bytes, network, authority, &proposal, anchor, !yes).is_none());
                    assert!(evidence_signers(bytes, network, authority, &proposal, id(99), yes).is_none());
                }
                if i == 1 {
                    assert!(verify(|_| Some(proposal), network, authority, 49, &[transaction(wire.clone())]).is_none());
                }
            }
            let archive = &wire[QUORUM_TAG.len()..];
            let (slots, marker) = evidence_signers(archive, network, authority, &proposal, anchor, yes).unwrap();
            assert_eq!(slots, [0, 1, 2]);
            assert!(marker.is_some());
            let accepted = AdmissionDecision { anchor, proposal, yes, marker: marker.unwrap() };
            assert_eq!(retained_quorum_counts(archive, network, authority, accepted), Some((4, 3, 3)));
            assert!(retained_quorum_counts(archive, [43;64], authority, accepted).is_none());
            assert!(retained_quorum_counts(archive, network, authority, AdmissionDecision { yes: !yes, ..accepted }).is_none());
            let mut changed = archive.to_vec();
            *changed.last_mut().unwrap() ^= 1;
            assert!(retained_quorum_counts(&changed, network, authority, accepted).is_none());
            changed.pop();
            assert!(retained_quorum_counts(&changed, network, authority, accepted).is_none());
            let txs = [transaction(wire)];
            let check = |p, net, daa| verify(|a| (a == anchor).then_some(p), net, authority, daa, &txs);
            assert_eq!(check(proposal, network, 49).unwrap().yes, yes);
            assert!(check(proposal, network, 50).is_none());
            assert!(check(proposal, [43; 64], 49).is_none());
            for changed in [
                AdmissionProposal { proposal_id: id(8), ..proposal },
                AdmissionProposal { generation: 3, ..proposal },
                AdmissionProposal { measurement_ref: Some(id(9)), ..proposal },
            ] {
                assert!(check(changed, network, 49).is_none());
            }
        }
    }
}
