//! Objective contradictions in the accounting facts signed by Miner/G14/Gate C.
//!
//! Arithmetic disagreement rejects admission. It is never a fault certificate.
//! A fault requires an authenticated leaf under the actual accepted Original.
//! This module does not collect money or convert a raw receipt into authority.
use super::*;
use crate::{
    palw_canonical_ccu_v1::{CanonicalExecutionFactsV1, CanonicalStopV1},
    palw_qf1::{hex64_terminal as terminal, hex64_tiles::greedy::DecisionLogits},
    palw_state_v2::{PalwChainStateV2, minimal_review::VerifiedMinimalApprovalV1},
};
use misaka_palw_tir::{DType, Prim};

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum WorkFactsEvidenceV1 {
    Terminal {
        opening: Vec<u8>,
    },
    InteriorEos {
        opening: Vec<u8>,
    },
    /// The full canonical program is opened against the registered descriptor.
    /// A single authenticated output tile contradicts the signed route values.
    Route {
        route: u32,
        first: u32,
        program: Vec<u8>,
        opening: Vec<u8>,
    },
}
impl WorkFactsEvidenceV1 {
    fn bounded(&self) -> io::Result<()> {
        let bytes = match self {
            Self::Terminal { opening } | Self::InteriorEos { opening } => Some(opening.len()),
            Self::Route { program, opening, .. } => program.len().checked_add(opening.len()),
        };
        if bytes.is_none_or(|n| n == 0 || n > terminal::MAX_READOUT_OPENING_BYTES) {
            return Err(invalid("CCU local disclosure exceeds the existing bounded Court opening"));
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum WorkFactsFaultKindV1 {
    TerminalFacts,
    InvalidTerminal,
    PrematureEos,
    RoutingIndices,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct WorkFactsFaultReceiptV1 {
    pub version: u16,
    pub source: CanonicalJobSourceV1,
    pub work: WorkAccountingBindingV1,
    pub evidence: Hash64,
    pub kind: WorkFactsFaultKindV1,
}
impl WorkFactsFaultReceiptV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/objective-work-facts-fault/v2", self)
    }
}
/// Constructed only after the real native source and local proof have matched.
/// No deserializer or public constructor can create this capability.
#[derive(Clone, Debug)]
pub struct VerifiedWorkFactsFaultV1 {
    receipt: WorkFactsFaultReceiptV1,
}
impl VerifiedWorkFactsFaultV1 {
    pub fn receipt(&self) -> &WorkFactsFaultReceiptV1 {
        &self.receipt
    }
}
struct PinnedWork {
    spec: [u8; 64],
    attempt: [u8; 32],
    ticket: [u8; 32],
    counts: [u64; 4],
    roots: [Hash64; 4],
}
fn proof_error(s: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn check_headers(p: &PinnedWork, tag: &[u8; 8], bytes: &[u8]) -> io::Result<()> {
    let mut body = bytes.strip_prefix(tag).ok_or_else(|| invalid("wrong local proof relation"))?;
    let (counts, roots) = terminal::headers(&p.spec, &p.attempt, &p.ticket, &mut body).map_err(proof_error)?;
    if counts != p.counts || roots != p.roots {
        return Err(invalid("Court opening is not the actual Original's four trees"));
    }
    Ok(())
}
fn disclosure(
    p: &PinnedWork,
    facts: &CanonicalExecutionFactsV1,
    evidence: &WorkFactsEvidenceV1,
) -> io::Result<Option<WorkFactsFaultKindV1>> {
    evidence.bounded()?;
    match evidence {
        WorkFactsEvidenceV1::Terminal { opening } => {
            check_headers(p, b"PALWEND1", opening)?;
            Ok(match terminal::check_ticket_end(&p.spec, &p.attempt, &p.ticket, opening).map_err(proof_error)? {
                terminal::TerminalOutcome::Mismatch(_) => Some(WorkFactsFaultKindV1::InvalidTerminal),
                terminal::TerminalOutcome::Matches { eos, answer_len, last } => {
                    let stop = if eos { CanonicalStopV1::Eos } else { CanonicalStopV1::Limit };
                    (facts.stop != stop || facts.generated_tokens != answer_len || facts.last_token != last)
                        .then_some(WorkFactsFaultKindV1::TerminalFacts)
                }
            })
        }
        WorkFactsEvidenceV1::InteriorEos { opening } => {
            check_headers(p, b"PALWEOS1", opening)?;
            Ok(terminal::check_ticket_interior_eos(&p.spec, &p.attempt, &p.ticket, opening)
                .map_err(proof_error)?
                .then_some(WorkFactsFaultKindV1::PrematureEos))
        }
        WorkFactsEvidenceV1::Route { route, first, program, opening } => {
            let route = facts.routes.get(*route as usize).ok_or_else(|| invalid("unknown signed route fact"))?;
            if !first.is_multiple_of(64) {
                return Err(invalid("route opening must begin at the actual tile boundary"));
            }
            check_headers(p, b"PALWTOP1", opening)?;
            let program = DecisionLogits::program(&p.spec, program).map_err(proof_error)?;
            let info = misaka_palw_tir::validate::validate(&program).map_err(|e| proof_error(e.to_string()))?;
            let occurrence = usize::from(route.occurrence);
            let block = *std::iter::once(&program.schedule.pre)
                .chain(&program.schedule.layers)
                .chain(std::iter::once(&program.schedule.post))
                .nth(occurrence)
                .ok_or_else(|| invalid("route uses an unknown registered occurrence"))?;
            let node = program.blocks[usize::from(block)]
                .nodes
                .get(usize::from(route.node))
                .ok_or_else(|| invalid("route uses an unknown registered node"))?;
            if !matches!(node.prim, Prim::TopK { .. }) || node.out.dtype != DType::Idx || !node.commit {
                return Err(invalid("route disclosure does not name a committed canonical TopK"));
            }
            let reader =
                DecisionLogits::for_node(&p.spec, route.position, &program, &info, occurrence, route.node).map_err(proof_error)?;
            let actual = reader.values(&p.attempt, &p.ticket, *first, opening).map_err(proof_error)?;
            let begin = usize::try_from(*first).map_err(|_| invalid("route offset overflow"))?;
            let end = begin.checked_add(actual.len()).ok_or_else(|| invalid("route length overflow"))?;
            let claimed =
                route.indices.get(begin..end).ok_or_else(|| invalid("opened route exceeds signed canonical route extent"))?;
            Ok(actual.iter().zip(claimed).any(|(a, c)| *a != i128::from(*c)).then_some(WorkFactsFaultKindV1::RoutingIndices))
        }
    }
}
/// Read the selected native Original, then validate the exact Node-metered
/// source and an actual root opening. A caller-supplied amount/hash alone never
/// establishes false CCU, and a malformed/absent proof never establishes guilt.
pub fn verify_native_work_facts_fault(
    state: &PalwChainStateV2,
    checked: &VerifiedCanonicalJobWorkV1,
    facts: &CanonicalExecutionFactsV1,
    evidence: &WorkFactsEvidenceV1,
) -> io::Result<Option<VerifiedWorkFactsFaultV1>> {
    let scope = checked.source();
    scope.validate()?;
    let source = state.gc2_original_source(scope.claim)?.ok_or_else(|| invalid("CCU Court has no native Original"))?;
    let (terms, _) =
        state.fast_final_cycle_terms(scope.claim)?.ok_or_else(|| invalid("legacy Original cannot acquire a new CCU liability"))?;
    if source.subject.original_id != scope.claim
        || source.original_block != scope.original_block
        || source.subject.work_key != scope.work_key
        || source.subject.roots != scope.four_roots
        || source.work.registration_id != scope.registration_id
        || source.work.network_id != scope.network
        || source.work.original_contract != scope.execution_contract
        || terms.profile != scope.profile
        || facts.id() != checked.binding().facts
    {
        return Err(invalid("CCU Court source, registration, model facts or native contract differs"));
    }
    // Model ID versus artifact root was already checked by the sealed meter's
    // accepted-model issuer; the decoder below is the actual Original's spec.
    let pinned = PinnedWork {
        spec: source.work.model_descriptor.as_bytes(),
        attempt: crate::palw_gc2::container_attempt_label(source.subject.attempt),
        ticket: source.subject.ticket,
        counts: source.subject.counts,
        roots: source.subject.roots,
    };
    let Some(kind) = disclosure(&pinned, facts, evidence)? else {
        return Ok(None);
    };
    Ok(Some(VerifiedWorkFactsFaultV1 {
        receipt: WorkFactsFaultReceiptV1 {
            version: VERSION,
            source: *scope,
            work: checked.binding(),
            evidence: digest(b"MISAKA/PALW/MinimalGC2/work-facts-evidence/v2", evidence),
            kind,
        },
    }))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum WorkFaultActorV1 {
    Miner,
    G14,
    GateC,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct IndividualWorkFaultV1 {
    pub version: u16,
    pub claim: Hash64,
    pub fault: Hash64,
    pub actor: WorkFaultActorV1,
    pub operator: Hash64,
    pub statement: Hash64,
    pub allocation: Hash64,
    pub responsibility_source: PalwBondKeyV2,
    pub liability_lot: u64,
}
/// This token identifies one exact native-funded duty. Settlement must still
/// check its retained native lot; it cannot use legacy collect-both-roles.
#[derive(Clone, Debug)]
pub struct VerifiedIndividualWorkFaultV1 {
    receipt: IndividualWorkFaultV1,
}
impl VerifiedIndividualWorkFaultV1 {
    pub fn receipt(&self) -> &IndividualWorkFaultV1 {
        &self.receipt
    }
}
fn approval_fault_scope(a: &MinimalProvisionalApprovalV1, fault: &VerifiedWorkFactsFaultV1) -> io::Result<()> {
    let r = fault.receipt();
    let source = CanonicalJobSourceV1 {
        network: a.network,
        profile: a.profile,
        registration_id: a.registration_id,
        claim: a.claim,
        work_key: a.work_key,
        original_block: a.original_block,
        execution_contract: a.execution_contract,
        model: a.model,
        four_roots: a.four_roots,
    };
    if a.version != VERSION || source != r.source || a.work != r.work {
        return Err(invalid("fault does not concern this native dual-approval accounting source"));
    }
    Ok(())
}
/// Authenticate a single signed full-replay obligation. The native dual
/// approval pins the assignment ID; its preimages pin the candidate and key.
pub fn attribute_replay_fault(
    state: &PalwChainStateV2,
    native: &VerifiedMinimalApprovalV1,
    set: &MinimalCandidateSetV1,
    allocation: &MinimalAllocationV1,
    signed: &[u8],
    fault: &VerifiedWorkFactsFaultV1,
) -> io::Result<VerifiedIndividualWorkFaultV1> {
    check_current_approval(state, native)?;
    attribute_replay_receipt(native.receipt(), set, allocation, signed, fault)
}
fn check_current_approval(state: &PalwChainStateV2, native: &VerifiedMinimalApprovalV1) -> io::Result<()> {
    let receipt = native.receipt();
    let current = state
        .verified_minimal_approval(receipt.claim)?
        .ok_or_else(|| invalid("work-fault approval is absent from the current selected state"))?;
    if current.receipt() != receipt {
        return Err(invalid("work-fault approval belongs to a different native branch"));
    }
    Ok(())
}
fn attribute_replay_receipt(
    accepted: &MinimalProvisionalApprovalV1,
    set: &MinimalCandidateSetV1,
    allocation: &MinimalAllocationV1,
    signed: &[u8],
    fault: &VerifiedWorkFactsFaultV1,
) -> io::Result<VerifiedIndividualWorkFaultV1> {
    approval_fault_scope(accepted, fault)?;
    set.validate()?;
    let i = allocation.role.index();
    if set.source.accounting_source() != fault.receipt.source
        || set.source.work != fault.receipt.work
        || allocation.id() != accepted.allocations[i]
        || allocation.candidate_set != set.id()
        || allocation.claim != accepted.claim
        || allocation.original_admission != accepted.original_admission
    {
        return Err(invalid("work-fault assignment preimages differ from native accepted responsibility"));
    }
    let candidate = set
        .candidates
        .iter()
        .find(|c| Some(c.panel_id) == allocation.selected())
        .ok_or_else(|| invalid("work-fault signer is not the assigned role"))?;
    let row = verify_approval(signed, &candidate.signing_key)?;
    if !row.matches_source(&set.source)
        || row.id() != accepted.approval_ids[i]
        || row.verdict != ReplayVerdictV1::Matches
        || row.role != allocation.role
        || row.allocation != allocation.id()
        || row.panel_id != candidate.panel_id
        || row.operator_id != candidate.operator_id
        || row.operator_id != accepted.operators[i + 1]
        || row.selected_position != allocation.position
        || allocation.responsibility_source != candidate.responsibility_source
    {
        return Err(invalid("objective fault does not match this individually signed replay duty"));
    }
    Ok(VerifiedIndividualWorkFaultV1 {
        receipt: IndividualWorkFaultV1 {
            version: VERSION,
            claim: accepted.claim,
            fault: fault.receipt.id(),
            actor: if i == 0 { WorkFaultActorV1::G14 } else { WorkFaultActorV1::GateC },
            operator: row.operator_id,
            statement: row.id(),
            allocation: allocation.id(),
            responsibility_source: allocation.responsibility_source,
            liability_lot: allocation.liability_lot,
        },
    })
}
/// Check the Original owner's CCU statement against its actual native Miner
/// hold. Each actor is verified independently; this never charges a replayer.
pub fn attribute_miner_fault(
    state: &PalwChainStateV2,
    native: &VerifiedMinimalApprovalV1,
    registration_context: &[u8],
    signed: &[u8],
    fault: &VerifiedWorkFactsFaultV1,
) -> io::Result<VerifiedIndividualWorkFaultV1> {
    check_current_approval(state, native)?;
    let accepted = native.receipt();
    approval_fault_scope(accepted, fault)?;
    let registration = crate::palw_tb1::exec_registration::ExecRegistration::inspect_context(registration_context)
        .map_err(|_| invalid("CCU responsibility lacks its actual registered owner"))?;
    if Hash64::from_bytes(registration.key) != accepted.registration_id || registration.class_id != accepted.model {
        return Err(invalid("Miner CCU key preimage differs from the accepted registration"));
    }
    let row = super::miner::verify_miner_work(signed, registration.owner)?;
    let s = fault.receipt.source;
    if row.version != VERSION
        || row.network != s.network
        || row.profile != s.profile
        || row.registration_id != s.registration_id
        || row.claim != s.claim
        || row.work_key != s.work_key
        || row.execution_contract != s.execution_contract
        || row.model != s.model
        || row.four_roots != s.four_roots
        || row.result_commitment != accepted.result_commitment
        || row.miner_operator != accepted.operators[0]
        || row.work != fault.receipt.work
    {
        return Err(invalid("Miner's own signature does not attest to the proven false facts"));
    }
    let (operator, actor, bond, lot) = state
        .qf1_miner_ccu_liability(s.claim)
        .map_err(|_| invalid("native Miner CCU liability is inconsistent"))?
        .ok_or_else(|| invalid("a legacy Miner hold cannot acquire CCU liability"))?;
    if operator != row.miner_operator
        || actor
            != crate::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(
                *registration.owner,
            ))
    {
        return Err(invalid("Miner CCU signer differs from the actual duty owner"));
    }
    Ok(VerifiedIndividualWorkFaultV1 {
        receipt: IndividualWorkFaultV1 {
            version: VERSION,
            claim: s.claim,
            fault: fault.receipt.id(),
            actor: WorkFaultActorV1::Miner,
            operator,
            statement: row.id(),
            allocation: Hash64::default(),
            responsibility_source: bond,
            liability_lot: lot,
        },
    })
}
crate::palw_native_resource_v1::native_enum!(WorkFactsFaultKindV1;TerminalFacts,InvalidTerminal,PrematureEos,RoutingIndices);
crate::palw_native_resource_v1::native_enum!(WorkFaultActorV1;Miner,G14,GateC);
crate::palw_native_resource_v1::native_struct!(WorkFactsFaultReceiptV1;version,source,work,evidence,kind);
crate::palw_native_resource_v1::native_struct!(IndividualWorkFaultV1;version,claim,fault,actor,operator,statement,allocation,responsibility_source,liability_lot);
#[cfg(test)]
mod tests;
