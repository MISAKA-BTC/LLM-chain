//! Private RFC-0059/0062 and RFC-0066 input stage. The close block commits to the entire
//! supplied registration batch. This reader does not admit funded mining work.
use super::{
    AnchorState, anchor_state, invalid,
    publication::{NativePublicationGate, PublicationLimits, PublishedRelease},
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    header::Header,
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        exec_registration::{
            ExecRegistration, MOE2_QUOTE_DOMAIN, QF1_LOCAL_CONTEXT_DOMAIN, SignedExecRegistration, TIR_CONTEXT_DOMAIN, input_set_root,
            registration_key as reg_key,
        },
        freeze::{Tb1MiningClosure, Tb1MiningPurpose},
        qualification::Tb1Qualification,
    },
};
#[cfg(feature = "private-tb1-tir")]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_256, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Arc,
};

pub mod material_request;
#[cfg(unix)]
pub mod opening_journal;
#[cfg(unix)]
pub mod registered_audit;

fn check_audit_view(native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}
/// Typed reasons retained by the history readers' I/O-compatible APIs.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Tb1HistoryError {
    #[error("selected view changed during PANEL history read ({parent})")]
    ViewChanged { parent: Hash64 },
    #[error("{component} history scan limit {limit} reached at {cursor}")]
    ScanBudgetExceeded { component: &'static str, parent: Hash64, cursor: Hash64, limit: usize },
    #[error("PANEL deadline {deadline} has not been reached at {daa}")]
    WindowNotOpen { daa: u64, deadline: u64 },
    #[error("unresolved timely PANEL commitment at {block}")]
    UnresolvedCommitment { block: Hash64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tb1HistoryAction {
    ReadNewView,
    InspectScanBudget,
    WaitForWindow,
    ObtainCommitmentOpening,
}

impl Tb1HistoryError {
    pub fn action(&self) -> Tb1HistoryAction {
        match self {
            Self::ViewChanged { .. } => Tb1HistoryAction::ReadNewView,
            Self::ScanBudgetExceeded { .. } => Tb1HistoryAction::InspectScanBudget,
            Self::WindowNotOpen { .. } => Tb1HistoryAction::WaitForWindow,
            Self::UnresolvedCommitment { .. } => Tb1HistoryAction::ObtainCommitmentOpening,
        }
    }
}

impl From<Tb1HistoryError> for io::Error {
    fn from(error: Tb1HistoryError) -> Self {
        Self::new(io::ErrorKind::WouldBlock, error)
    }
}

struct HistoryScanBudget {
    component: &'static str,
    parent: Hash64,
    limit: usize,
    remaining: usize,
}

impl HistoryScanBudget {
    fn new(component: &'static str, parent: Hash64, limit: usize) -> Self {
        Self { component, parent, limit, remaining: limit }
    }

    fn visit(&mut self, cursor: Hash64) -> Result<(), Tb1HistoryError> {
        self.remaining = self.remaining.checked_sub(1).ok_or(Tb1HistoryError::ScanBudgetExceeded {
            component: self.component,
            parent: self.parent,
            cursor,
            limit: self.limit,
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod history_budget_tests {
    use super::*;

    #[test]
    fn scan_exhaustion_preserves_the_next_cursor_without_retrying_the_same_budget() {
        let parent = Hash64::from_u64_word(3);
        let next = Hash64::from_u64_word(2);
        let mut budget = HistoryScanBudget::new("qf1_terminal", parent, 1);
        budget.visit(parent).unwrap();
        let error = budget.visit(next).unwrap_err();
        assert_eq!(error, Tb1HistoryError::ScanBudgetExceeded { component: "qf1_terminal", parent, cursor: next, limit: 1 });
        assert_eq!(error.action(), Tb1HistoryAction::InspectScanBudget);
        assert_eq!(io::Error::from(error).kind(), io::ErrorKind::WouldBlock);
    }
}

pub mod moe2;
use kaspa_consensus_core::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote;
pub use kaspa_consensus_core::palw_tb1::qualification::QualifiedExecPanel;

pub use kaspa_consensus_core::palw_tb1::exec_registration::REGISTRATION_DOMAIN;

/// The legacy input uses BOS=0, POW=1, SEP=2 and ByteToken[b]=3+b. QF1 uses
/// its separately registered HEX64 frame. Both bind the model, class and tokenizer.
pub struct ExecInputTerms<'a> {
    pub qf1: Option<super::qf1::Qf1Use<'a>>,
    pub registration_anchor: Hash64,
    pub candidate_set: [u8; 64],
    pub beneficiary: [u8; 64],
    pub model_root: Hash64,
    pub class_id: Hash64,
    pub tokenizer: Hash64,
    pub job_tokens: &'a [u32],
    pub vocab: u32,
    pub max_positions: u32,
    pub decode_tokens: u32,
    pub max_leaves: u64,
    pub nonce: [u8; 32],
    /// Digests of the generation/checker/material policy, difficulty snapshot
    /// and accounting/purpose/transition contract in the enclosing private profile.
    pub policy: [u8; 64],
    pub difficulty: [u8; 64],
    pub target: [u8; 33],
    pub accounting: [u8; 64],
    /// Optional private quote fixed before EXEC. No reward entitlement.
    pub moe2_quote: Option<Moe2PreDrawQuote>,
    pub open_daa: u64,
    pub deadline_exclusive_daa: u64,
}

impl ExecInputTerms<'_> {
    fn threshold(&self) -> io::Result<kaspa_consensus_core::palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1> {
        kaspa_consensus_core::palw_tb1::exec_registration::exec_target_threshold(&self.target)
            .ok_or_else(|| invalid("invalid private EXEC target"))
    }

    /// Explicit new GC2 contract. The legacy inner codec/descriptor remains
    /// byte-identical; the outer wrapper authenticates new runtime semantics.
    #[allow(clippy::too_many_arguments)]
    pub fn gc2_registration_preimage(
        &self,
        profile: kaspa_consensus_core::palw_gc2::profile::Gc2Profile,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        owner: &MLDSA87VerificationKey,
        max_tokens: usize,
        class: &kaspa_consensus_core::palw_tir_class_v1::PalwTirClassV1,
        base: &[u8],
    ) -> io::Result<Vec<u8>> {
        let Some(super::qf1::Qf1Use::RegisteredHex64 { decoder, frame, ticket_qualified_panel: true, court_policy: Some(_), .. }) =
            self.qf1
        else {
            return Err(invalid("GC2 registration requires a funded registered winner contract"));
        };
        if decoder.frame_tokens != kaspa_consensus_core::palw_gc2::runtime::SEED_TOKENS {
            return Err(invalid("GC2 registration must use the explicit full64 input geometry"));
        }
        let inner = self.registration_preimage(preparation, rounds, owner, max_tokens)?;
        let terms = kaspa_consensus_core::palw_gc2::runtime::derive_terms(profile, &inner, class, base, frame)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("GC2 registration runtime differs: {e:?}")))?;
        kaspa_consensus_core::palw_gc2::registration::wrap(&inner, terms)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("GC2 registration wrapper: {e:?}")))
    }

    /// Canonical owner-signed preimage committed by the EXEC registration key.
    pub fn registration_preimage(
        &self,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        owner: &MLDSA87VerificationKey,
        max_tokens: usize,
    ) -> io::Result<Vec<u8>> {
        let n = u32::try_from(self.job_tokens.len()).map_err(|_| invalid("TB1 job too long"))?;
        use super::qf1::Qf1Use;
        if matches!(self.qf1, Some(Qf1Use::RegisteredHex64 { local_evidence_policy: Some(_), court_policy: None, .. })) {
            return Err(invalid("local evidence requires a signed Court clock"));
        }
        if matches!(self.qf1, Some(Qf1Use::RegisteredHex64 { split_filing_policy: Some(_), local_evidence_policy: None, .. })) {
            return Err(invalid("independent split filing requires a signed local evidence contract"));
        }
        if let Some(Qf1Use::RegisteredHex64 { post_final: Some(terms), court_policy, split_filing_policy, .. }) = self.qf1 {
            let clock = court_policy.ok_or_else(|| invalid("missing post-Final Court clock"))?;
            let quote = self.moe2_quote.ok_or_else(|| invalid("missing post-Final quote"))?;
            if split_filing_policy.is_none() || !terms.fits(self.open_daa, self.deadline_exclusive_daa, quote.deadline, clock) {
                return Err(invalid("unfunded post-Final duties or missing split filing rights"));
            }
        }
        let frame = match self.qf1 {
            Some(Qf1Use::RegisteredHex64 { .. }) => None,
            Some(super::qf1::Qf1Use::PrivateBallotIntent { prompt, .. }) => Some(prompt),
            mode => mode.map(|requested| requested.admitted()).transpose()?,
        };
        let input_len = if let Some(Qf1Use::RegisteredHex64 { decoder, frame, ticket_qualified_panel, .. }) = self.qf1 {
            if self.class_id != decoder.class_id
                || self.model_root.as_bytes() != decoder.spec.inventory_root
                || self.tokenizer.as_bytes() != decoder.spec.tokenizer_id
                || self.moe2_quote.is_none()
                || self.max_leaves < decoder.required_trace_capacity(n, ticket_qualified_panel)
                || !decoder.matches_frame(frame)
                || !decoder.accepts_exec(self.vocab, self.max_positions, n, self.decode_tokens)
            {
                return Err(invalid("paid HEX64 registration differs from the registered decoder or funded terms"));
            }
            decoder.frame_tokens.checked_add(n)
        } else if let Some(frame) = frame {
            if self.tokenizer != frame.tokenizer
                || self.job_tokens != frame.job_tokens()
                || self.vocab != kaspa_consensus_core::palw_qf1::VOCAB
                || self.max_positions != kaspa_consensus_core::palw_qf1::CONTEXT
            {
                return Err(invalid("QF1 registration differs from bound frame or geometry"));
            }
            let len = frame.length()?;
            kaspa_consensus_core::palw_qf1::check_capacity(len, self.decode_tokens).map_err(invalid)?;
            Some(len)
        } else {
            n.checked_add(35)
        };
        let positions = input_len.and_then(|n| n.checked_add(self.decode_tokens.checked_sub(1)?));
        if self.vocab < 259
            || self.max_leaves == 0
            || (n == 0 && self.qf1.is_none())
            || self.job_tokens.len() > max_tokens
            || positions.is_none_or(|n| n > self.max_positions)
            || self.job_tokens.iter().any(|&id| id >= self.vocab)
            || rounds.panel().release_from_daa >= self.deadline_exclusive_daa
            || self.open_daa >= self.deadline_exclusive_daa
        {
            return Err(invalid("invalid private EXEC registration context"));
        }
        self.threshold()?;
        let job = prompt_token_ids_root_v1(self.job_tokens).map_err(|_| invalid("invalid job token commitment"))?;
        let mut c = Vec::new();
        if let Some(Qf1Use::RegisteredHex64 {
            decoder,
            accepted,
            source_digest,
            ticket_qualified_panel,
            court_policy,
            post_final,
            deferred_award,
            ..
        }) = self.qf1
        {
            use kaspa_consensus_core::palw_tb1::exec_registration::{
                HEX64_COURT_CONTEXT_DOMAIN, HEX64_DEFERRED_AWARD_DOMAIN, HEX64_PAID_CONTEXT_DOMAIN, HEX64_POST_FINAL_DOMAIN,
                HEX64_TICKET_QUALIFIED_DOMAIN,
            };
            let domain = match (deferred_award, post_final, court_policy, ticket_qualified_panel) {
                (Some(_), Some(_), _, _) => HEX64_DEFERRED_AWARD_DOMAIN,
                (Some(_), None, _, _) => return Err(invalid("deferred award requires signed post-Final terms")),
                (None, Some(_), _, _) => HEX64_POST_FINAL_DOMAIN,
                (None, None, Some(_), _) => HEX64_COURT_CONTEXT_DOMAIN,
                (None, None, None, true) => HEX64_TICKET_QUALIFIED_DOMAIN,
                (None, None, None, false) => HEX64_PAID_CONTEXT_DOMAIN,
            };
            c.extend_from_slice(domain);
            for root in [accepted, decoder.descriptor, source_digest] {
                c.extend_from_slice(root.as_byte_slice());
            }
        } else if let Some(frame) = frame {
            if let Some(super::qf1::Qf1Use::PrivatePaid { accepted, .. }) = self.qf1 {
                if self.moe2_quote.is_none() {
                    return Err(invalid("isolated paid QF1 requires signed funding"));
                }
                c.extend_from_slice(kaspa_consensus_core::palw_tb1::exec_registration::QF1_PRIVATE_PAID_CONTEXT_DOMAIN);
                c.extend_from_slice(accepted.as_byte_slice());
            } else if let Some(super::qf1::Qf1Use::PrivateBallotIntent { accepted, .. }) = self.qf1 {
                if self.moe2_quote.is_none() {
                    return Err(invalid("QF1 ballot intent requires a signed allocation"));
                }
                c.extend_from_slice(kaspa_consensus_core::palw_tb1::exec_registration::QF1_BALLOT_CONTEXT_DOMAIN);
                c.extend_from_slice(accepted.as_byte_slice());
            } else {
                c.extend_from_slice(QF1_LOCAL_CONTEXT_DOMAIN);
            }
            c.extend_from_slice(frame.instance_descriptor.as_byte_slice());
            c.extend_from_slice(&frame.source_digest);
        } else {
            c.extend_from_slice(TIR_CONTEXT_DOMAIN);
        }
        for field in [
            preparation.as_bytes(),
            rounds.commitment(),
            self.registration_anchor.as_bytes(),
            self.candidate_set,
            self.beneficiary,
            self.model_root.as_bytes(),
            self.class_id.as_bytes(),
            self.tokenizer.as_bytes(),
            job.as_bytes(),
            self.policy,
            self.difficulty,
            self.accounting,
        ] {
            c.extend_from_slice(&field);
        }
        c.extend_from_slice(owner.as_slice());
        c.extend_from_slice(&self.nonce);
        c.extend_from_slice(&self.target);
        for value in [n, self.vocab, self.max_positions, self.decode_tokens] {
            c.extend_from_slice(&value.to_be_bytes());
        }
        for value in [self.max_leaves, self.open_daa, self.deadline_exclusive_daa] {
            c.extend_from_slice(&value.to_be_bytes());
        }
        if let Some(Qf1Use::RegisteredHex64 {
            court_policy: Some(clock),
            local_evidence_policy,
            split_filing_policy,
            ticket_qualified_panel,
            ..
        }) = self.qf1
        {
            if !ticket_qualified_panel
                || clock
                    .deadlines(
                        self.open_daa,
                        self.deadline_exclusive_daa,
                        self.moe2_quote.ok_or_else(|| invalid("missing winner funding"))?.deadline,
                    )
                    .is_none()
            {
                return Err(invalid("insufficient signed HEX64 Court horizons"));
            }
            c.extend(borsh::to_vec(&clock)?);
            if let Some(policy) = local_evidence_policy {
                if !policy.valid() {
                    return Err(invalid("invalid local evidence contract"));
                }
                c.extend_from_slice(kaspa_consensus_core::palw_tb1::exec_registration::LOCAL_EVIDENCE_TAG);
                c.extend(borsh::to_vec(&policy)?);
                if let Some(split) = split_filing_policy {
                    if !split.valid() {
                        return Err(invalid("invalid independent filing contract"));
                    }
                    c.extend_from_slice(kaspa_consensus_core::palw_tb1::exec_registration::SPLIT_FILING_TAG);
                    c.extend(borsh::to_vec(&split)?);
                }
            }
        }
        if let Some(Qf1Use::RegisteredHex64 { post_final: Some(terms), deferred_award, .. }) = self.qf1 {
            c.extend(borsh::to_vec(&terms)?);
            if let Some(award) = deferred_award {
                use kaspa_consensus_core::palw_tb1::exec_registration::DeferredAwardTerms;
                let deadline = self.moe2_quote.ok_or_else(|| invalid("missing deferred award funding"))?.deadline;
                if DeferredAwardTerms::from_policy(award.policy_digest, terms, deadline, award.economic_depth) != Some(award) {
                    return Err(invalid("deferred award does not match the signed Final window and quote"));
                }
                c.extend_from_slice(&award.wire_bytes());
            }
        }
        if let Some(quote) = self.moe2_quote {
            if quote.model != self.class_id
                || quote.artifact_root != self.model_root
                || quote.deadline == u64::MAX
                || quote.deadline < quote.valid_from
                || quote.price_limits.max_output_slippage_bps > 10_000
                || quote.limits.min_out > quote.limits.max_purchase_units
            {
                return Err(invalid("invalid MOE2 quote for signed EXEC model"));
            }
            c.extend_from_slice(MOE2_QUOTE_DOMAIN);
            c.extend_from_slice(&borsh::to_vec(&quote)?);
        }
        Ok(c)
    }

    pub fn registration_key(
        &self,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        owner: &MLDSA87VerificationKey,
        max_tokens: usize,
    ) -> io::Result<[u8; 64]> {
        Ok(reg_key(&self.registration_preimage(preparation, rounds, owner, max_tokens)?))
    }
}

/// Slot and funding reference belong to the allocation envelope, outside C.
pub struct SignedExecInput<'a> {
    pub terms: &'a ExecInputTerms<'a>,
    pub owner: &'a MLDSA87VerificationKey,
    pub signature: &'a MLDSA87Signature,
    pub slot: u64,
    pub funding_ref: [u8; 64],
    pub quote_consent: Option<&'a MLDSA87Signature>,
}

struct RegisteredInput<'a> {
    context: Vec<u8>,
    terms: &'a ExecInputTerms<'a>,
    #[cfg(feature = "private-tb1-tir")]
    owner: &'a MLDSA87VerificationKey,
    signature: &'a MLDSA87Signature,
    quote_consent: Option<&'a MLDSA87Signature>,
    funding_ref: [u8; 64],
}

pub struct ExecInputBatch<'a> {
    audit_material_directory: Option<std::path::PathBuf>,
    root: [u8; 64],
    rounds: QualifiedExecPanel,
    preparation: Hash64,
    entries: BTreeMap<u64, RegisteredInput<'a>>,
}

impl<'a> ExecInputBatch<'a> {
    /// Locally held producer generations are indexed by their admitted claim ID.
    /// The replay instance supplies its own independent retained-file budget.
    pub fn with_audit_material_directory(mut self, directory: std::path::PathBuf) -> Self {
        self.audit_material_directory = Some(directory);
        self
    }

    /// Validate each signed preimage, reject any slot or RegKey alias and
    /// hash in slot order. ML-DSA signing randomness cannot change a launch.
    pub fn from_signed(
        native: &dyn ConsensusApi,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        rows: &[SignedExecInput<'a>],
        max_records: usize,
        max_job_tokens: usize,
    ) -> io::Result<Self> {
        let tip = native.get_sink();
        let batch = Self::from_signed_on_branch(native, tip, preparation, None, rounds, rows, max_records, max_job_tokens)?;
        if native.get_sink() != tip {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "EXEC registration view moved"));
        }
        Ok(batch)
    }

    /// Authenticate registrations on the candidate's selected-parent chain.
    /// The block owner supplies validated DAG context and the state committed
    /// by the preparation header, so validation does not need an RPC proof.
    pub fn from_signed_at_parent(
        native: &dyn ConsensusApi,
        parent: Hash64,
        preparation: Hash64,
        preparation_parent_state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        rounds: &QualifiedExecPanel,
        rows: &[SignedExecInput<'a>],
        max_records: usize,
        max_job_tokens: usize,
    ) -> io::Result<Self> {
        Self::from_signed_on_branch(
            native,
            parent,
            preparation,
            Some(preparation_parent_state),
            rounds,
            rows,
            max_records,
            max_job_tokens,
        )
    }

    fn from_signed_on_branch(
        native: &dyn ConsensusApi,
        parent: Hash64,
        preparation: Hash64,
        preparation_parent_state: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
        rounds: &QualifiedExecPanel,
        rows: &[SignedExecInput<'a>],
        max_records: usize,
        max_job_tokens: usize,
    ) -> io::Result<Self> {
        if rows.len() > max_records {
            return Err(invalid("EXEC batch exceeds registration budget"));
        }
        let exec = rounds.exec();
        let header = native.get_header(preparation).map_err(io::Error::other)?;
        if !exec.registration_open_at(header.blue_score, header.daa_score)
            || !native.is_chain_ancestor_of(preparation, parent).map_err(io::Error::other)?
            || !native.palw_coinbase_commits_to(exec.chain_id, preparation, &rounds.commitment()).map_err(io::Error::other)?
        {
            return Err(invalid("missing joint qualification before EXEC close"));
        }
        let quote_preparation = rows
            .iter()
            .any(|row| row.terms.moe2_quote.is_some())
            .then(|| moe2::QuotePreparation::resolve(native, &header, preparation, preparation_parent_state))
            .transpose()?;
        let mut entries = BTreeMap::new();
        let mut keys = BTreeSet::new();
        let mut allocations = BTreeMap::new();
        for row in rows {
            let anchor = row.terms.registration_anchor;
            if !native.is_chain_ancestor_of(preparation, anchor).map_err(io::Error::other)?
                || !native.is_chain_ancestor_of(anchor, parent).map_err(io::Error::other)?
            {
                return Err(invalid("registration anchor outside prepared selected history"));
            }
            let c = row.terms.registration_preimage(preparation, rounds, row.owner, max_job_tokens)?;
            let (signed, key) = ExecRegistration::verify(&c, row.signature)
                .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("invalid EXEC signed registration: {why:?}")))?;
            let quote = signed.quote;
            let registered = RegisteredInput {
                context: c,
                terms: row.terms,
                #[cfg(feature = "private-tb1-tir")]
                owner: row.owner,
                signature: row.signature,
                quote_consent: row.quote_consent,
                funding_ref: row.funding_ref,
            };
            if !keys.insert(key) || entries.insert(row.slot, registered).is_some() {
                return Err(invalid("duplicate EXEC slot or RegKey"));
            }
            match (&quote, row.quote_consent) {
                (Some(quote), Some(consent)) => quote_preparation
                    .as_ref()
                    .ok_or_else(|| invalid("missing MOE2 preparation context"))?
                    .verify_consent(native, row, key, quote, consent)?,
                (None, None) => {}
                _ => return Err(invalid("EXEC quote and funder consent must be present together")),
            }
            allocations.insert(row.slot, (key, row.funding_ref));
        }
        let root =
            input_set_root(preparation, rounds.commitment(), &allocations).map_err(|_| invalid("EXEC registration count overflow"))?;
        Ok(Self { preparation, rounds: *rounds, root, entries, audit_material_directory: None })
    }

    pub fn root(&self) -> [u8; 64] {
        self.root
    }

    /// Resolve the latest additional-model ballot for an authenticated slot before EXEC closes or releases.
    /// The original preparation and registration anchor must still be on the
    /// selected branch. A ballot is evidence for admission, not a reward grant.
    pub fn pre_draw_registration_vote(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        slot: u64,
        disclosure: &[u8],
    ) -> io::Result<Option<super::mad2_ballot::PublishedAdmissionVote>> {
        let entry = self.entries.get(&slot).ok_or_else(|| invalid("unknown EXEC registration slot"))?;
        let epoch = super::stable_import_epoch(native)?;
        let anchor = entry.terms.registration_anchor;
        // Batch construction verified the immutable preparation -> anchor link and signatures.
        let vote = (|| {
            let header = native.get_header(parent).map_err(io::Error::other)?;
            let exec = self.rounds.exec();
            if !exec.registration_open_at(header.blue_score, header.daa_score) {
                return Err(invalid("EXEC registration window closed"));
            }
            if !native.is_chain_ancestor_of(anchor, parent).map_err(io::Error::other)? {
                return Err(invalid("EXEC registration anchor outside selected history"));
            }
            super::mad2_ballot::read_exec_registration_vote(native, parent, &entry.context, entry.signature, disclosure)
        })();
        if native.get_sink() != parent || super::stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        vote
    }

    /// Build the lifecycle payload from the same verified registrations used for
    /// the consumer-set root. BTreeMap iteration gives the wire's canonical slot order.
    pub fn close_carrier(&self, policy_root: [u8; 64], max_bytes: usize) -> io::Result<(Tb1MiningClosure, Vec<u8>)> {
        let closure = self.closure(policy_root);
        let mut rows = Vec::with_capacity(self.entries.len());
        for (&slot, entry) in &self.entries {
            if entry.terms.policy != policy_root {
                return Err(invalid("EXEC registration does not match the close policy"));
            }
            rows.push(SignedExecRegistration {
                context: &entry.context,
                owner_signature: entry.signature,
                slot,
                funding_ref: entry.funding_ref,
                quote_consent: entry.quote_consent,
            });
        }
        let bytes = ExecCloseCarrier::encode(
            &closure,
            self.preparation,
            Hash64::from_bytes(self.rounds.commitment()),
            &rows,
            rows.len(),
            max_bytes,
        )
        .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("cannot encode EXEC close: {why:?}")))?;
        Ok((closure, bytes))
    }

    fn closure(&self, policy_root: [u8; 64]) -> Tb1MiningClosure {
        Tb1MiningClosure { round: *self.rounds.exec(), qual_root: self.rounds.exec_qual(), consumer_set_root: self.root, policy_root }
    }

    fn check_close(&self, native: &dyn ConsensusApi, close: Hash64, closure: &Tb1MiningClosure) -> io::Result<(Arc<Header>, Hash64)> {
        if closure.round.purpose != Tb1MiningPurpose::Exec
            || closure.round.id() != self.rounds.exec().id()
            || closure.qual_root != self.rounds.exec_qual()
            || closure.consumer_set_root != self.root
        {
            return Err(invalid("EXEC input set differs from closure"));
        }
        let header = native.get_header(close).map_err(io::Error::other)?;
        let parent = native.get_ghostdag_data(close).map_err(io::Error::other)?.selected_parent;
        if !native.is_chain_ancestor_of(self.preparation, parent).map_err(io::Error::other)? {
            return Err(invalid("EXEC close does not descend from its preparation"));
        }
        for entry in self.entries.values() {
            let terms = entry.terms;
            if terms.policy != closure.policy_root
                || !(terms.open_daa..terms.deadline_exclusive_daa).contains(&header.daa_score)
                || terms.moe2_quote.is_some_and(|quote| !(quote.valid_from..=quote.deadline).contains(&header.daa_score))
                || !native.is_chain_ancestor_of(terms.registration_anchor, parent).map_err(io::Error::other)?
            {
                return Err(invalid("EXEC input outside its registration history or policy"));
            }
        }
        Ok((header, parent))
    }

    /// Recover the exact input committed by a close and certificate already
    /// accepted by the selected-parent fold.
    #[cfg(feature = "private-tb1-tir")]
    pub fn derive_native_at_parent(
        &self,
        native: &dyn ConsensusApi,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        close: Hash64,
        slot: u64,
        max_close_bytes: usize,
    ) -> io::Result<BranchExecInput<'a>> {
        let parent =
            state.last_point().ok_or(kaspa_consensus_core::palw_state_v2::CertifiedExecReadError::MissingPoint { close })?.block;
        let (receipt, certificate) = state.read_certified_exec(parent, close)?;
        let closure = if native.get_sink() == parent {
            match native.palw_tb1_certified_exec(parent, close) {
                Ok((accepted, seed)) => {
                    if (accepted.preparation, accepted.freeze_id, seed.certificate(), seed.seed)
                        != (receipt.preparation, receipt.freeze_id, certificate.certificate(), certificate.seed)
                    {
                        return Err(invalid("EXEC freeze or certificate differs from the selected ledger"));
                    }
                    let policy = self.entries.get(&slot).ok_or_else(|| invalid("unknown EXEC registration slot"))?.terms.policy;
                    let closure = self.closure(policy);
                    let rows = self.entries.values().map(|row| (row.context.len(), row.quote_consent.is_some()));
                    if !ExecCloseCarrier::encoded_len(&closure, rows).is_ok_and(|len| len <= max_close_bytes) {
                        return Err(invalid("certified EXEC close exceeds the carrier limit"));
                    }
                    Some(closure)
                }
                Err(error) if error.kind() == io::ErrorKind::Unsupported => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        // Historical parent reads and older providers still authenticate the original carrier.
        let closure = match closure {
            Some(closure) => closure,
            None => {
                let origin = native.get_block(close).map_err(io::Error::other)?;
                if origin.hash() != close {
                    return Err(invalid("native EXEC close block hash differs"));
                }
                ExecCloseCarrier::closure_from_block(&origin, max_close_bytes)
                    .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("invalid native EXEC close carrier: {why:?}")))?
            }
        };
        let (header, close_parent) = self.check_close(native, close, &closure)?;
        if kaspa_consensus_core::hashing::header::hash(&header) != close
            || receipt.preparation != self.preparation
            || receipt.freeze_id != closure.commitment(close_parent)
            || header.hash != close
            || !native.is_chain_ancestor_of(certificate.certificate(), parent).map_err(io::Error::other)?
        {
            return Err(invalid("native EXEC certificate differs from signed input set or selected parent"));
        }
        let input = self.derive_from_seed(close, slot, certificate.certificate(), &certificate.beacon_seed())?;
        Ok(BranchExecInput { input, parent, native_certificate: true })
    }

    pub fn observe(
        self,
        native: &dyn ConsensusApi,
        close: Hash64,
        closure: &Tb1MiningClosure,
        q: &Tb1Qualification<'_>,
    ) -> io::Result<FrozenExecInputs<'a>> {
        self.check_close(native, close, closure)?;
        let gate = NativePublicationGate::observe(native, close, closure, q)?;
        Ok(FrozenExecInputs { batch: self, gate, close })
    }
}

pub struct FrozenExecInputs<'a> {
    close: Hash64,
    batch: ExecInputBatch<'a>,
    gate: NativePublicationGate,
}

pub struct DerivedExecInput<'a> {
    close: Hash64,
    certificate: Hash64,
    attempt: [u8; 32],
    registration_key: [u8; 64],
    #[cfg(feature = "private-tb1-tir")]
    context_digest: Hash64,
    #[cfg(feature = "private-tb1-tir")]
    owner: &'a MLDSA87VerificationKey,
    #[cfg(feature = "private-tb1-tir")]
    slot: u64,
    tokens: Vec<u32>,
    #[cfg(feature = "private-tb1-tir")]
    chain: [u8; 64],
    terms: &'a ExecInputTerms<'a>,
}

/// An EXEC input reconstructed against the accepting candidate's own parent.
pub struct BranchExecInput<'a> {
    input: DerivedExecInput<'a>,
    parent: Hash64,
    #[cfg(feature = "private-tb1-tir")]
    native_certificate: bool,
}

impl<'a> BranchExecInput<'a> {
    pub fn derived(&self) -> &DerivedExecInput<'a> {
        &self.input
    }

    pub fn parent(&self) -> Hash64 {
        self.parent
    }
}

impl DerivedExecInput<'_> {
    /// Recheck the original certificate on the current selected history and the
    /// job deadline when resuming work or returning a result from a long run.
    pub fn check_live(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        let (daa, _) = self.check_selected(native)?;
        if !(self.terms.open_daa..self.terms.deadline_exclusive_daa).contains(&daa) {
            return Err(invalid("derived EXEC input lost its live certificate or original window"));
        }
        Ok(())
    }

    fn check_selected(&self, native: &dyn ConsensusApi) -> io::Result<(u64, Hash64)> {
        let (state, daa, tip) = anchor_state(native, self.close)?;
        if !matches!(state, AnchorState::Finalized) || !native.is_chain_ancestor_of(self.certificate, tip).map_err(io::Error::other)? {
            return Err(invalid("derived EXEC input lost its live certificate"));
        }
        let (current, _, current_tip) = anchor_state(native, self.close)?;
        if current_tip != tip || !matches!(current, AnchorState::Finalized) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "EXEC input generation moved"));
        }
        Ok((daa, tip))
    }
    pub fn attempt(&self) -> &[u8; 32] {
        &self.attempt
    }
    pub fn registration_key(&self) -> &[u8; 64] {
        &self.registration_key
    }
    pub fn tokens(&self) -> &[u32] {
        &self.tokens
    }
    pub fn terms(&self) -> &ExecInputTerms<'_> {
        self.terms
    }
}

impl<'a> FrozenExecInputs<'a> {
    /// Use the gate checked against these exact consumers for holder signing and publication.
    pub fn publication_gate(&self) -> &NativePublicationGate {
        &self.gate
    }

    pub fn derive(
        &self,
        native: &dyn ConsensusApi,
        slot: u64,
        publication: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<DerivedExecInput<'a>> {
        let tip = native.get_sink();
        let seed = self.gate.read_seed(native, publication, certificate, rows, q, limits)?;
        let input = self.batch.derive_from_seed(self.close, slot, certificate, &seed)?;
        input.check_live(native)?;
        self.gate.require_tip(native, tip)?;
        Ok(input)
    }

    /// Start a live job using the share releases in the selected batch block.
    pub fn derive_published(
        &self,
        native: &dyn ConsensusApi,
        slot: u64,
        publication: Hash64,
        certificate: Hash64,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<DerivedExecInput<'a>> {
        let tip = native.get_sink();
        let seed = self.gate.read_published_seed(native, publication, certificate, q, limits)?;
        let input = self.batch.derive_from_seed(self.close, slot, certificate, &seed)?;
        input.check_live(native)?;
        self.gate.require_tip(native, tip)?;
        Ok(input)
    }

    /// Reconstruct input for inspecting recorded evidence after the original
    /// deadline. Execution and new submissions still require the live window.
    pub fn derive_recorded(
        &self,
        native: &dyn ConsensusApi,
        slot: u64,
        publication: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<DerivedExecInput<'a>> {
        let tip = native.get_sink();
        let seed = self.gate.read_seed(native, publication, certificate, rows, q, limits)?;
        let input = self.batch.derive_from_seed(self.close, slot, certificate, &seed)?;
        self.gate.require_tip(native, tip)?;
        Ok(input)
    }

    /// Recover the recorded job inputs on a candidate's own parent branch.
    /// Claim eligibility and original deadlines are still checked by the
    /// consumer at the candidate's execution position.
    #[allow(clippy::too_many_arguments)]
    pub fn derive_recorded_at_parent(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &kaspa_consensus_core::palw_native_settlement_v1::NativeSettlementSnapshotV1,
        slot: u64,
        publication: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<BranchExecInput<'a>> {
        let seed = self.gate.read_seed_at_parent(native, parent, settlement, publication, certificate, rows, q, limits)?;
        Ok(BranchExecInput {
            input: self.batch.derive_from_seed(self.close, slot, certificate, &seed)?,
            parent,
            #[cfg(feature = "private-tb1-tir")]
            native_certificate: false,
        })
    }

    /// Recover input using the shares carried by the published batch block.
    #[allow(clippy::too_many_arguments)]
    pub fn derive_published_at_parent(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &kaspa_consensus_core::palw_native_settlement_v1::NativeSettlementSnapshotV1,
        slot: u64,
        publication: Hash64,
        certificate: Hash64,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<BranchExecInput<'a>> {
        let seed = self.gate.read_published_seed_at_parent(native, parent, settlement, publication, certificate, q, limits)?;
        Ok(BranchExecInput {
            input: self.batch.derive_from_seed(self.close, slot, certificate, &seed)?,
            parent,
            #[cfg(feature = "private-tb1-tir")]
            native_certificate: false,
        })
    }
}

impl<'a> ExecInputBatch<'a> {
    fn derive_from_seed(
        &self,
        close: Hash64,
        slot: u64,
        certificate: Hash64,
        seed: &kaspa_consensus_core::palw_tb1::releases::Tb1BeaconSeed,
    ) -> io::Result<DerivedExecInput<'a>> {
        let entry = self.entries.get(&slot).ok_or_else(|| invalid("unknown closed EXEC slot"))?;
        let (c, terms) = (&entry.context, entry.terms);
        if kaspa_consensus_core::palw_gc2::registration::split_wrapper(c)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("invalid GC2 wrapper: {e:?}")))?
            .is_some()
        {
            return Err(invalid("GC2 input requires the full-width runtime and native anchor, not a legacy EXEC seed"));
        }
        let (attempt, tokens) = if let Some(mode) = terms.qf1 {
            let attempt = kaspa_consensus_core::palw_qf1::attempt(c, seed).map_err(invalid)?;
            let tokens = match mode {
                super::qf1::Qf1Use::RegisteredHex64 { decoder, frame, .. } => {
                    decoder.input_tokens(frame, &attempt, terms.job_tokens).map_err(io::Error::other)?
                }
                _ => mode.admitted()?.frame(&attempt),
            };
            (attempt, tokens)
        } else {
            let attempt: [u8; 32] = Sha3_256::new()
                .chain_update(b"MISAKA/private/FOW1/attempt/v1")
                .chain_update(c)
                .chain_update(seed.as_bytes())
                .finalize()
                .into();
            let mut tokens = Vec::with_capacity(35 + terms.job_tokens.len());
            tokens.extend([0, 1]);
            tokens.extend(attempt.iter().map(|&b| 3 + u32::from(b)));
            tokens.push(2);
            tokens.extend_from_slice(terms.job_tokens);
            (attempt, tokens)
        };
        Ok(DerivedExecInput {
            close,
            certificate,
            attempt,
            registration_key: reg_key(c),
            #[cfg(feature = "private-tb1-tir")]
            context_digest: Hash64::from_bytes(*blake2b_simd::blake2b(c).as_array()),
            #[cfg(feature = "private-tb1-tir")]
            owner: entry.owner,
            #[cfg(feature = "private-tb1-tir")]
            slot,
            tokens,
            terms,
            #[cfg(feature = "private-tb1-tir")]
            chain: self.rounds.exec().chain_id,
        })
    }
}

#[cfg(feature = "private-tb1-tir")]
impl DerivedExecInput<'_> {
    /// Execute the held TIR model after the private input gate. The result is
    /// an ordinary traced inference, with no FOW1 readout, ticket or credit.
    pub fn replay_tir(
        &self,
        native: &dyn ConsensusApi,
        artifact: &misaka_palw_tir_exec::node::TirArtifactV1,
    ) -> Result<misaka_palw_tir_exec::node::TirJobRunV1, String> {
        use kaspa_consensus_core::{
            palw_tir_attempt_v1::{PalwTirJobFactsV1, palw_tir_job_context_v1},
            palw_tir_step_v1::PalwTirStepSpaceV1,
        };
        use misaka_palw_tir_exec::node::TirClassRunnerV1;
        self.check_live(native).map_err(|e| e.to_string())?;
        let terms = self.terms;
        if terms.qf1.is_some() {
            return Err("QF1 requires its registered 36-layer A16 program and readout".into());
        }
        let (root, _) = artifact.inventory_root()?;
        let class = artifact.class()?;
        let class_id = class.class_id(&root);
        if root != terms.model_root || class_id != terms.class_id || class.tokenizer_id != terms.tokenizer {
            return Err("held TIR artifact differs from signed EXEC input".into());
        }
        let space = PalwTirStepSpaceV1::new(&class).map_err(|e| e.to_string())?;
        let facts = PalwTirJobFactsV1::of(&class, &space.program, class_id);
        if facts.token_bound != terms.vocab || facts.max_context != terms.max_positions {
            return Err("held TIR geometry differs from signed EXEC input".into());
        }
        let prefill = u32::try_from(self.tokens.len()).map_err(|_| "EXEC prefill overflow")?;
        let mut ctx = palw_tir_job_context_v1(&facts, (prefill, terms.decode_tokens));
        ctx.network_id = self.chain.to_vec();
        ctx.job_id = Hash64::from_bytes(self.registration_key);
        ctx.execution_seed = self.attempt;
        ctx.tokenizer_id = class.tokenizer_id;
        ctx.prompt_token_ids_hash = prompt_token_ids_root_v1(&self.tokens).map_err(|e| e.to_string())?;
        let run = TirClassRunnerV1::new(&space, artifact.plan(), artifact.params(), class_id)?.run(
            &ctx,
            &self.tokens,
            terms.max_leaves,
            true,
            &mut |_| {},
        )?;
        self.check_live(native).map_err(|e| e.to_string())?;
        Ok(run)
    }
}

#[cfg(feature = "private-tb1-tir")]
impl DerivedExecInput<'_> {
    /// Replay the owner-pinned instance on the authenticated QF1 input. Recheck
    /// the native window and certificate after numerical execution.
    pub fn replay_qf1_local(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> Result<misaka_palw_tir_exec::node::qf1::LocalAnswer, String> {
        self.check_qf1_instance(native, instance)?;
        let terms = self.terms;
        let answer = instance.replay(
            &self.tokens,
            terms.decode_tokens,
            terms.max_leaves,
            Hash64::from_bytes(self.registration_key),
            self.attempt,
        )?;
        self.check_live(native).map_err(|e| e.to_string())?;
        Ok(answer)
    }
    fn check_qf1_instance(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> Result<(), String> {
        self.check_live(native).map_err(|e| e.to_string())?;
        self.check_qf1_instance_binding(instance)
    }

    fn check_qf1_instance_binding(&self, instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>) -> Result<(), String> {
        if self.registered_qf1_identity()? != instance.identity() {
            return Err("local QF1 instance differs from owner-signed registration".into());
        }
        Ok(())
    }

    /// Identity needed to open the exact held instance for this authenticated registration.
    pub fn registered_qf1_identity(&self) -> Result<misaka_palw_tir_exec::node::qf1::Identity, String> {
        let terms = self.terms;
        let frame = terms.qf1.ok_or("signed EXEC input has no QF1 frame")?.admitted().map_err(|e| e.to_string())?;
        Ok(misaka_palw_tir_exec::node::qf1::Identity {
            descriptor: frame.instance_descriptor,
            inventory: terms.model_root,
            class: terms.class_id,
            tokenizer: terms.tokenizer,
        })
    }

    /// Derive the work identity for these authenticated EXEC inputs. The
    /// result alone grants no claim eligibility, credit or award.
    pub fn qf1_computational_work_key(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
    ) -> Result<Hash64, String> {
        self.check_live(native).map_err(|e| e.to_string())?;
        let key = self.local_work_key(instance)?;
        self.check_live(native).map_err(|e| e.to_string())?;
        Ok(key)
    }

    fn local_work_key(&self, instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>) -> Result<Hash64, String> {
        self.check_qf1_instance_binding(instance)?;
        instance.computational_work_key(&self.tokens, self.terms.decode_tokens)
    }

    /// Prepare an isolated QF1 worker from this live EXEC. The caller supplies
    /// the executable, local storage and resource policy. The token file must
    /// contain `self.tokens()`; the worker checks its commitment before model I/O.
    /// A process result alone does not authorize submission.
    pub fn qf1_worker_command(
        &self,
        native: &dyn ConsensusApi,
        paths: &Qf1WorkerPaths<'_>,
        input_json: &std::path::Path,
    ) -> io::Result<std::process::Command> {
        self.check_live(native)?;
        let terms = self.terms;
        let frame = terms.qf1.ok_or_else(|| invalid("signed EXEC input has no QF1 frame"))?.admitted()?;
        let input = misaka_palw_tir_exec::node::qf1::input_root(self.attempt, &self.tokens).map_err(invalid)?;
        let mut command = std::process::Command::new(paths.executable);
        command
            .arg("trace")
            .arg(paths.model)
            .arg(input_json)
            .arg(terms.decode_tokens.to_string())
            .arg(terms.max_leaves.to_string())
            .arg("--runtime-config")
            .arg(paths.runtime_config)
            .arg("--trace-context")
            .arg(faster_hex::hex_string(&self.registration_key))
            .arg(faster_hex::hex_string(&self.attempt))
            .arg(self.context_digest.to_string())
            .arg("--fixed-target")
            .arg(faster_hex::hex_string(&terms.target))
            .arg("--exec-binding")
            .arg(frame.instance_descriptor.to_string())
            .arg(terms.model_root.to_string())
            .arg(terms.class_id.to_string())
            .arg(terms.tokenizer.to_string())
            .arg(faster_hex::hex_string(&input.digest));
        self.check_live(native)?;
        Ok(command)
    }

    /// Produce and reopen a retained Original in the operator's archive. The parent
    /// checks the native window again after reading the sealed Court material.
    pub fn produce_retained_worker_original(
        &self,
        native: &dyn ConsensusApi,
        paths: &Qf1WorkerPaths<'_>,
        archive_parent: &std::path::Path,
        retention_bytes: std::num::NonZeroU64,
        deadline: std::time::Instant,
    ) -> io::Result<Qf1WorkerOriginal> {
        use kaspa_consensus_core::palw_qf1::terminal::TerminalOutcome::ChallengeNotEstablished;
        use misaka_palw_tir_exec::node::qf1::{RetainedOriginal, RunControl};
        let parent = archive_parent.canonicalize()?;
        let mut tokens = tempfile::NamedTempFile::new()?;
        serde_json::to_writer(tokens.as_file_mut(), self.tokens())?;
        let mut command = self.qf1_worker_command(native, paths, tokens.path())?;
        command.arg("--retain").arg(&parent).arg(retention_bytes.to_string()).arg("--worker-retained-original");
        let produced: worker::ProducerResponse = worker::run(command, deadline)?;
        let roots = self.checked_qf1_roots(&produced.body)?;
        let generation = produced.sealed_generation(&parent)?;
        let control = RunControl::new(Some(deadline));
        let material = RetainedOriginal::open_controlled(&generation, roots[3], produced.body.ticket, control.clone())?;
        if material.roots() != roots {
            return Err(invalid("worker archive differs from returned Original"));
        }
        let frame = self.terms.qf1.ok_or_else(|| invalid("signed EXEC input has no QF1 frame"))?.admitted()?;
        material.check_context(self.context_digest, frame.instance_descriptor, self.terms.decode_tokens)?;
        use kaspa_consensus_core::palw_qf1::TreeKind;
        if material.token_ids(TreeKind::Input)? != self.tokens() {
            return Err(invalid("worker archive input differs from framed EXEC tokens"));
        }
        material.opening(TreeKind::Readout, 0)?;
        if material.check_terminal(self.terms.decode_tokens)? != [ChallengeNotEstablished; 2] {
            return Err(invalid("worker archive fails terminal Court checks"));
        }
        let ticket_meets_target = self.terms.threshold()?.admits_ticket_be(&produced.body.ticket);
        self.check_live(native)?;
        control.check().map_err(io::Error::other)?;
        Ok(Qf1WorkerOriginal { body: produced.body, generation, ticket_meets_target })
    }

    /// Produce from the signed registration and live EXEC without a declared T.
    pub fn produce_qf1_original(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        open: Option<u64>,
    ) -> Result<LocalOriginal<'_, '_>, String> {
        self.check_qf1_instance(native, instance)?;
        let trace = instance.produce_trace(
            &self.tokens,
            self.terms.decode_tokens,
            self.terms.max_leaves,
            Hash64::from_bytes(self.registration_key),
            self.attempt,
            self.context_digest,
            open,
        )?;
        self.check_live(native).map_err(|e| e.to_string())?;
        Ok(LocalOriginal { input: self, trace })
    }

    /// Re-execute and disclose a typed trace leaf against the same owner-pinned
    /// job. T comes from the original output; truncation or extension fails.
    pub fn replay_qf1_original(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        answer_len: u32,
        open: Option<u64>,
    ) -> Result<LocalOriginal<'_, '_>, String> {
        self.replay_qf1_with_expectation(native, instance, answer_len, open, None)
    }

    fn replay_qf1_with_expectation(
        &self,
        native: &dyn ConsensusApi,
        instance: &misaka_palw_tir_exec::node::qf1::LocalInstance<'_>,
        answer_len: u32,
        open: Option<u64>,
        expected: Option<misaka_palw_tir_exec::node::qf1::OriginalExpectation>,
    ) -> Result<LocalOriginal<'_, '_>, String> {
        self.check_qf1_instance(native, instance)?;
        let trace = instance.replay_trace_with_original(
            &self.tokens,
            self.terms.decode_tokens,
            self.terms.max_leaves,
            Hash64::from_bytes(self.registration_key),
            self.attempt,
            misaka_palw_tir_exec::node::qf1::TraceRequest { context_digest: self.context_digest, answer_len, open },
            expected,
        )?;
        self.check_live(native).map_err(|e| e.to_string())?;
        Ok(LocalOriginal { input: self, trace })
    }
}

#[cfg(feature = "private-tb1-tir")]
mod fow1_certification;
#[cfg(feature = "private-tb1-tir")]
mod original;
#[cfg(feature = "private-tb1-tir")]
mod worker;
#[cfg(feature = "private-tb1-tir")]
pub use original::{
    BranchQf1Execution, LOCAL_ORIGINAL_DOMAIN, LocalOriginal, LocalOriginalBody, PanelApprovedQf1Execution, PublicEndFollowUp,
    PublicOriginalAudit, Qf1AwardPreparationError,
};
#[cfg(feature = "private-tb1-tir")]
pub use worker::{Qf1WorkerOriginal, Qf1WorkerPaths};

#[cfg(feature = "private-tb1-tir")]
pub mod panel_cut;

#[cfg(feature = "private-tb1-tir")]
pub mod stop_case;

#[cfg(feature = "private-tb1-tir")]
pub mod end_case;
#[cfg(feature = "private-tb1-tir")]
mod end_store;

#[cfg(feature = "private-tb1-tir")]
pub mod terminal_case;
