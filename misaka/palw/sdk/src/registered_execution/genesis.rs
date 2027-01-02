//! Registered FastJobs can carry a genesis work ID in the accepted-model
//! slot. A current vote must never stand in for that original work ID.
use super::*;

fn matches_original(
    retained: Hash64,
    accepted: Hash64,
    has_vote: bool,
    expected: [Hash64; 4],
    observed: [Hash64; 4],
) -> io::Result<bool> {
    if retained != accepted {
        return Ok(false);
    }
    if has_vote || expected != observed {
        return Err(invalid("ContractBindingMismatch: genesis work differs from the signed EXEC model"));
    }
    Ok(true)
}

pub(super) fn inspect(
    params: &Params,
    state: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    accepted: Hash64,
    descriptor: Hash64,
    evaluated: u64,
) -> io::Result<Option<(Value, bool)>> {
    if let Some(m) = params.isolated_genesis_model(registration.class_id) {
        if m.accepted != accepted || m.tokenizer != registration.tokenizer || m.artifact != registration.model_root
            || m.descriptor != descriptor || state.common_admission_decision(accepted).is_some() {
            return Err(invalid("ContractBindingMismatch: wrong W15 model source"));
        }
        let active = state.paid_model_input_at(params, m.model, evaluated)? == Some((accepted, descriptor));
        return Ok(Some((json!({"kind":"isolated-genesis-v1","id":accepted,"model":m.model,
            "artifact":m.artifact,"descriptor":descriptor,"tokenizer":m.tokenizer,
            "registrationRef":m.registration,"activationDaa":m.from.to_string(),"eligible":active}), active)));
    }
    if registration.fast_final.is_none() {
        return Ok(None);
    }
    let model = registration.class_id;
    let Some(row) = state.genesis_work(model)? else { return Ok(None) };
    let m = &row.model;
    if !matches_original(
        row.id(),
        accepted,
        state.common_admission_decision(accepted).is_some(),
        [model, registration.model_root, descriptor, registration.tokenizer],
        [m.model, m.artifact, m.descriptor, m.tokenizer],
    )? {
        return Ok(None);
    }
    // Use the same check as FastJob intake. The retained row alone does
    // not establish eligibility after a stop, a reorg or a profile change.
    let selected = state.verified_model_work(params, model, accepted, evaluated)?;
    if selected.as_ref().is_some_and(|work| {
        work.decision() != accepted || work.model() != m || work.generation() != 1 || evaluated < row.activation_daa
    }) {
        return Err(invalid("genesis work and selected model version disagree"));
    }
    let active = selected.is_some();
    Ok(Some((
        json!({
            "kind":"genesis-work-v1","id":accepted,"model":model,"artifact":m.artifact,
            "descriptor":m.descriptor,"tokenizer":m.tokenizer,"registrationRef":row.registration,
            "kernel":m.kernel_contract,"activationDaa":row.activation_daa.to_string(),
            "eligible":active,"modelVersion":selected.as_ref().map(|work|work.model_version()),
            "modelGeneration":selected.as_ref().map(|work|work.generation().to_string())
        }),
        active,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genesis_work_requires_the_original_reference_and_cannot_double_as_a_vote() {
        let h = Hash64::from_u64_word;
        let expected = [h(1), h(2), h(3), h(4)];
        assert!(matches_original(h(5), h(5), false, expected, expected).unwrap());
        assert!(!matches_original(h(5), h(6), true, expected, expected).unwrap());
        assert!(matches_original(h(5), h(5), true, expected, expected).is_err());
        for index in 0..4 {
            let mut changed = expected;
            changed[index] = h(7);
            assert!(matches_original(h(5), h(5), false, expected, changed).is_err());
        }
    }
}
