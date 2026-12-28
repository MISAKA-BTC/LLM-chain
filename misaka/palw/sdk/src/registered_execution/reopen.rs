//! Read-only local capability check. No model fetch, key access or execution.
//! Use the signed context at opening, never the selected model's newer rule.
use super::{
    Context, ExecRegistration, ExecRegistrationProfile, PALW_TIR_CLASS_VERSION_V1, PalwChainStateV2, Params, Value, invalid, io,
    json, numerical_rule, observe,
};
use kaspa_consensus_core::{
    block::Block,
    palw_gc2::runtime::{Runtime, RuntimeError, reserve_input_workspace},
    palw_qf1::certified_hex64_program,
    palw_tir_class_v1::PalwTirClassV1,
    palw_tir_v1::palw_tir_prim_set_id_v1,
};

fn failure(reason: RuntimeError) -> &'static str {
    match reason {
        RuntimeError::Profile => "profileUnavailable",
        RuntimeError::Capacity => "workspaceUnavailable",
        RuntimeError::History => "programUnavailable",
        RuntimeError::Model => "decoderUnavailable",
        RuntimeError::Geometry => "geometryMismatch",
        _ => "bindingMismatch",
    }
}

fn reopen(
    params: &Params,
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    close: &Block,
    context: &[u8],
) -> Result<(u64, u64), &'static str> {
    let profile = params.isolated_gc2_profile_at(registration.open_daa).ok_or("profileUnavailable")?;
    let terms = registration.gc2_terms.ok_or("profileUnavailable")?;
    let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile else {
        return Err("decoderUnavailable");
    };
    let record = state.tir_class_v1(&registration.class_id).ok_or("programUnavailable")?;
    if numerical_rule(record.graph_ir_root, record.layout_digest) != terms.rule {
        return Err("classChanged");
    }
    if record.prim_set_id != palw_tir_prim_set_id_v1() {
        return Err("decoderUnavailable");
    }
    let (layout, base, frame) = certified_hex64_program(close, descriptor).map_err(|_| "disclosureUnavailable")?;
    let workspace =
        reserve_input_workspace(&record.program, layout, registration.job_tokens).map_err(|_| "workspaceUnavailable")?;
    let class = PalwTirClassV1 {
        version: PALW_TIR_CLASS_VERSION_V1,
        program: record.program.as_ref().clone(),
        layout: borsh::from_slice(layout).map_err(|_| "bindingMismatch")?,
        tokenizer_id: record.tokenizer_id,
    };
    if let Some(owner) = &workspace {
        owner.materialized_v1();
    }
    if class.layout_digest() != record.layout_digest {
        return Err("bindingMismatch");
    }
    let runtime = Runtime::open(profile, context, &class, base, frame).map_err(failure)?;
    Ok((runtime.required_trace_capacity(), runtime.winner_reserved_bytes().map_err(failure)?))
}

fn projection(result: Result<(u64, u64), &'static str>) -> Value {
    match result {
        Ok((leaves, bytes)) => json!({"status":"registeredDecoderOpened","requiredLeaves":leaves.to_string(),
            "reservedBytes":bytes.to_string(),"inferenceReplayed":false}),
        Err(status) => json!({"status":status,"inferenceReplayed":false}),
    }
}

/// The caller authenticates the close, slot and original context using the
/// selected receipt. A local diagnostic cannot replace the accepted contract
/// or stand in for observation of the remaining reservation.
pub fn observe_accepted(
    params: &Params,
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    close: &Block,
    context: &[u8],
) -> io::Result<Option<Value>> {
    let original = ExecRegistration::inspect_context(context).map_err(|_| invalid("invalid original EXEC context"))?;
    if original.key != registration.key || original.gc2_terms != registration.gc2_terms {
        return Err(invalid("original EXEC context changed before runtime inspection"));
    }
    let Some(mut report) = observe(params, state, &original, Context::Accepted)? else { return Ok(None) };
    let outcome = if report["contractStatus"] == "profileChecked" {
        reopen(params, state, &original, close, context)
    } else {
        Err("profileUnavailable")
    };
    report["nativeReopen"] = projection(outcome);
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_opening_is_neither_inference_nor_a_current_booking() {
        let checked = projection(Ok((71, u64::MAX)));
        assert_eq!(checked["reservedBytes"], u64::MAX.to_string());
        assert_eq!(checked["requiredLeaves"], "71");
        assert_eq!(checked["inferenceReplayed"], false);
        assert!(checked.get("retainedBytes").is_none());
        for (e, reason) in [
            (RuntimeError::Model, "decoderUnavailable"),
            (RuntimeError::Capacity, "workspaceUnavailable"),
            (RuntimeError::Profile, "profileUnavailable"),
            (RuntimeError::Binding, "bindingMismatch"),
            (RuntimeError::Geometry, "geometryMismatch"),
        ] {
            let missing = projection(Err(failure(e)));
            assert_eq!(missing["status"], reason);
            assert!(missing.get("requiredLeaves").is_none() && missing.get("reservedBytes").is_none());
            assert_eq!(missing["inferenceReplayed"], false);
        }
    }
}
