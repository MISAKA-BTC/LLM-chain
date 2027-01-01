//! Body evidence for an isolated QF1 Original. The reader still authenticates
//! the Original against its EXEC input and the source block's commitment.
use super::{
    exec_close_carrier::ExecCloseCarrier,
    exec_registration::{ExecRegistration, ExecRegistrationProfile, registration_key},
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
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub mod template_packet;
mod owned;
pub mod clock;
mod horizons;
pub use horizons::check_winner_horizons;
use crate::palw_gc2::original::{OriginalAnnex, VerifiedOriginalInput, VerifiedOriginalPacket};

pub const TAG: &[u8; 8] = b"TB1ORG01";
pub const QF1_ORIGINAL_BODY_BYTES: usize = 4 * (8 + 64) + 32;
const SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1OriginalCarrierError {
    Missing,
    Multiple,
    Encoding,
}

pub struct Qf1OriginalCarrier<'a> {
    pub body: &'a [u8; QF1_ORIGINAL_BODY_BYTES],
    pub signature: &'a [u8; SIGNATURE_BYTES],
    pub gc2: Option<OriginalAnnex<'a>>,
}

impl<'a> Qf1OriginalCarrier<'a> {
    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(TAG.len() + QF1_ORIGINAL_BODY_BYTES + SIGNATURE_BYTES + self.gc2.as_ref().map_or(0, OriginalAnnex::encoded_len));
        payload.extend_from_slice(TAG);
        payload.extend_from_slice(self.body);
        payload.extend_from_slice(self.signature);
        if let Some(annex) = &self.gc2 { annex.append_to(&mut payload); }
        payload
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self, Qf1OriginalCarrierError> {
        use Qf1OriginalCarrierError::Encoding;
        let fields = payload.strip_prefix(TAG).ok_or(Encoding)?;
        let (body, rest) = fields.split_first_chunk().ok_or(Encoding)?;
        let (signature, suffix) = rest.split_first_chunk().ok_or(Encoding)?;
        let gc2 = if suffix.is_empty() { None } else { Some(OriginalAnnex::decode(suffix).map_err(|_| Encoding)?) };
        Ok(Self { body, signature, gc2 })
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

    pub(crate) fn counts_and_roots(&self) -> ([u64; 4], [Hash64; 4]) {
        let counts = std::array::from_fn(|i| u64::from_le_bytes(self.body[8 * i..8 * (i + 1)].try_into().unwrap()));
        let roots = std::array::from_fn(|i| Hash64::from_bytes(self.body[32 + 64 * i..32 + 64 * (i + 1)].try_into().unwrap()));
        (counts, roots)
    }

    pub fn ticket(&self) -> &[u8; 32] {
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
    // Taken from the exact owner-signed registration. A quote, a later model
    // decision and the availability of a replay seat cannot change this role.
    profile: ExecRegistrationProfile,
    pub(crate) fast_final: Option<crate::palw_fast_final600::CycleTermsV1>,
    pub(crate) fast_court: Option<crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1>,
    pub(crate) fast_court_consents: Option<[super::fast_court_consent::VerifiedDutyConsentV1;2]>,
    pub(crate) gc2: Option<VerifiedOriginalInput>,
    pub(crate) source_bodies: Option<owned::OwnedSourcesV1>,
    pub(crate) supplier: Option<super::material_supplier::SupplierTerms>,
    pub(crate) supplier_funding: Option<super::material_supplier::SupplierFunding>,
    pub(crate) post_final: Option<super::exec_registration::PostFinalTerms>,
    pub(crate) deferred_award: Option<super::exec_registration::DeferredAwardTerms>,
    pub(crate) split_filing_policy: Option<crate::palw_tb1::winner_capacity::SplitFilingPolicy>,
    pub(crate) signed_local_registration: Option<(super::winner_clock::Policy, Hash64)>,
    pub(crate) local_evidence: Option<(crate::palw_tb1::winner_capacity::LocalEvidencePolicy, Hash64)>,
    pub(crate) service_policy: Option<super::winner_clock::Policy>,
    pub(crate) clocks: Option<super::winner_clock::Deadlines>,
    // Keep the draw contract even when this registration cannot receive Final.
    pub(crate) evaluation_g14: bool,
    pub(crate) public_final: bool,
    pub(crate) class: Hash64,
    pub(crate) original: Hash64,
    pub(crate) block: Hash64,
    pub(crate) deadline: u64,
    pub(crate) panel_intake: Option<CertifiedQf1Original>,
    pub(crate) producer: Option<crate::palw_state_v2::PalwBondKeyV2>,
}

#[derive(Clone, Copy)]
pub(crate) struct CertifiedQf1Original {
    /// Recheck the exact signed slot against the live fold before indexing its winner.
    pub winner_reservation: Option<(Moe2AwardReference, Hash64, Hash64)>,
    pub executor_actor: Hash64,
    pub close: Hash64,
    pub slot: u64,
    pub registration: Hash64,
    pub funding_ref: Hash64,
}

impl Qf1OriginalAdmission {
    /// Read-only discriminator for the native fee-proposal path. The signed
    /// terms remain sealed inside the verified Original admission.
    pub fn has_fast_cycle_contract(&self) -> bool {
        self.fast_final.is_some()
    }

    pub fn supplier_funding_available(&self, params: &crate::config::params::Params, state: &PalwChainStateV2,
        lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>) -> bool {
        self.supplier_funding.is_none_or(|funding|
            self.supplier.is_some_and(|terms| match self.local_evidence {
                Some((local, _)) => funding.covers_registration(params, state, terms, local, lookup),
                None => funding.available(params, state, terms.bond, lookup).is_some(),
            }))
    }

    /// A local inference slot may be registered for other services, but only a
    /// funded winner from a post-cut close may enter the public Original index.
    pub fn with_acceptance_rules_at(mut self, params: &crate::config::params::Params, close_daa: u64, daa_score: u64) -> Option<Self> {
        if let Some(terms) = self.fast_final {
            let profile = params.palw_fast_final600_at(close_daa)?;
            terms.check_profile(&profile, close_daa).ok()?;
            profile.court.check_native_supply(params,close_daa).ok()?;
            self.fast_court=Some(profile.court);
        }
        let active = params.palw_qf1_supplier_attribution.filter(|policy| close_daa >= policy.from_daa);
        if self.service_policy.is_some() && self.supplier_funding.map(|funding| funding.attribution) != active {
            return None;
        }
        if let Some(gc2) = &self.gc2
            && let Some(rules) = params.isolated_maturity_rules_at(gc2.source.open_daa)
            && let Some(award) = self.deferred_award {
            let budget = crate::palw_state_v2::moe3_award::DeferredMaturityBudget {
                max_original_depth: rules.max_original_depth,
                max_custody_bytes: usize::try_from(rules.max_custody_bytes).ok()?,
                max_progress_bytes: usize::try_from(rules.max_progress_bytes).ok()?,
            };
            budget.check_original_contract(award.economic_depth).ok()?;
            if let Some(profile)=params.isolated_gc2_profile_at(gc2.source.open_daa).filter(|p|p.manifest().version==2){
                budget.check_gc2_depth_at(award.economic_depth,profile.manifest().confirmation_depth,
                    profile.manifest().genesis,gc2.source.open_daa).ok()?;
            }
        }
        self.bind_original_policy(params.palw_ticket_qualified_panel_active_at(close_daa), params.palw_fow1_public_final_active_at(daa_score))
    }

    fn bind_original_policy(mut self, winner_only: bool, public_final: bool) -> Option<Self> {
        if winner_only && !self.panel_intake.as_ref().is_some_and(|receipt| receipt.winner_reservation.is_some())
        {
            return None;
        }
        let current_panel = public_final && self.panel_intake.is_some();
        self.evaluation_g14 = current_panel && matches!(self.profile, ExecRegistrationProfile::Qf1Local { .. });
        self.public_final = current_panel && self.profile.paid_input().is_ok();
        self.check_reward_terms().ok()?;
        Some(self)
    }

    /// Only a replay receipt may be created for a local evaluation, even when
    /// the close carried a quote. Recheck before the fold writes any liability.
    pub(crate) fn check_reward_terms(&self) -> Result<(), &'static str> {
        let winner = self.panel_intake.and_then(|intake| intake.winner_reservation);
        if matches!(self.profile, ExecRegistrationProfile::Qf1Local { .. }) {
            if self.public_final || winner.is_some() || self.gc2.is_some() || self.fast_final.is_some()
                || self.supplier.is_some() || self.fast_court.is_some() || self.fast_court_consents.is_some()
                || self.service_policy.is_some() || self.clocks.is_some() || self.local_evidence.is_some()
                || self.signed_local_registration.is_some() || self.split_filing_policy.is_some()
                || self.deferred_award.is_some() || self.post_final.is_some() || self.supplier.is_some() || self.supplier_funding.is_some()
            {
                return Err("local QF1 evaluation cannot enter a paid Original contract");
            }
            return Ok(());
        }
        if self.evaluation_g14 {
            return Err("paid QF1 registration cannot use the evaluation duty");
        }
        let (accepted, descriptor) = self.profile.paid_input()?;
        if let Some((reference, pinned_descriptor, pinned_accepted)) = winner {
            if !matches!(self.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })
                || (pinned_accepted, pinned_descriptor) != (accepted, descriptor)
                || reference.claim != self.original
                || !self.panel_intake.is_some_and(|i| (i.close, i.slot) == (reference.close, reference.slot))
            {
                return Err("winner reservation differs from the Original registration");
            }
        }
        Ok(())
    }

    pub fn prepare(
        chain: &[u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close_daa: u64,
        block: &Block,
    ) -> Result<Self, &'static str> {
        if parent.execution_close_known(source.reference.close).map_err(|_|"invalid accepted EXEC close")? {
            return Err("recorded QF1 EXEC close requires its certificate");
        }
        source.reference.check_parent_reservation(parent, block.header.daa_score)?;
        let (_, registration) = authenticate_original(chain, source, close_daa, block)?;
        if registration.ticket_qualified_panel || registration.fast_final.is_some() {
            return Err("winner-only Original requires the certified EXEC registration");
        }
        Ok(Self {
            fast_final: None, fast_court: None, fast_court_consents: None, gc2: None, source_bodies: None, supplier: None, supplier_funding: None, post_final: None, deferred_award: None, split_filing_policy: None, signed_local_registration: None, local_evidence: None, service_policy: None, clocks: None, evaluation_g14: false, public_final: false,
            profile: registration.profile,
            class: registration.class_id,
            original: source.reference.claim,
            block: block.hash(),
            deadline: registration.deadline_exclusive_daa,
            panel_intake: None,
            producer: None,
        })
    }

    /// Check the selected branch's PANEL cutoff and one-Original-per-slot index.
    /// A miner can use the lowest attainable child score before running inference.
    pub fn check_certified_slot_open(
        parent: &PalwChainStateV2, close: Hash64, slot: u64, candidate_blue: u64,
    ) -> Result<(), &'static str> {
        Self::slot_open(parent, close, slot, candidate_blue, None)
    }

    fn slot_open(
        parent: &PalwChainStateV2, close: Hash64, slot: u64, candidate_blue: u64, edge: Option<clock::Checked>,
    ) -> Result<(), &'static str> {
        if let Some(receipt)=parent.fast_exec_close(close).map_err(|_|"invalid native EXEC close")? {
            let certificate=parent.fast_exec_certificate(close).map_err(|_|"invalid native EXEC certificate")?
                .ok_or("native EXEC certificate is not accepted")?;
            if slot as usize>=receipt.close.rows.len() || candidate_blue<=certificate.accepted.blue_score
                || parent.qf1_panel_slot_admitted(close,slot) {return Err("minimal Original slot is unavailable")}
            return Ok(());
        }
        let close_receipt = parent.tb1_exec_close_receipt(close).ok_or("missing accepted QF1 EXEC close")?;
        let selected_parent = parent.last_point().ok_or("missing QF1 Original parent state")?.block;
        let pair = parent.tb1_prepared_mining_pair(close_receipt.preparation, selected_parent)
            .map_err(|_| "invalid QF1 Original preparation")?.ok_or("missing QF1 Original PANEL preparation")?;
        if parent.tb1_common_prepared_epoch(close_receipt.preparation)
            .map_err(|_| "invalid Original epoch")?.is_some_and(|e| e.has_selected_joint()) {
            edge.ok_or("selected Original requires a verified reservation")?;
        } else if candidate_blue >= pair.panel().close_blue_score {
            return Err("QF1 Original arrived at or after PANEL close");
        }
        if parent.qf1_panel_slot_admitted(close, slot) {
            return Err("QF1 PANEL slot already has an Original");
        }
        Ok(())
    }

    /// Inspect the selected tip itself while its parent is the latest committed state.
    /// Callers authenticate both bodies against their requested block hashes.
    pub fn tip_carries_slot(chain: &[u8; 64], parent: &PalwChainStateV2, close: &Block, slot: u64, tip: &Block) -> bool {
        let Ok(source) = Moe2AwardSource::from_transactions(tip.transactions.iter()) else { return false };
        if (source.reference.close, source.reference.slot) != (close.hash(), slot) { return false; }
        // A tip body is an observation only. Suppress a competing submission
        // until its child commits the actual decision; never manufacture a
        // selected-edge admission from the parent's state alone.
        if let Some(row) = parent.tb1_exec_close_receipt(close.hash())
            && parent.tb1_common_prepared_epoch(row.preparation).is_ok_and(|e| e.is_some_and(|e| e.has_selected_joint())) {
            return authenticate_certified_original_inner(chain, parent, source, close, tip, None).is_ok();
        }
        Self::prepare_certified(chain, parent, source, close, tip).is_ok()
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
        Self::prepare_certified_inner(chain, parent, source, close, block, None, None).map_err(owned::PreparationError::compatibility)
    }

    pub fn prepare_certified_gc2(
        chain: &[u8; 64], parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &Block,
        block: &Block, verified: &VerifiedOriginalInput,
    ) -> Result<Self, &'static str> {
        if verified.original_block() != block.hash() { return Err("GC2 Original input belongs to another block"); }
        Self::prepare_certified_inner(chain, parent, source, close, block, Some(verified), None).map_err(owned::PreparationError::compatibility)
    }

    /// Native validation keeps local capacity refusal distinct from an invalid
    /// Original. Compatibility callers retain their historical string interface.
    pub fn prepare_certified_native_v1(
        chain:&[u8;64], parent:&PalwChainStateV2, source:Moe2AwardSource<'_>, close:&Block, block:&Block,
    )->Result<Self,crate::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>> {
        Self::prepare_certified_inner(chain,parent,source,close,block,None, None).map_err(owned::PreparationError::native)
    }
    pub fn prepare_certified_gc2_native_v1(
        chain:&[u8;64], parent:&PalwChainStateV2, source:Moe2AwardSource<'_>, close:&Block, block:&Block,
        verified:&VerifiedOriginalInput,
    )->Result<Self,crate::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>> {
        if verified.original_block()!=block.hash() {
            return Err(crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode("GC2 Original input belongs to another block"));
        }
        Self::prepare_certified_inner(chain,parent,source,close,block,Some(verified), None).map_err(owned::PreparationError::native)
    }

    fn prepare_certified_inner(
        chain: &[u8; 64], parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &Block,
        block: &Block, verified_gc2: Option<&VerifiedOriginalInput>,
        edge: Option<clock::Checked>,
    ) -> Result<Self, owned::PreparationError> {
        let reference = source.reference;
        Self::slot_open(parent, reference.close, reference.slot, block.header.blue_score, edge)?;
        let (original, registration, funding_ref, _) = authenticate_certified_original_inner(chain, parent, source, close, block, verified_gc2)?;
        if registration.gc2_terms.is_some() != verified_gc2.is_some() {
            return Err("a new GC2 Original requires its sealed full-input admission".into());
        }
        let mut storage_policy = registration.court_policy;
        let winner_reservation = if registration.ticket_qualified_panel {
            let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else {
                return Err("winner-only Original requires a registered HEX64 decoder".into());
            };
            if let Some(verified) = verified_gc2 {
                if !parent.gc2_original_stock_matches(&registration, reference, verified.material_bytes())? {
                    return Err("GC2 material reservation differs from its signed runtime geometry".into());
                }
                storage_policy = verified.storage_policy();
            } else {
                let decoder = winner_material_decoder(close, descriptor, &registration, parent, reference)?;
                storage_policy = decoder.winner_storage_policy(registration.job_tokens, registration.court_policy, registration.local_evidence_policy)?;
                decoder.check_work_counts(registration.job_tokens, registration.max_leaves, original.counts_and_roots().0)?;
            }
            check_winner_funding(reference, parent, block.header.daa_score, &registration, close.header.daa_score)?;
            Some((reference, descriptor, accepted))
        } else { None };
        let consent = super::exec_registration::producer_consent_message(chain, &registration.key, reference.slot);
        let producer = super::exec_registration::original_producer(&block.transactions, parent, registration.beneficiary, &consent);
        let producer = if registration.ticket_qualified_panel {
            Some(producer?.ok_or("winner-only Original requires registered producer consent")?)
        } else {
            // Preserve the historical Court subject even if economic consent was absent.
            producer.ok().flatten()
        };
        let clocks = storage_policy.map(|policy| {
            if super::winner_clock::source_body_size(block)? > policy.source_body_bytes { return None; }
            policy.deadlines(block.header.daa_score, registration.deadline_exclusive_daa, registration.quote?.deadline)
        }).map(|window| window.ok_or("Original too late for signed Court horizons")).transpose()?;
        horizons::check_post_final(registration.post_final, storage_policy, clocks)?;
        let supplier = match (registration.court_policy, clocks) {
            (Some(policy), Some(ends)) => super::material_supplier::consent(parent, &block.transactions, chain, &reference,
                &registration.key, original.body, policy, ends.liability_until)?,
            _ => None,
        };
        if let Some(local) = registration.local_evidence_policy {
            let (terms, Some(funding)) = supplier.ok_or("local Court evidence requires supplier consent")?
                else { return Err("local Court evidence requires funded supplier consent".into()) };
            funding.response_turns(terms, Some(local)).ok_or("supplier fees do not cover the signed local opening quota")?;
            if registration.court_v3.is_some() {
                parent.gc2_court_response_inputs_v3(reference.reservation, funding.inputs)
                    .map_err(|e| owned::PreparationError::from_io(e, "supplier response inputs conflict with the selected GC2 Court plan"))?;
            }
        }
        let fast_court_consents=super::fast_court_consent::original(parent,&block.transactions,registration.fast_final,
            Hash64::from_bytes(registration.key),reference.claim,producer,supplier.map(|(terms,_)|terms))?;
        let source_bodies = clocks.map(|clock| owned::pack_sources(block, close, clock.source_body_bytes)).transpose()?;
        Ok(Self {
            fast_final: registration.fast_final, fast_court: None, fast_court_consents, gc2: verified_gc2.cloned(), source_bodies, supplier: supplier.map(|(terms, _)| terms), supplier_funding: supplier.and_then(|(_, funding)| funding), post_final: registration.post_final, deferred_award: registration.deferred_award, split_filing_policy: registration.split_filing_policy, signed_local_registration: registration.local_evidence_policy.and(registration.court_policy).map(|p| (p, Hash64::from_bytes(registration.key))), local_evidence: registration.local_evidence_policy.map(|policy| (policy, registration.model_root)), service_policy: storage_policy, clocks, evaluation_g14: false, public_final: false,
            profile: registration.profile,
            class: registration.class_id,
            original: source.reference.claim,
            block: block.hash(),
            deadline: registration.deadline_exclusive_daa,
            producer,
            panel_intake: Some(CertifiedQf1Original {
                winner_reservation,
                executor_actor: super::panel_reply_carrier::actor_id(&MLDSA87VerificationKey::new(*registration.owner)),
                close: source.reference.close,
                slot: source.reference.slot,
                registration: Hash64::from_bytes(registration.key),
                funding_ref: Hash64::from_bytes(funding_ref),
            }),
        })
    }
}

/// Resolve the signed decoder and verify its full-length work material accounting
/// before mining or transferring this slot to a winning Claim.
pub fn winner_material_decoder(
    close: &Block, descriptor: Hash64, registration: &ExecRegistration<'_>,
    parent: &PalwChainStateV2, reference: Moe2AwardReference,
) -> Result<crate::palw_qf1::decoder_spec::RegisteredDecoder, &'static str> {
    let (decoder, _) = crate::palw_qf1::hex64_input::certified_decoder(close, descriptor, registration)?;
    let expected = decoder.winner_reserved_bytes(registration.job_tokens, registration.court_policy, registration.local_evidence_policy, registration.split_filing_policy)?;
    if parent.winner_work_material_bytes(reference.reservation) != Some(expected) {
        return Err("winner material reservation differs from certified decoder geometry");
    }
    Ok(decoder)
}

/// Eligibility for a new funded winner, evaluated before inference and again
/// on the live fold before transferring the reserved Court capacity.
pub fn check_winner_intake_authority(
    state: &PalwChainStateV2,
    params: &crate::palw_state_v2::PalwStateParamsV2,
    cut: Option<u64>,
    daa: u64,
    registration: (Hash64, Hash64, Hash64),
    producer: crate::palw_state_v2::PalwBondKeyV2,
) -> Result<(), &'static str> {
    let (class, accepted, descriptor) = registration;
    if !state.model_mining_authorized_at_cut(class, daa, cut)
        || crate::palw_model_pause_v1::blocks_new_effect(state, params, class, daa)
        || !state.effective_paid_model_is(class, accepted, descriptor, daa, cut)
    {
        return Err("winner lacks effective mining authorization for its signed model decision");
    }
    if !state.bond(&producer).is_some_and(|bond|
        crate::palw_state_v2::palw_bond_may_take_work_v2(bond, params.min_collateral_sompi()))
    {
        return Err("winner producer bond cannot take new work");
    }
    Ok(())
}

/// Match the original funding obligation before mining or admitting a v2 winner.
pub fn check_winner_funding(
    reference: Moe2AwardReference, state: &PalwChainStateV2, daa: u64, registration: &ExecRegistration<'_>, close_daa: u64,
) -> Result<(), &'static str> {
    let funds = reference.parent_reservation(state, daa)?;
    let quote = registration.quote.ok_or("winner registration requires a signed funding quote")?;
    if registration.fast_final.is_some() {
        if !state.fast_court_owns_reservation(reference.reservation).map_err(|_|"invalid native Court booking")? {
            return Err("minimal Original lacks its exact unconsumed Court booking");
        }
    } else { state.check_unassigned_winner_slot(quote.deadline, reference.reservation)?; }
    let bound=Moe2ExecSlot{registration:registration.key,slot:reference.slot,close:reference.close,close_daa,quote};
    if funds.bond != quote.funding_bond || funds.model.map(|row| row.0) != Some(registration.class_id)
        || funds.reserved.reward_sompi != quote.limits.max_reward
        || !bound.matches_budget_origin(funds.origin).map_err(|_|"invalid EXEC budget origin")?
        || !bound.matches_budget_acceptance(funds).map_err(|_|"invalid EXEC budget acceptance")?
        || funds.origin.moe2_exec_expiry() != quote.deadline.checked_add(1)
    {
        return Err("winner reservation differs from the signed EXEC quote");
    }
    Ok(())
}

/// Apply the frozen target only to an admitted Original on this branch.
/// The numeric win is one award condition. G14 approval, Court completion and
/// the remaining award checks are evaluated separately for current registrations.
pub fn check_certified_original_target(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &Block,
    block: &Block,
) -> Result<(), &'static str> {
    let (original, registration, _) = authenticate_admitted_original(chain, parent, source, close, block)?;
    registration.profile.paid_input()?;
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
    if !registration.ticket_qualifies(original.ticket())? {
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

pub fn authenticate_certified_original<'a, 'b>(
    chain: &[u8; 64],
    parent: &PalwChainStateV2,
    source: Moe2AwardSource<'_>,
    close: &'a Block,
    block: &'b Block,
) -> Result<(Qf1OriginalCarrier<'b>, ExecRegistration<'a>, [u8; 64], &'a [u8]), &'static str> {
    authenticate_certified_original_inner(chain, parent, source, close, block, None)
}

fn authenticate_certified_original_inner<'a, 'b>(
    chain: &[u8; 64], parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &'a Block,
    block: &'b Block, verified_gc2: Option<&VerifiedOriginalInput>,
) -> Result<(Qf1OriginalCarrier<'b>, ExecRegistration<'a>, [u8; 64], &'a [u8]), &'static str> {
    let reference = source.reference;
    let (context, registration, funding_ref) = certified_registration_inner(parent, source, close, verified_gc2)?;
    let original = read_committed_original(chain, reference, close.header.daa_score, block, &registration)?;
    check_signed_result(parent, reference, &original, &registration)?;
    if registration.gc2_terms.is_some() {
        if let Some(verified) = verified_gc2 {
            if verified.source.funding_ref != Hash64::from_bytes(funding_ref) || verified.original_block() != block.hash() {
                return Err("GC2 Original source differs from its accepted funding or block");
            }
            verified.check_carrier(&original)?;
        } else {
            let source = parent.gc2_original_source(reference.claim).map_err(|_| "inconsistent GC2 Original source")?
                .ok_or("a first GC2 Original requires authenticated runtime input")?;
            if source.funding_ref != Hash64::from_bytes(funding_ref) || source.original_block != block.hash() {
                return Err("GC2 Original differs from its immutable source");
            }
            source.check_carrier(&original)?;
        }
    } else if verified_gc2.is_some() {
        return Err("legacy Original cannot be promoted by a GC2 input");
    }
    Ok((original, registration, funding_ref, context))
}

fn certified_registration<'a>(
    parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &'a Block,
) -> Result<(&'a [u8], ExecRegistration<'a>, [u8; 64]), &'static str> {
    certified_registration_inner(parent, source, close, None)
}

fn certified_registration_fields<'a>(
    parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &'a Block,
) -> Result<(&'a [u8], ExecRegistration<'a>, [u8; 64]), &'static str> {
    let reference = source.reference;
    if close.hash()!=reference.close
        || parent.execution_certificate_block(reference.close).map_err(|_|"invalid EXEC certificate")?.is_none() {
        return Err("Original lacks the actual selected EXEC certificate");
    }
    let (context, registration, funding_ref) = parent.execution_registration(close,reference.slot)
        .map_err(|_|"invalid selected EXEC close registration")?;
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
    if source.registration_context().is_some_and(|supplied| supplied != context) || reference.reservation != reservation {
        return Err("QF1 Original reference differs from the certified EXEC registration");
    }
    Ok((context, registration, funding_ref))
}

fn certified_registration_inner<'a>(
    parent: &PalwChainStateV2, source: Moe2AwardSource<'_>, close: &'a Block, verified_gc2: Option<&VerifiedOriginalInput>,
) -> Result<(&'a [u8], ExecRegistration<'a>, [u8; 64]), &'static str> {
    let reference = source.reference;
    let (context, registration, funding_ref) = certified_registration_fields(parent, source, close)?;
    if registration.gc2_terms.is_some() {
        if let Some(verified) = verified_gc2 {
            verified.check_registration(&registration, reference)?;
        } else {
            parent.gc2_original_source(reference.claim).map_err(|_| "inconsistent GC2 Original source")?
                .ok_or("a first GC2 Original requires authenticated runtime input")?
                .check_registration(&registration, reference)?;
        }
    } else {
        if verified_gc2.is_some() { return Err("legacy registration cannot use a GC2 input"); }
        let certificate = parent.tb1_exec_certificate(reference.close).ok_or("missing accepted QF1 EXEC certificate")?;
        let attempt = crate::palw_qf1::attempt(context, &Tb1BeaconSeed::from_retained(certificate.seed))?;
        if reference.attempt != attempt { return Err("QF1 Original attempt differs from the certified EXEC registration"); }
    }
    Ok((context, registration, funding_ref))
}

fn check_signed_result(
    parent: &PalwChainStateV2, reference: Moe2AwardReference, original: &Qf1OriginalCarrier<'_>,
    registration: &ExecRegistration<'_>,
) -> Result<(), &'static str> {
    if registration.ticket_qualified_panel {
        check_original_target(original, registration)?;
    }
    original.check_ticket(reference.attempt, certified_hex64_descriptor(parent, reference.close, registration)?)?;
    verify_original_owner(original, reference, registration)
}

/// Read the claim and its signed expiry for an operator-local block template.
/// Branch membership, funding and admission are checked by the native template builder.
pub fn winner_packet_terms(chain: &[u8; 64], txs: &[crate::tx::Transaction]) -> Result<(Hash64, u64), &'static str> {
    if !(3..=4).contains(&txs.len()) || txs.iter().any(|tx| tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE) {
        return Err("winner packet requires Original, job reference, producer consent and optional funded supplier");
    }
    let source = Moe2AwardSource::from_transactions(&txs[1..2]).map_err(|e| e.reason())?;
    let context = source.registration_context().ok_or("missing signed EXEC context")?;
    let registration = ExecRegistration::decode(context, registration_key(context)).map_err(|_| "invalid EXEC registration")?;
    let fast=registration.fast_final.is_some();
    if !winner_consent_shape(&txs[2].payload,super::fast_court_consent::DutyRoleV1::Miner,fast)
        ||txs.get(3).is_some_and(|tx|!winner_consent_shape(&tx.payload,super::fast_court_consent::DutyRoleV1::Supplier,fast)) {
        return Err("winner consent codec differs from the original signed contract and role");
    }
    let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile else {
        return Err("winner packet requires a registered HEX64 descriptor");
    };
    let original = Qf1OriginalCarrier::decode(&txs[0].payload).map_err(|_| "malformed signed Original")?;
    let reference = source.reference;
    if !registration.ticket_qualified_panel
        || signing_id(chain, &registration.key, reference.slot, &reference.attempt, original.body) != reference.claim {
        return Err("winner packet differs from its registered claim");
    }
    original.check_ticket(reference.attempt, Some(descriptor))?;
    check_original_target(&original, &registration)?;
    verify_original_owner(&original, reference, &registration)?;
    Ok((reference.claim, registration.deadline_exclusive_daa))
}

// This is only the operator-local packet shape. The ordinary native
// Original path still verifies both nested consent and new owner signatures.
fn winner_consent_shape(payload:&[u8],role:super::fast_court_consent::DutyRoleV1,fast:bool)->bool {
    use super::fast_court_consent::{self,DutyRoleV1};
    let expected=match role {
        DutyRoleV1::Miner=>super::exec_registration::PRODUCER_TAG,
        DutyRoleV1::Supplier=>super::material_supplier::FUNDED_TAG,
        DutyRoleV1::Panel=>return false,
    };
    if fast {
        fast_court_consent::role(payload)==Some(role)
            &&fast_court_consent::legacy_payload(payload).is_ok_and(|legacy|legacy.starts_with(expected))
    }else{payload.starts_with(expected)}
}

/// Review a signed mining group against a selected branch before paying to relay it.
/// The coinbase marker and actual inclusion scores are checked when a block is admitted.
pub fn check_original_submission(
    params: &crate::config::params::Params, parent: &PalwChainStateV2, close: &Block,
    txs: &[crate::tx::Transaction], blue: u64, daa: u64,
) -> Result<Option<(super::material_supplier::SupplierTerms, super::material_supplier::SupplierFunding, super::winner_capacity::LocalEvidencePolicy)>, &'static str> {
    check_original_submission_with_packet(params, parent, close, txs, blue, daa, None, None)
}

pub fn check_original_submission_gc2(
    params: &crate::config::params::Params, parent: &PalwChainStateV2, close: &Block,
    txs: &[crate::tx::Transaction], blue: u64, daa: u64, packet: &VerifiedOriginalPacket,
) -> Result<Option<(super::material_supplier::SupplierTerms, super::material_supplier::SupplierFunding, super::winner_capacity::LocalEvidencePolicy)>, &'static str> {
    check_original_submission_with_packet(params, parent, close, txs, blue, daa, Some(packet), None)
}

fn check_original_submission_with_packet(
    params: &crate::config::params::Params, parent: &PalwChainStateV2, close: &Block,
    txs: &[crate::tx::Transaction], blue: u64, daa: u64, packet: Option<&VerifiedOriginalPacket>, edge: Option<clock::Checked>,
) -> Result<Option<(super::material_supplier::SupplierTerms, super::material_supplier::SupplierFunding, super::winner_capacity::LocalEvidencePolicy)>, &'static str> {
    let source = Moe2AwardSource::from_transactions(txs).map_err(|e| e.reason())?;
    let reference = source.reference;
    let (_, registration, _) = if let Some(packet) = packet {
        let fields = certified_registration_fields(parent, source, close)?;
        packet.check_registration(&fields.1, reference)?;
        if packet.funding_ref() != Hash64::from_bytes(fields.2) { return Err("GC2 packet funding reference differs"); }
        fields
    } else { certified_registration(parent, source, close)? };
    if params.palw_ticket_qualified_panel_active_at(close.header.daa_score) && !registration.ticket_qualified_panel {
        return Err("post-cut Original requires a winner-qualified registration");
    }
    let mut originals = txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
    let original = Qf1OriginalCarrier::decode(&originals.next().ok_or("missing signed Original")?.payload)
        .map_err(|_| "malformed signed Original")?;
    if originals.next().is_some() { return Err("multiple signed Originals"); }
    let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
    if signing_id(&chain, &registration.key, reference.slot, &reference.attempt, original.body) != reference.claim
        || !(registration.open_daa..registration.deadline_exclusive_daa).contains(&daa) {
        return Err("signed Original differs from its claim or intake window");
    }
    Qf1OriginalAdmission::slot_open(parent, reference.close, reference.slot, blue, edge)?;
    let mut funded_local = None;
    let mut supplier_owner = None;
    let mut producer_owner = None;
    let clocks = check_winner_horizons(&registration, daa)?;
    if let (Some(policy), Some(clocks)) = (registration.court_policy, clocks) {
        let supplier = super::material_supplier::consent(parent, txs, &chain, &reference, &registration.key,
            original.body, policy, clocks.liability_until)?;
        supplier_owner = supplier.map(|(terms, _)| terms);
        if let Some(local) = registration.local_evidence_policy {
            let (terms, Some(funding)) = supplier.ok_or("missing local material supplier")?
                else { return Err("missing signed response funding") };
            funding.response_turns(terms, Some(local)).ok_or("supplier fees do not cover the signed local opening quota")?;
            if txs.iter().flat_map(|tx| &tx.inputs).any(|input| funding.inputs.contains(&input.previous_outpoint)) {
                return Err("Original spends a reserved response input");
            }
            if registration.court_v3.is_some() {
                parent.gc2_court_response_inputs_v3(reference.reservation, funding.inputs)
                    .map_err(|_| "supplier response inputs conflict with the selected GC2 Court plan")?;
            }
            funded_local = Some((terms, funding, local));
        }
        let attribution = params.palw_qf1_supplier_attribution.filter(|policy| close.header.daa_score >= policy.from_daa);
        if supplier.and_then(|(_, funding)| funding).map(|f| f.attribution) != attribution {
            return Err("supplier funding differs from active Court attribution policy");
        }
    }
    check_signed_result(parent, reference, &original, &registration)?;
    if let Some(packet) = packet { packet.check_carrier(&original)?; }
    if registration.ticket_qualified_panel {
        let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = registration.profile else {
            return Err("winner requires a registered HEX64 decoder");
        };
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("winner requires native state rules");
        };
        if let Some(packet) = packet {
            if !parent.gc2_original_stock_matches(&registration, reference, packet.material_bytes())? {
                return Err("GC2 material reservation differs from authenticated runtime geometry");
            }
        } else {
            let decoder = winner_material_decoder(close, descriptor, &registration, parent, reference)?;
            decoder.check_work_counts(registration.job_tokens, registration.max_leaves, original.counts_and_roots().0)?;
        }
        check_winner_funding(reference, parent, daa, &registration, close.header.daa_score)?;
        let message = super::exec_registration::producer_consent_message(&chain, &registration.key, reference.slot);
        let producer = super::exec_registration::original_producer(txs, parent, registration.beneficiary, &message)?
            .ok_or("winner requires registered producer consent")?;
        check_winner_intake_authority(parent, &bundle.state, params.palw_current_protocol_cut(), daa,
            (registration.class_id, accepted, descriptor), producer)?;
        producer_owner = Some(producer);
    } else {
        reference.check_parent_reservation(parent, daa)?;
    }
    // Match the candidate's owner verification before offering a local
    // packet. Nested legacy consent alone cannot authorize a fast duty.
    super::fast_court_consent::original(parent, txs, registration.fast_final,
        Hash64::from_bytes(registration.key), reference.claim, producer_owner, supplier_owner)?;
    Ok(funded_local)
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
    let original = read_committed_original(chain, reference, close_daa, block, &registration)?;
    verify_original_owner(&original, reference, &registration)?;
    Ok((original, registration))
}

fn read_committed_original<'a>(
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
    Ok(original)
}

fn verify_original_owner(
    original: &Qf1OriginalCarrier<'_>, reference: Moe2AwardReference, registration: &ExecRegistration<'_>,
) -> Result<(), &'static str> {
    let key = MLDSA87VerificationKey::new(*registration.owner);
    let signature = MLDSA87Signature::new(*original.signature);
    misaka_pq_auth::ml87::verify_portable(&key, reference.claim.as_byte_slice(), b"MISAKA/private/QF1/local-original-signature/v1", &signature)
        .map_err(|_| "invalid native QF1 Original owner signature")?;
    match (registration.gc2_terms, &original.gc2) {
        (None, None) => Ok(()),
        (Some(_), Some(annex)) => annex.check_owner(registration, reference, original),
        _ => Err("GC2 Original annex presence differs from its signed registration version"),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winner_packet_shape_binds_original_consent_version_and_role() {
        use super::super::fast_court_consent::DutyRoleV1;
        fn wrapper(tag: &[u8; 8], nested: &[u8]) -> Vec<u8> {
            let mut bytes = tag.to_vec();
            bytes.extend((nested.len() as u32).to_le_bytes());
            bytes.extend(nested);
            bytes
        }
        // Packet shape is not a signature receipt. The complete body and both
        // original/new owner signatures are checked by native Original intake.
        let producer = super::super::exec_registration::PRODUCER_TAG;
        let supplier = super::super::material_supplier::FUNDED_TAG;
        let miner = wrapper(b"FCMSMIN1", producer);
        let supply = wrapper(b"FCMSSUP1", supplier);
        assert!(winner_consent_shape(producer, DutyRoleV1::Miner, false));
        assert!(winner_consent_shape(supplier, DutyRoleV1::Supplier, false));
        assert!(winner_consent_shape(&miner, DutyRoleV1::Miner, true));
        assert!(winner_consent_shape(&supply, DutyRoleV1::Supplier, true));
        assert!(!winner_consent_shape(producer, DutyRoleV1::Miner, true));
        assert!(!winner_consent_shape(&miner, DutyRoleV1::Miner, false));
        assert!(!winner_consent_shape(&supply, DutyRoleV1::Miner, true));
        assert!(!winner_consent_shape(&miner, DutyRoleV1::Supplier, true));
        assert!(!winner_consent_shape(&wrapper(b"FCMSMIN1", supplier), DutyRoleV1::Miner, true));
        assert!(!winner_consent_shape(b"FCMSMIN1", DutyRoleV1::Miner, true));
        assert!(!winner_consent_shape(&miner[..miner.len() - 1], DutyRoleV1::Miner, true));
        let mut oversized = b"FCMSMIN1".to_vec();
        oversized.extend(u32::MAX.to_le_bytes());
        assert!(!winner_consent_shape(&oversized, DutyRoleV1::Miner, true));
        assert!(!winner_consent_shape(&wrapper(b"FCMSPAN1", b"G14LOT01"), DutyRoleV1::Panel, true));
    }

    fn original_fixture() -> (Qf1OriginalAdmission, CertifiedQf1Original, Moe2AwardReference) {
        let id = Hash64::from_u64_word;
        let admission = Qf1OriginalAdmission {
            profile: ExecRegistrationProfile::RegisteredPaidHex64 { accepted: id(10), descriptor: id(9), source: id(11) },
            fast_final: None, fast_court: None, fast_court_consents: None, gc2: None, source_bodies: None, supplier: None, supplier_funding: None, post_final: None, deferred_award: None, split_filing_policy: None, signed_local_registration: None, local_evidence: None, service_policy: None, clocks: None,
            evaluation_g14: false, public_final: false, class: id(1), original: id(2), block: id(3),
            deadline: 50, panel_intake: None, producer: None,
        };
        let intake = CertifiedQf1Original {
            winner_reservation: None, executor_actor: id(4), close: id(5), slot: 0,
            registration: id(6), funding_ref: id(7),
        };
        let reference = Moe2AwardReference { claim: id(2), attempt: [1; 32], close: id(5), slot: 0, reservation: id(8) };
        (admission, intake, reference)
    }

    #[test]
    fn public_original_policy_requires_a_checked_winner_reservation_after_the_cut() {
        let id = Hash64::from_u64_word;
        let (mut admission, mut intake, reference) = original_fixture();
        assert!(admission.clone().bind_original_policy(true, true).is_none());
        assert!(!admission.clone().bind_original_policy(false, true).unwrap().public_final);
        admission.panel_intake = Some(intake);
        assert!(admission.clone().bind_original_policy(true, true).is_none());
        assert!(admission.clone().bind_original_policy(false, true).unwrap().public_final);
        intake.winner_reservation = Some((reference, id(9), id(10)));
        admission.panel_intake = Some(intake);
        assert!(admission.clone().bind_original_policy(true, true).unwrap().public_final);
        admission.profile = ExecRegistrationProfile::RegisteredPaidHex64 { accepted: id(12), descriptor: id(9), source: id(11) };
        assert!(admission.clone().bind_original_policy(true, true).is_none());
        admission.profile = ExecRegistrationProfile::PrivatePaidQf1 { accepted: id(10), descriptor: id(9), source: id(11) };
        assert!(admission.clone().bind_original_policy(true, true).is_none());
        intake.winner_reservation = None;
        admission.panel_intake = Some(intake);
        assert!(admission.bind_original_policy(false, true).unwrap().public_final);
    }

    #[test]
    fn local_replay_does_not_acquire_public_winner_terms() {
        let id = Hash64::from_u64_word;
        let (mut admission, mut intake, reference) = original_fixture();
        admission.panel_intake = Some(intake);
        admission.profile = ExecRegistrationProfile::Qf1Local { descriptor: id(9), source: id(11) };
        let mut replay = admission.clone().bind_original_policy(false, true).unwrap();
        assert!(!replay.public_final);
        assert!(replay.evaluation_g14);
        assert!(!admission.clone().bind_original_policy(false, false).unwrap().evaluation_g14);
        assert!(replay.panel_intake.is_some());
        replay.public_final = true;
        assert!(replay.check_reward_terms().is_err());
        intake.winner_reservation = Some((reference, id(9), id(10)));
        admission.panel_intake = Some(intake);
        assert!(admission.clone().bind_original_policy(true, true).is_none());
        intake.winner_reservation = None;
        admission.panel_intake = Some(intake);
        admission.profile = ExecRegistrationProfile::Qf1BallotIntent { accepted: id(10), descriptor: id(9), source: id(11) };
        assert!(admission.clone().bind_original_policy(false, true).is_none());
        admission.profile = ExecRegistrationProfile::TirByte3;
        assert!(admission.bind_original_policy(false, false).is_none());
    }

    #[test]
    fn hex64_original_binds_every_root_and_the_registered_execution() {
        let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
        for (i, count) in [2u64, 1, 1, 3].into_iter().enumerate() {
            body[i * 8..(i + 1) * 8].copy_from_slice(&count.to_le_bytes());
            body[32 + i * 64..32 + (i + 1) * 64].fill(1 + i as u8);
        }
        // Independent keyed BLAKE2b vector over the canonical interleaved counts and roots.
        faster_hex::hex_decode(b"d15ed294d3284ccba2dafe1b1ccc42305ff6b5b195962a209db38d7d2d0947c6", &mut body[288..]).unwrap();
        let verify = |body: &[u8; QF1_ORIGINAL_BODY_BYTES], attempt: u8, descriptor: u8| {
            Qf1OriginalCarrier { body, signature: &[0; SIGNATURE_BYTES], gc2: None }
                .check_ticket([attempt; 32], Some(Hash64::from_bytes([descriptor; 64])))
        };
        assert!(verify(&body, 9, 8).is_ok());
        assert!(verify(&body, 1, 8).is_err());
        assert!(verify(&body, 9, 1).is_err());
        for offset in [0, 32, 96, 160, 224, 288] {
            let mut altered = body;
            altered[offset] ^= 1;
            assert!(verify(&altered, 9, 8).is_err());
        }
    }
}
