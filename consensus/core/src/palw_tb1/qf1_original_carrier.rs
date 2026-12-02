//! Body evidence for an isolated QF1 Original. The reader still authenticates
//! the Original against its EXEC input and the source block's commitment.
use super::{
    exec_close_carrier::ExecCloseCarrier,
    exec_registration::{ExecRegistration, ExecRegistrationProfile, exec_target_threshold, registration_key},
    releases::Tb1BeaconSeed,
};
use crate::{
    Hash64,
    block::Block,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    palw_model_market_v1::moe2::{
        award_reference::{Moe2AwardReference, Moe2AwardSource},
        settlement::Moe2ExecSlot,
    },
    palw_qf1::{TreeKind, TreeRoot, ticket},
    palw_state_v2::PalwChainStateV2,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub(super) const TAG: &[u8; 8] = b"TB1ORG01";
pub const QF1_ORIGINAL_BODY_BYTES: usize = 4 * (8 + 64) + 32;
const SIGNATURE_BYTES: usize = 4627;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1OriginalCarrierError {
    Missing,
    Multiple,
    Encoding,
}

pub struct Qf1OriginalCarrier<'a> {
    pub body: &'a [u8; QF1_ORIGINAL_BODY_BYTES],
    pub signature: &'a [u8; SIGNATURE_BYTES],
}

impl<'a> Qf1OriginalCarrier<'a> {
    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(TAG.len() + QF1_ORIGINAL_BODY_BYTES + SIGNATURE_BYTES);
        payload.extend_from_slice(TAG);
        payload.extend_from_slice(self.body);
        payload.extend_from_slice(self.signature);
        payload
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self, Qf1OriginalCarrierError> {
        use Qf1OriginalCarrierError::Encoding;
        let fields = payload.strip_prefix(TAG).ok_or(Encoding)?;
        let (body, signature) = fields.split_first_chunk().ok_or(Encoding)?;
        Ok(Self { body, signature: signature.try_into().map_err(|_| Encoding)? })
    }

    pub fn from_block(block: &'a Block) -> Result<Self, Qf1OriginalCarrierError> {
        use Qf1OriginalCarrierError::{Missing, Multiple};
        let mut carriers =
            block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
        let carrier = carriers.next().ok_or(Missing)?;
        if carriers.next().is_some() {
            return Err(Multiple);
        }
        Self::decode(&carrier.payload)
    }

    pub(super) fn counts_and_roots(&self) -> ([u64; 4], [Hash64; 4]) {
        let counts = std::array::from_fn(|i| u64::from_le_bytes(self.body[8 * i..8 * (i + 1)].try_into().unwrap()));
        let roots = std::array::from_fn(|i| Hash64::from_bytes(self.body[32 + 64 * i..32 + 64 * (i + 1)].try_into().unwrap()));
        (counts, roots)
    }

    pub(super) fn ticket(&self) -> &[u8; 32] {
        self.body.last_chunk().expect("fixed-size Original ticket")
    }

    fn check_ticket(&self, attempt: [u8; 32], hex64: Option<Hash64>) -> Result<(), &'static str> {
        let (counts, roots) = self.counts_and_roots();
        if let Some(descriptor) = hex64 {
            let expected = crate::palw_qf1::hex64_terminal::hex64_work_ticket(&descriptor.as_bytes(), &attempt, &counts, &roots)
                .map_err(|_| "invalid HEX64 Original tree counts")?;
            return (self.ticket() == &expected).then_some(()).ok_or("HEX64 Original Ticket differs from the certified roots");
        }
        let root = |i: usize, kind| TreeRoot::from_claimed_digest(attempt, kind, counts[i], roots[i].as_bytes());
        let roots = [root(0, TreeKind::Input)?, root(1, TreeKind::Answer)?, root(2, TreeKind::Readout)?, root(3, TreeKind::Trace)?];
        if &ticket(roots.each_ref())? != self.ticket() {
            return Err("QF1 Original Ticket differs from the certified attempt and four roots");
        }
        Ok(())
    }
}

/// The signed subject and original deadline used by the native Court.
#[derive(Clone)]
pub struct Qf1OriginalAdmission {
    pub(crate) public_final: bool,
    pub(crate) class: Hash64,
    pub(crate) original: Hash64,
    pub(crate) block: Hash64,
    pub(crate) deadline: u64,
    pub(crate) panel_intake: Option<CertifiedQf1Original>,
    pub(crate) producer: Option<crate::palw_state_v2::PalwBondKeyV2>,
}

#[derive(Clone)]
pub(crate) struct CertifiedQf1Original {
    pub executor_actor: Hash64,
    pub close: Hash64,
    pub slot: u64,
    pub registration: Hash64,
    pub funding_ref: Hash64,
}

impl Qf1OriginalAdmission {
    /// Bind the selected ruleset at admission. A replay of this receipt uses its original generation.
    pub fn with_acceptance_rules(mut self, params: &crate::config::params::Params) -> Self {
        self.public_final = self.panel_intake.is_some() && params.private_fow1_public_final();
        self
    }

    /// Bind the selected ruleset at admission for a specific DAA score, honoring prospective public fences.
    pub fn with_acceptance_rules_at(mut self, params: &crate::config::params::Params, daa_score: u64) -> Self {
        self.public_final = self.panel_intake.is_some() && params.palw_fow1_public_final_active_at(daa_score);
        self
    }

    pub fn prepare(
        chain: &[u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close_daa: u64,
        block: &Block,
    ) -> Result<Self, &'static str> {
        if parent.tb1_exec_close_receipt(source.reference.close).is_some() {
            return Err("recorded QF1 EXEC close requires its certificate");
        }
        source.reference.check_parent_reservation(parent, block.header.daa_score)?;
        let (_, registration) = authenticate_original(chain, source, close_daa, block)?;
        Ok(Self {
            public_final: false,
            class: registration.class_id,
            original: source.reference.claim,
            block: block.hash(),
            deadline: registration.deadline_exclusive_daa,
            panel_intake: None,
            producer: None,
        })
    }

    /// Authenticate a Court subject from the accepted EXEC close and seed.
    /// The caller supplies the accepted close body and checks ancestry of both
    /// the close and the certificate on the selected chain.
    pub fn prepare_certified(
        chain: &[u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        block: &Block,
    ) -> Result<Self, &'static str> {
        let reference = source.reference;
        let close_receipt = parent.tb1_exec_close_receipt(reference.close).ok_or("missing accepted QF1 EXEC close")?;
        let selected_parent = parent.last_point().ok_or("missing QF1 Original parent state")?.block;
        let (_, panel) = parent
            .tb1_exec_panel_preparation(close_receipt.preparation, selected_parent)
            .ok_or("missing QF1 Original PANEL preparation")?;
        if block.header.blue_score >= panel.round().close_blue_score {
            return Err("QF1 Original arrived at or after PANEL close");
        }
        if parent.qf1_panel_slot_admitted(reference.close, reference.slot) {
            return Err("QF1 PANEL slot already has an Original");
        }
        let (_, registration, funding_ref, _) = authenticate_certified_original(chain, parent, source, close, block)?;
        // Invalid or missing economic consent cannot erase the Court's
        // evidence for an otherwise admissible Original.
        let consent = super::exec_registration::producer_consent_message(chain, &registration.key, reference.slot);
        let producer = super::exec_registration::original_producer(&block.transactions, parent, registration.beneficiary, &consent)
            .ok().flatten();
        Ok(Self {
            public_final: false,
            class: registration.class_id,
            original: source.reference.claim,
            block: block.hash(),
            deadline: registration.deadline_exclusive_daa,
            producer,
            panel_intake: Some(CertifiedQf1Original {
                executor_actor: super::panel_reply_carrier::actor_id(&MLDSA87VerificationKey::new(*registration.owner)),
                close: source.reference.close,
                slot: source.reference.slot,
                registration: Hash64::from_bytes(registration.key),
                funding_ref: Hash64::from_bytes(funding_ref),
            }),
        })
    }
}

/// Apply the frozen target only to an admitted Original on this branch.
/// This identifies a winning Ticket. Successful Final and independent Gate C
/// still govern the issuance of a winning right.
pub fn check_certified_original_target(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    block: &Block,
) -> Result<(), &'static str> {
    let (original, registration, _) = authenticate_admitted_original(chain, parent, source, close, block)?;
    check_original_target(&original, &registration)
}

pub(super) fn authenticate_admitted_original<'a, 'b>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &'a Block,
    block: &'b Block,
) -> Result<(Qf1OriginalCarrier<'b>, ExecRegistration<'a>, &'a [u8]), &'static str> {
    let reference = source.reference;
    let (admitted, deadline) = parent.qf1_original_receipt(reference.claim).ok_or("missing QF1 Original receipt")?;
    if admitted != block.hash()
        || Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|error| error.reason())? != reference
    {
        return Err("QF1 winning Ticket differs from the admitted Original");
    }
    let (original, registration, _, context) = authenticate_certified_original(chain, parent, source, close, block)?;
    if deadline != registration.deadline_exclusive_daa {
        return Err("QF1 winning Ticket differs from the admitted deadline");
    }
    Ok((original, registration, context))
}

pub(super) fn check_original_target(
    original: &Qf1OriginalCarrier<'_>,
    registration: &ExecRegistration<'_>,
) -> Result<(), &'static str> {
    let target = exec_target_threshold(&registration.target).ok_or("invalid private EXEC target")?;
    if !target.admits_ticket_be(original.ticket()) {
        return Err("QF1 Original Ticket misses the frozen EXEC target");
    }
    Ok(())
}

/// Resolve the decoder accepted at EXEC close, including when the current model decision has since changed.
pub(super) fn certified_hex64_descriptor(
    parent: &PalwChainStateV2, close: Hash64, registration: &ExecRegistration<'_>,
) -> Result<Option<Hash64>, &'static str> {
    let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else { return Ok(None) };
    let pinned = parent.tb1_hex64_descriptor(close, accepted);
    if pinned != Some(descriptor) {
        return Err("paid Original descriptor differs from the certified EXEC close");
    }
    Ok(pinned)
}

pub(super) fn authenticate_certified_original<'a, 'b>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &'a Block,
    block: &'b Block,
) -> Result<(Qf1OriginalCarrier<'b>, ExecRegistration<'a>, [u8; 64], &'a [u8]), &'static str> {
    let reference = source.reference;
    let receipt = parent.tb1_exec_close_receipt(reference.close).ok_or("missing accepted QF1 EXEC close")?;
    let certificate = parent.tb1_exec_certificate(reference.close).ok_or("missing accepted QF1 EXEC certificate")?;
    if certificate.freeze_id != receipt.freeze_id || close.hash() != reference.close {
        return Err("QF1 EXEC certificate differs from its close");
    }
    let (context, registration, funding_ref) = ExecCloseCarrier::read_accepted_registration(close, &receipt, reference.slot)
        .map_err(|_| "invalid QF1 EXEC close registration")?;
    let reservation = registration.quote.map_or_else(Hash64::default, |quote| {
        Moe2ExecSlot {
            registration: registration.key,
            slot: reference.slot,
            close: close.hash(),
            close_daa: close.header.daa_score,
            quote,
        }
        .reservation_key()
    });
    let attempt = crate::palw_qf1::attempt(context, &Tb1BeaconSeed::from_retained(certificate.seed))?;
    if source.registration_context().is_some_and(|supplied| supplied != context)
        || reference.reservation != reservation
        || reference.attempt != attempt
    {
        return Err("QF1 Original reference differs from the certified EXEC registration");
    }
    let original = verify_original(chain, reference, close.header.daa_score, block, &registration)?;
    original.check_ticket(attempt, certified_hex64_descriptor(parent, reference.close, &registration)?)?;
    Ok((original, registration, funding_ref, context))
}

pub(crate) fn authenticate_original<'a, 'b>(
    chain: &[u8; 64],
    source: Moe2AwardSource<'a>,
    close_daa: u64,
    block: &'b Block,
) -> Result<(Qf1OriginalCarrier<'b>, ExecRegistration<'a>), &'static str> {
    let reference = source.reference;
    source
        .open_registration(close_daa)
        .map_err(|error| error.reason())?
        .ok_or("QF1 Original requires the reserved EXEC registration context")?;
    let context = source.registration_context().ok_or("missing QF1 registration")?;
    let registration = ExecRegistration::decode(context, registration_key(context)).map_err(|_| "invalid QF1 registration")?;
    if matches!(registration.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. }) {
        return Err("registered HEX64 Original requires a certified EXEC close");
    }
    let original = verify_original(chain, reference, close_daa, block, &registration)?;
    Ok((original, registration))
}

fn verify_original<'a>(
    chain: &[u8; 64],
    reference: Moe2AwardReference,
    close_daa: u64,
    block: &'a Block,
    registration: &ExecRegistration<'_>,
) -> Result<Qf1OriginalCarrier<'a>, &'static str> {
    if !matches!(registration.profile, ExecRegistrationProfile::Qf1Local { .. } | ExecRegistrationProfile::PrivatePaidQf1 { .. } | ExecRegistrationProfile::RegisteredPaidHex64 { .. }) {
        return Err("Original does not name a QF1 registration");
    }
    let original = Qf1OriginalCarrier::from_block(block).map_err(|_| "invalid native QF1 Original")?;
    if !(registration.open_daa..registration.deadline_exclusive_daa).contains(&block.header.daa_score)
        || close_daa > block.header.daa_score
        || signing_id(chain, &registration.key, reference.slot, &reference.attempt, original.body) != reference.claim
        || qf1_marker(block) != Some(reference.claim.as_bytes())
    {
        return Err("QF1 Original differs from its commitment or window");
    }
    let key = MLDSA87VerificationKey::new(*registration.owner);
    let signature = MLDSA87Signature::new(*original.signature);
    ml_dsa_87::verify(&key, reference.claim.as_byte_slice(), b"MISAKA/private/QF1/local-original-signature/v1", &signature)
        .map_err(|_| "invalid native QF1 Original owner signature")?;
    Ok(original)
}

pub(crate) fn qf1_marker(block: &Block) -> Option<[u8; 64]> {
    block
        .transactions
        .first()
        .filter(|tx| tx.is_coinbase())
        .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
        .and_then(palw_coinbase_marker)
}

/// Canonical private Original identifier shared by production and Court.
pub fn signing_id(
    chain: &[u8; 64],
    registration: &[u8; 64],
    slot: u64,
    attempt: &[u8; 32],
    body: &[u8; QF1_ORIGINAL_BODY_BYTES],
) -> Hash64 {
    // The fixed carrier body stores counts then roots. The historical signing
    // input interleaves each count and its corresponding root.
    let mut hash = Sha3_512::new()
        .chain_update(b"MISAKA/private/QF1/local-original/v1")
        .chain_update(chain)
        .chain_update(registration)
        .chain_update(slot.to_be_bytes())
        .chain_update(attempt);
    for (count, root) in body[..32].chunks_exact(8).zip(body[32..288].chunks_exact(64)) {
        hash.update(count);
        hash.update(root);
    }
    hash.update(&body[288..]);
    Hash64::from_bytes(hash.finalize().into())
}
