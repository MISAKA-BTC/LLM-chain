//! Local verifier replay and native inner-75 ballots for independent FOW1 draws.
use super::*;
use crate::tb1_exposure::stable_import_epoch;
use kaspa_consensus_core::{
    palw_security_certification_v1::Fow1CertificationDutyV1,
    palw_state_v2::{PalwBondKeyV2, PalwBondStatusV2, PalwConsensusObjectV2},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use misaka_palw_kernel::model_eligibility_v1::{ELIGIBILITY_ATTESTATION_VERSION_V1, EligibilityAttestationV1, EligibilityVerdictV1};
use misaka_palw_tir_exec::node::qf1::LocalInstance;

impl BranchExecInput<'_> {
    /// Reconstruct the independent verifier's unsigned Gate C object from its
    /// selected draw and a fresh local execution of the signed Original.
    pub fn replay_fow1_certification(
        &self,
        native: &dyn ConsensusApi,
        verifier: PalwBondKeyV2,
        exam: [u8; 64],
        instance: &LocalInstance<'_>,
    ) -> io::Result<EligibilityAttestationV1> {
        self.finish_fow1_replay(native, verifier, exam, instance, |_, attestation| Ok(attestation))
    }

    fn finish_fow1_replay<T>(
        &self,
        native: &dyn ConsensusApi,
        verifier: PalwBondKeyV2,
        exam: [u8; 64],
        instance: &LocalInstance<'_>,
        finish: impl FnOnce(&Fow1CertificationDutyV1, EligibilityAttestationV1) -> io::Result<T>,
    ) -> io::Result<T> {
        if !self.native_certificate {
            return Err(invalid("FOW1 certification requires a native EXEC certificate"));
        }
        let epoch = stable_import_epoch(native)?;
        let moved = || io::Error::new(io::ErrorKind::WouldBlock, "FOW1 certification view changed");
        let read = || {
            if native.get_sink() != self.parent || stable_import_epoch(native)? != epoch {
                return Err(moved());
            }
            let duties = native.fow1_certification_duties_v1(verifier, self.parent).ok_or_else(moved)?;
            duties.into_iter().find(|d| d.certification_id == exam).ok_or_else(|| invalid("no outstanding FOW1 certification draw"))
        };
        let duty = read()?;
        let (claimed, replayed) = self.replay_accepted_original(native, duty.original_block, duty.original, instance)?;
        if !self.input.terms.threshold()?.admits_ticket_be(&claimed.ticket) {
            return Err(invalid("FOW1 replay ticket misses the signed EXEC target"));
        }
        let result = finish(&duty, completed_fow1_attestation(self.input.chain, verifier, &duty, &claimed, &replayed)?)?;
        if read()? != duty || stable_import_epoch(native)? != epoch || native.get_sink() != self.parent {
            return Err(moved());
        }
        Ok(result)
    }
}

impl ExecInputBatch<'_> {
    /// Produce the normal inner-75 route object for the verifier's enrolled
    /// bond. Read the selected draw again after signing, before handing off.
    pub fn signed_fow1_certification(
        &self,
        native: &dyn ConsensusApi,
        parent_state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        exam: [u8; 64],
        max_close_bytes: usize,
        instance: &LocalInstance<'_>,
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<PalwConsensusObjectV2> {
        self.signed_fow1_certification_with_resolver(native, parent_state, exam, max_close_bytes, |_| Ok(instance), key, randomness)
    }

    /// Look up the held instance only after resolving the verifier's own draw,
    /// Original and certified EXEC slot. Recheck the returned instance before execution.
    pub fn signed_fow1_certification_with_resolver<'model, 'artifact: 'model>(
        &self,
        native: &dyn ConsensusApi,
        parent_state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        exam: [u8; 64],
        max_close_bytes: usize,
        resolve: impl FnOnce(misaka_palw_tir_exec::node::qf1::Identity) -> io::Result<&'model LocalInstance<'artifact>>,
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<PalwConsensusObjectV2> {
        let active = || native.palw_bond_of_pubkey_v2(key.verification_key.as_slice());
        let Some((signer, PalwBondStatusV2::Active)) = active() else {
            return Err(invalid("FOW1 verifier lacks an active enrolled bond"));
        };
        let parent = parent_state.last_point().ok_or_else(|| invalid("missing FOW1 verifier parent"))?.block;
        let epoch = stable_import_epoch(native)?;
        if native.get_sink() != parent {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "FOW1 signing parent changed"));
        }
        let rows = native
            .fow1_certification_duties_v1(signer, parent)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "FOW1 draw unavailable"))?;
        let duty =
            rows.into_iter().find(|d| d.certification_id == exam).ok_or_else(|| invalid("no outstanding FOW1 certification draw"))?;
        let block = super::original::read_accepted_block(native, duty.original_block)?;
        let source = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::from_transactions(
            block.transactions.iter(),
        )
        .map_err(|why| invalid(why.reason()))?;
        if source.claim != duty.original {
            return Err(invalid("FOW1 draw differs from the accepted Original"));
        }
        let branch = self.derive_native_at_parent(native, parent_state, source.close, source.slot, max_close_bytes)?;
        let expected = branch.derived().registered_qf1_identity().map_err(io::Error::other)?;
        let instance = resolve(expected)?;
        branch.finish_fow1_replay(native, signer, exam, instance, |observed, attestation| {
            if observed != &duty {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "FOW1 signing draw changed"));
            }
            let object = sign_fow1_attestation(attestation, signer, key, randomness)?;
            if active() != Some((signer, PalwBondStatusV2::Active)) || stable_import_epoch(native)? != epoch {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "FOW1 verifier enrollment changed"));
            }
            Ok(object)
        })
    }
}

fn completed_fow1_attestation(
    network: [u8; 64],
    signer: PalwBondKeyV2,
    duty: &Fow1CertificationDutyV1,
    claimed: &LocalOriginalBody,
    replayed: &LocalOriginalBody,
) -> io::Result<EligibilityAttestationV1> {
    let verifier = kaspa_consensus_core::palw_kernel_route_v1::palw_kernel_bond_id_v1(&signer);
    let exam = duty.certification_id;
    let data = borsh::to_vec(&(exam, verifier, duty.original, duty.original_block, replayed))?;
    Ok(EligibilityAttestationV1 {
        version: ELIGIBILITY_ATTESTATION_VERSION_V1,
        network,
        exam,
        verifier,
        verdict: EligibilityVerdictV1::Reproduced,
        claim_mismatches: if claimed == replayed { Vec::new() } else { vec![0] },
        transcript: misaka_palw_kernel::hash::id(b"misaka-palw/fow1/gate-c-replay/v1", &data),
    })
}

fn sign_fow1_attestation(
    attestation: EligibilityAttestationV1,
    signer: PalwBondKeyV2,
    key: &MLDSA87KeyPair,
    randomness: [u8; 32],
) -> io::Result<PalwConsensusObjectV2> {
    use kaspa_consensus_core::palw_kernel_route_v1::{PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1, palw_kernel_route_message_v1};
    let network = Hash64::from_bytes(attestation.network);
    let bytes = misaka_palw_kernel::route::KernelRouteObjectV1::AttestEligibilityExamV1 { attestation }.encode();
    let message = palw_kernel_route_message_v1(network, &signer, &bytes);
    let signature =
        kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, message.as_byte_slice(), PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1, randomness)
            .map_err(|_| invalid("FOW1 verifier signature failed"))?;
    Ok(PalwConsensusObjectV2::KernelRouteV1 { bytes, signer, signature: signature.as_slice().to_vec() })
}

#[cfg(test)]
mod certification_tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_kernel_route_v1::{PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1, palw_kernel_route_message_v1},
        palw_security_certification_v1::Fow1CertificationDutyV1,
        tx::TransactionOutpoint,
    };
    use misaka_palw_kernel::route::KernelRouteObjectV1;

    #[test]
    fn signed_fow1_ballots_bind_the_verifier_domain_and_complete_local_result() {
        let h = Hash64::from_u64_word;
        let signer = PalwBondKeyV2(TransactionOutpoint::new(h(3), 1));
        let key = ml_dsa_87::generate_key_pair([9; 32]);
        let duty = Fow1CertificationDutyV1 {
            certification_id: h(4).as_bytes(),
            original: h(5),
            original_block: h(6),
            anchor: (1, h(7).as_bytes()),
            drawn_daa: 12,
            deadline_daa: 24,
            positions: 2,
        };
        let claimed = LocalOriginalBody { counts: [8, 1, 1, 4], roots: [h(2); 4], ticket: [1; 32] };
        let mut different = claimed.clone();
        different.roots[3] = h(8);
        let mut transcripts = Vec::new();
        let payer = kaspa_pq_validator_core::ValidatorKey::from_seed([42; 32]);
        let change = crate::bundle::funding_spk_of_pubkey_v1(payer.public_key());
        let funding = kaspa_consensus_core::tx::UtxoEntry::new(10_000_000, change.clone(), 1, false);
        let fee = kaspa_pq_validator_core::PALW_TX_FEE_FLOOR_SOMPI;
        for result in [&claimed, &different] {
            let vote = completed_fow1_attestation(h(1).as_bytes(), signer, &duty, &claimed, result).unwrap();
            vote.validate().unwrap();
            assert_eq!(vote.claim_mismatches, if result == &claimed { vec![] } else { vec![0] });
            transcripts.push(vote.transcript);
            let object = sign_fow1_attestation(vote.clone(), signer, &key, [12; 32]).unwrap();
            let tx = payer.build_palw_lifecycle_tx(&object, TransactionOutpoint::new(h(10), 0), &funding, fee).unwrap();
            crate::relay::carrier_funding_signature_valid(&tx, &funding).unwrap();
            assert_eq!(tx.outputs.len(), 1);
            assert_eq!((tx.outputs[0].value, &tx.outputs[0].script_public_key), (funding.amount - fee, &change));
            let mut repriced = tx.clone();
            repriced.outputs[0].value -= 1;
            repriced.finalize();
            assert!(crate::relay::carrier_funding_signature_valid(&repriced, &funding).is_err());
            let extracted = kaspa_consensus_core::palw_lifecycle_objects_v2::palw_lifecycle_objects_from_accepted_txs_v2(&[tx]);
            assert!(extracted.skipped.is_empty());
            assert_eq!(extracted.objects.len(), 1);
            assert_eq!(extracted.objects[0].object, object);
            let PalwConsensusObjectV2::KernelRouteV1 { bytes, signer: sender, signature } = object else {
                panic!("expected native route object")
            };
            assert_eq!(sender, signer);
            assert!(matches!(KernelRouteObjectV1::decode(&bytes).unwrap(),
                KernelRouteObjectV1::AttestEligibilityExamV1 { attestation } if attestation == vote));
            let sig = ml_dsa_87::MLDSA87Signature::new(signature.try_into().unwrap());
            let check = |domain| {
                kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
                    &key.verification_key,
                    palw_kernel_route_message_v1(domain, &sender, &bytes).as_byte_slice(),
                    PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1,
                    &sig,
                )
            };
            assert!(check(h(1)).is_ok());
            assert!(check(h(2)).is_err());
        }
        assert_ne!(transcripts[0], transcripts[1]);
    }
}
