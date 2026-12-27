//! Selected Original and Court review for ordinary paid clients. No fee input
//! selection or signing. The caller must recheck the selected tip and clock.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::{PalwChainStateV2, Qf1CourtOutcome},
    palw_tb1::panel_material::{OriginalMaterial, PublicMaterialTerms, PublicOpening},
};
use serde_json::{Value, json};
pub mod reporter;
use std::io;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Return the payload and Original reference as one indivisible quote. The
/// native selector may substitute a required trace parent, deduplicate pending
/// positions, or truncate to the funded prefix. An empty quote cannot be funded.
pub fn retained_request(
    params: &Params,
    state: &PalwChainStateV2,
    claim: Hash64,
    original: &Block,
    daa: u64,
    openings: &[PublicOpening],
) -> io::Result<Option<[Vec<u8>; 2]>> {
    let point = state.last_point().ok_or_else(|| invalid("missing selected Court state"))?;
    if !params.palw_final_material_validation_at(daa)
        || params.palw_tb1_panel_policy_at(daa).is_none()
        || state.qf1_deadlines(claim).is_none()
        || !state.qf1_filing_open_at(claim, daa)
        || state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::Refuted)
    {
        return Ok(None);
    }
    let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let terms =
        PublicMaterialTerms::selected(state, chain.as_bytes(), claim).ok_or_else(|| invalid("missing public materials contract"))?;
    let material = OriginalMaterial::from_accepted(original, terms.original_block)
        .map_err(|_| invalid("Original does not match the selected receipt"))?
        .ok_or_else(|| invalid("missing Original commitments"))?;
    material.request_terms(terms.original_block, claim).ok_or_else(|| invalid("Original belongs to another Claim"))?;
    Ok(material.quote_openings(state, &terms, point.block, daa, openings))
}

fn matches_quote(claim: Hash64, positions: &[PublicOpening], reference: &[u8], quote: Option<[Vec<u8>; 2]>) -> bool {
    quote.is_some_and(|[packet, expected]| {
        reference == expected.as_slice() && PublicOpening::read_retained_batch(claim, &packet).as_deref() == Some(positions)
    })
}

/// Recheck every charged coordinate on the live branch. Never replace a signed
/// request by a shortened or overlapping quote, even for the same Claim.
pub fn retained_request_eligible(
    params: &Params,
    state: &PalwChainStateV2,
    claim: Hash64,
    original: &Block,
    daa: u64,
    packet: &[u8],
    reference: &[u8],
) -> io::Result<bool> {
    let openings = PublicOpening::read_retained_batch(claim, packet).ok_or_else(|| invalid("invalid retained material request"))?;
    Ok(matches_quote(claim, &openings, reference, retained_request(params, state, claim, original, daa, &openings)?))
}

/// Receipts for this exact Claim in a single selected state. Missing recovery,
/// a zero debit, a finder reserve and its actual distribution are distinct.
pub fn selected_court(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Value> {
    let window = state.fast_court_window(claim)?;
    let mut recoveries = Vec::new();
    for (role, id) in [
        ("miner", state.qf1_bmr1_offence(claim, false)),
        ("panel", state.qf1_bmr1_offence(claim, true)),
        ("supplier", state.qf1_supplier_liability(claim).map(|row| row.0)),
    ] {
        if let Some(offence) = id
            && let Some(receipt) = state.qf1_bmr1_recovery(offence)
        {
            if receipt.claim != claim {
                return Err(invalid("Court recovery belongs to another Claim"));
            }
            recoveries.push(json!({"role": role, "offence": offence, "receipt": receipt, "distribution": reporter::distribution(state, claim, offence, 0)?}));
        }
    }
    let work_fault = if let Some(fault) = state.minimal_work_fault(claim)? {
        let decision = state.minimal_work_fault_decision(claim)?.ok_or_else(|| invalid("missing work fault decision"))?;
        // The native reader replays the evidence and checks each individual
        // attribution against the consumed offence and its actual debit.
        for offence in state.minimal_work_fault_offences(claim)? {
            let receipt = state.qf1_bmr1_recovery(offence).ok_or_else(|| invalid("missing work fault recovery"))?;
            if receipt.claim != claim || receipt.decision != decision.block || receipt.case != fault.id() {
                return Err(invalid("work fault and collection differ"));
            }
            recoveries.push(json!({"role":"minimalWork", "offence":offence, "receipt":receipt, "distribution": reporter::distribution(state, claim, offence, 0)?}));
        }
        Some(json!({"id":fault.id(),"evidence":fault.evidence,"kind":format!("{:?}",fault.kind),
            "decisionBlock":decision.block,"decisionDaa":decision.daa_score}))
    } else {
        None
    };
    Ok(json!({
        "claim":claim, "fastCourtWindow":window,
        "filingEndExclusiveDaa": if window.is_none() {state.qf1_filing_end(claim)} else {None},
        "terminal":state.fast_final_court_terminal(claim)?,
        "payloadPins":state.fast_payload_pins(claim)?,
        "payloadRelease":state.fast_final_payload_release(claim)?,
        "minimalWorkFault":work_fault,"recoveries":recoveries,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_qf1::TreeKind;

    #[test]
    fn recheck_rejects_shared_prefix_resolved_parent_and_changed_reference() {
        let claim = Hash64::from_bytes([3; 64]);
        let at = |tile| PublicOpening { tree: TreeKind::Trace, index: 7, tile };
        let wanted = [at(Some(0)), at(Some(1))];
        let quote = |positions: &[PublicOpening]| Some([PublicOpening::retained_batch(claim, positions).unwrap(), vec![8]]);
        assert!(matches_quote(claim, &wanted, &[8], quote(&wanted)));
        assert!(!matches_quote(claim, &wanted, &[8], quote(&wanted[..1])));
        assert!(!matches_quote(claim, &wanted, &[8], quote(&[at(None)])));
        assert!(!matches_quote(claim, &wanted, &[7], quote(&wanted)));
        assert!(!matches_quote(claim, &wanted, &[8], None));
    }
}
