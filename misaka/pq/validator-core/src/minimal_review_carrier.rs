//! Ordinary payer-signed carriers for the adopted common Panel and Job contracts.
use super::{Transaction, TransactionOutpoint, UtxoEntry, ValidatorKey};
use kaspa_consensus_core::{
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_fast_final600::offer::JobOfferV1,
    palw_minimal_review_v1::operator::{self, MinimalOperatorRegistrationV1},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

impl ValidatorKey {
    /// Inner consents must already bind the complete native enrollment. The
    /// supplied Bond key is an observation, never a replacement for node admission.
    pub fn build_minimal_operator_registration_tx(
        &self,
        body: &MinimalOperatorRegistrationV1,
        operator_signature: &[u8; MLDSA87_SIGNATURE_LEN],
        bond_signature: &[u8; MLDSA87_SIGNATURE_LEN],
        bond_key: &[u8; MLDSA87_PUBKEY_LEN],
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        fee: u64,
    ) -> Result<Transaction, String> {
        if point == body.bond.0 {
            return Err("operator carrier cannot spend its Bond".into());
        }
        let payload = body.encode(operator_signature, bond_signature).map_err(|e| e.to_string())?;
        operator::verify(&payload, bond_key).map_err(|e| e.to_string())?;
        self.build_funded_overlay_tx(SUBNETWORK_ID_PALW_LIFECYCLE, payload, point, entry, fee, false)
    }

    /// The three purpose signatures bind the same immutable v2 body. Funding
    /// the carrier neither reserves the fee inputs nor admits the Job locally.
    pub fn build_minimal_review_job_tx(
        &self,
        offer: &JobOfferV1,
        signatures: [&[u8; MLDSA87_SIGNATURE_LEN]; 3],
        reward_owner: &[u8; MLDSA87_PUBKEY_LEN],
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        fee: u64,
    ) -> Result<Transaction, String> {
        use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey, portable};
        let review = offer.review.as_ref().ok_or("minimal Job lacks review terms")?;
        if offer.version != 2
            || point == review.fee_input
            || point == offer.original_fee.input
            || point == offer.job.quote.funding_bond.0
            || point == review.miner_bond.0
        {
            return Err("minimal Job carrier reuses a protected source or wrong version".into());
        }
        offer.job.validate().map_err(|e| e.to_string())?;
        review.validate().map_err(|e| e.to_string())?;
        let message = offer.message().map_err(|e| e.to_string())?;
        for ((key, domain), signature) in [offer.job.owner, *reward_owner, offer.original_fee.payer_key]
            .into_iter()
            .zip(offer.signature_domains().map_err(|e| e.to_string())?)
            .zip(signatures)
        {
            if portable::verify(&MLDSA87VerificationKey::new(key), &message, domain, &MLDSA87Signature::new(*signature)).is_err() {
                return Err("minimal Job purpose signature differs from native owner".into());
            }
        }
        let payload = offer.payload(signatures).map_err(|e| e.to_string())?;
        self.build_funded_overlay_tx(SUBNETWORK_ID_PALW_LIFECYCLE, payload, point, entry, fee, false)
    }
}
