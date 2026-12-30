use super::*;
use crate::{
    mldsa87_primitives::MLDSA87_PUBKEY_LEN as KEY,
    palw_court_family_supplier_v1::{FamilySupplierRoleV1 as Role, FamilySupplierTermsV1, SignedFamilySupplierV1},
    palw_court_original_escrow_v1::{FundingConsentV1, FundingTermsV1},
    palw_tir_funded_original_envelope_v1::PALW_TIR_FUNDED_ORIGINAL_MAGIC_V1 as TFO1,
    palw_tir_funded_original_envelope_v2::{MAGIC as TFO2, PalwTirFundedOriginalEnvelopeV2},
    palw_tir_funded_original_envelope_v3::PalwTirFundedOriginalEnvelopeV3 as Public,
};
use misaka_palw_positive_contract::public_one_honest::{ManifestV1, SignedPublicOriginalV1};

// Structural fixtures. A valid resource quote conveys neither funded
// output ownership nor current permission to admit the original.
fn funded(version: u16, literal: Vec<u8>) -> Vec<u8> {
    let terms = FundingTermsV1 { version: 1, ..empty() };
    let consent = FundingConsentV1 { terms, signature: vec![11; SIG] };
    raw(TFO1, &(version, literal, consent, vec![12u8; KEY]))
}
fn family(wire: u16, roles: usize, equal: bool, history: bool) -> PalwTirFundedOriginalEnvelopeV2 {
    let list = [Role::ParameterAndPrompt, Role::SemanticTable, Role::TokenizerArtifact, Role::PrefixGeneratedSelectionAndStop];
    PalwTirFundedOriginalEnvelopeV2 {
        version: wire,
        funded_original: funded(1, tfp(history)),
        suppliers: list
            .into_iter()
            .take(roles)
            .map(|role| SignedFamilySupplierV1 {
                terms: FamilySupplierTermsV1 { role, version: 1, ..empty() },
                supplier_signature: vec![13; SIG],
                sponsor_signature: vec![if equal { 13 } else { 14 }; SIG],
            })
            .collect(),
        semantic_table: Some(vec![4; 16]),
    }
}
#[test]
fn funded_original_pays_rent_preparation_both_actor_reads_and_exact_payer_widths() {
    for (history, expected) in [(false, 9), (true, 13)] {
        let bytes = funded(1, tfp(history));
        assert_eq!(price(&bytes).unwrap(), Scheme::MlDsa87.cost().times(expected).unwrap());
        let with_answer = answer::palw_fp_answer_envelope_encode_v1(&bytes, &[2]);
        assert_eq!(price(&with_answer).unwrap(), price(&bytes).unwrap());
        for pos in [bytes.len() - KEY - 4, bytes.len() - KEY - SIG - 8] {
            let mut malformed = bytes.clone();
            malformed[pos..pos + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(price(&malformed).is_err());
        }
        assert!(price(&bytes[..bytes.len() - 1]).is_err());
        assert!(price(&[bytes.as_slice(), &[1]].concat()).is_err());
    }
    for inner in [plain(), hfp(true), funded(1, tfp(false))] {
        assert!(price(&funded(1, inner)).is_err());
    }
}

#[test]
fn funded_family_aliases_keep_two_checks_per_role_and_reopen_consumed_prefix_once() {
    for wire in [2, 3] {
        for equal in [false, true] {
            let bytes = raw(TFO2, &family(wire, 2, equal, false));
            assert_eq!(price(&bytes).unwrap().checks, 7);
            let nested = fpr(answer::palw_fp_answer_envelope_encode_v1(&bytes, &[1]), 0, true);
            assert_eq!(price(&nested).unwrap().checks, 11);
            assert_eq!(native_static(&carrier(nested.clone(), 1)).unwrap().checks, 12);
            assert!(native_static(&carrier(nested, 8)).is_err());
        }
        assert_eq!(price(&raw(TFO2, &family(wire, 4, true, false))).unwrap().checks, 11);
        assert_eq!(price(&raw(TFO2, &family(wire, 3, true, true))).unwrap().checks, 10);
        assert!(price(&raw(TFO2, &family(wire, 0, true, false))).is_err());
        let mut duplicate = family(wire, 2, true, false);
        duplicate.suppliers[1].terms.role = Role::ParameterAndPrompt;
        assert!(price(&raw(TFO2, &duplicate)).is_err());
    }
    let mut alias = family(3, 1, true, false);
    alias.semantic_table = None;
    let mut body = raw(TFO2, &alias);
    let last = body.len() - 2;
    body[last] = 2;
    assert!(price(&body).is_err());
    body[last] = 1;
    body.pop();
    body.extend(borsh::to_vec(&alias.suppliers[0].supplier_signature).unwrap());
    body.push(0);
    assert!(price(&body).is_err());
    body[last + 5] ^= 1;
    assert_eq!(price(&body).unwrap().checks, 5);
}

#[test]
fn history_family_capacity_preserves_both_alias_checks_and_the_actual_inputs() {
    use crate::pq_accounts::auth_limits::{TX_MAX, palw::free_prompt::HISTORY_FAMILY_CHECKS};
    let ml = Scheme::MlDsa87.cost();
    assert_eq!(HISTORY_FAMILY_CHECKS, 12);
    for wire in [2, 3] {
        for aliases in [false, true] {
            for roles in 1..=4 {
                let payload = raw(TFO2, &family(wire, roles, aliases, true));
                let checks = HISTORY_FAMILY_CHECKS - 2 * (4 - roles as u64);
                for inputs in 1..=4 {
                    let usage = ml.times(checks + u64::from(inputs)).unwrap();
                    let tx = carrier(payload.clone(), inputs);
                    let mut draft = tx.clone();
                    for input in &mut draft.inputs {
                        input.signature_script.clear();
                    }
                    let mut plan = Block::default();
                    let mut archive = Block::default();
                    assert_eq!(plan.reserve_family_plan(true, roles, None, Some(&draft.inputs)).is_ok(), usage.fits(TX_MAX));
                    assert_eq!(archive.reserve_archive_draft(&draft, None).is_ok(), usage.fits(TX_MAX));
                    let mut block = Block::default();
                    assert_eq!(native_static(&tx).ok(), usage.fits(TX_MAX).then_some(usage));
                    assert_eq!(block.reserve_native(&tx).is_ok(), usage.fits(TX_MAX));
                    assert_eq!(block.used(), if usage.fits(TX_MAX) { usage } else { Default::default() });
                    assert_eq!(plan.used(), block.used());
                    assert_eq!(archive.used(), block.used());
                }
            }
        }
    }
}

#[test]
fn unpaired_family_reads_pay_the_old_price_and_keep_failed_read_debits() {
    use crate::pq_accounts::auth_limits::{rechecks::unpaired_family_read, with_selected_fold};
    let full = carrier(fpr(raw(TFO2, &family(3, 4, true, true)), 1, true), 1);
    let small = carrier(raw(TFO2, &family(3, 4, true, true)), 1);
    let ml = Scheme::MlDsa87.cost();
    let mut block = Block::default();
    block.reserve_native(&full).unwrap();
    assert_eq!(block.used(), ml.times(18).unwrap());
    assert!(with_selected_fold(Some(&mut block), || unpaired_family_read(&full, true)).is_err());
    assert_eq!(block.used(), ml.times(18).unwrap());
    block.reserve_native(&small).unwrap();
    for valid in [true, true, true, true, false] {
        let checked = with_selected_fold(Some(&mut block), || {
            unpaired_family_read(&small, true).unwrap();
            valid
        }).unwrap();
        assert_eq!(checked, valid);
    }
    assert_eq!(block.used(), ml.times(36).unwrap());
}

#[test]
fn unpaired_reexport_shares_the_pledge_fallback_ceiling() {
    use crate::pq_accounts::auth_limits::{rechecks::unpaired_export_read, with_selected_fold};
    let mut block = Block::default();
    // 3 approvals, 8 role checks, 1 export and 1 input, plus two
    // unpaired source checks and a live export recheck.
    let small = carrier(fpr(raw(TFO2, &family(3, 4, true, false)), 1, false), 1);
    block.reserve_native(&small).unwrap();
    with_selected_fold(Some(&mut block), || unpaired_export_read(&small, false, 1)).unwrap().unwrap();
    assert_eq!(block.used(), Scheme::MlDsa87.cost().times(14).unwrap());
    let over = carrier(fpr(raw(TFO2, &family(3, 4, true, true)), 1, false), 1);
    block.reserve_native(&over).unwrap();
    assert!(with_selected_fold(Some(&mut block), || unpaired_export_read(&over, true, 1)).is_err());
    assert_eq!(block.used(), Scheme::MlDsa87.cost().times(28).unwrap());
}

#[test]
fn supplier_plan_archive_draft_and_signed_family_agree_at_capacity() {
    for wire in [2, 3] {
        for (history, roles, exports, consumed) in
            [(true, 4, 5, false), (false, 4, 2, true), (true, 3, 3, true), (true, 4, 1, true)]
        {
            let inner = answer::palw_fp_answer_envelope_encode_v1(&raw(TFO2, &family(wire, roles, true, history)), &[1]);
            let wrapped = (exports > 0 || consumed).then(|| fpr(inner.clone(), exports, consumed));
            let prefix =
                wrapped.as_ref().map(|bytes| borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&bytes[4..]).unwrap());
            let payload = wrapped.unwrap_or_else(|| inner.clone());
            for inputs in [1, 2] {
                let signed = carrier(payload.clone(), inputs);
                let expected = (inputs == 1).then(|| Scheme::MlDsa87.cost().times(18).unwrap());
                assert_eq!(native_static(&signed).ok(), expected);
                let mut draft = signed.clone();
                for input in &mut draft.inputs {
                    input.signature_script.clear();
                }
                assert!(native_static(&draft).is_err());
                let mut plan = Block::default();
                assert_eq!(plan.reserve_family_plan(history, roles, prefix.as_ref(), Some(&draft.inputs)).is_ok(), expected.is_some());
                assert_eq!(plan.used(), expected.unwrap_or_default());
                // Attaching the signed Prefix to the same draft cannot
                // add a second use, or erase the original export checks.
                for bytes in [&inner, &payload] {
                    draft.payload = bytes.clone();
                    let mut archive = Block::default();
                    assert_eq!(archive.reserve_archive_draft(&draft, prefix.as_ref()).is_ok(), expected.is_some());
                    assert_eq!(archive.used(), plan.used());
                }
            }
        }
    }
}

#[test]
fn required_family_use_is_charged_once_in_the_literal_or_detached_archive() {
    for wire in [2, 3] {
        for roles in [2, 4] {
            let inner = answer::palw_fp_answer_envelope_encode_v1(&raw(TFO2, &family(wire, roles, true, true)), &[1]);
            let bare = carrier(inner.clone(), 1);
            let export = carrier(fpr(inner.clone(), 1, false), 1);
            let actual = carrier(fpr(inner, 0, true), 1);
            let detached = borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&actual.payload[4..]).unwrap();
            let mut meter = Block::default();
            assert!(meter.reserve_archive_draft_for_family(&bare, None, true).is_err());
            assert!(meter.reserve_archive_draft_for_family(&export, None, true).is_err());
            assert_eq!(meter.used(), Default::default());
            assert!(meter.reserve_archive_draft_for_family(&bare, None, false).is_ok());
            for (tx, proposal) in [(&actual, None), (&actual, Some(&detached)), (&bare, Some(&detached))] {
                let mut meter = Block::default();
                meter.reserve_archive_draft_for_family(tx, proposal, true).unwrap();
                assert_eq!(meter.used(), native_static(&actual).unwrap_or_default());
            }
        }
    }
}

#[test]
fn four_role_history_with_prefix_use_fits_one_payer_and_reselects_after_excess() {
    use crate::{palw_class_semantics_v1::PalwClassSemanticsV1, palw_freeprompt_v3::PalwFpJobTailV1};
    let table = PalwClassSemanticsV1 { token_table_root: Some(Hash64::from_u64_word(1)), ..empty() };
    let tokenizer = PalwClassSemanticsV1 { raw_tokenizer_bytes: Some(1), ..table.clone() };
    let prefix = PalwFpJobTailV1::Prefix(crate::palw_freeprompt_v3::PalwFpPrefixStateV1 {
        state_root: Hash64::from_u64_word(2),
        prefix_tokens: 1,
        class_id: Hash64::from_u64_word(3),
    });
    let full = Role::original_roles(Some(&tokenizer), Some(&prefix)).collect::<Vec<_>>();
    assert_eq!(full, [Role::ParameterAndPrompt, Role::SemanticTable, Role::TokenizerArtifact, Role::PrefixGeneratedSelectionAndStop]);
    let small = Role::original_roles(Some(&tokenizer), None).count();
    assert_eq!(small, 3);
    let mut draft = carrier(raw(TFO2, &family(3, full.len(), true, true)), 2);
    for input in &mut draft.inputs {
        input.signature_script.clear();
    }
    let usage = fpr(draft.payload.clone(), 1, true);
    // The same remaining unit can buy a second payer signature instead.
    let two = carrier(fpr(draft.payload.clone(), 0, true), 2);
    assert_eq!(native_static(&two).unwrap(), Scheme::MlDsa87.cost().times(18).unwrap());
    let excess = carrier(fpr(draft.payload.clone(), 2, true), 1);
    assert!(native_static(&excess).is_err());
    let provenance = borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&usage[4..]).unwrap();
    let mut after = Block::default();
    assert!(after.reserve_family_plan(true, full.len(), Some(&provenance), Some(&draft.inputs)).is_err());
    assert_eq!(after.used(), Default::default());
    after.reserve_family_plan(true, small, None, Some(&draft.inputs[..1])).unwrap();
    assert_eq!(after.used(), Scheme::MlDsa87.cost().times(11).unwrap());
    for inputs in [None, Some(&draft.inputs[..1])] {
        let mut plan = Block::default();
        plan.reserve_family_plan(true, full.len(), Some(&provenance), inputs).unwrap();
        assert_eq!(plan.used(), Scheme::MlDsa87.cost().times(18).unwrap());
    }
}

#[test]
fn family_plan_preserves_payer_shape_and_rejects_missing_or_conflicting_inputs() {
    let mut plan = Block::default();
    assert!(plan.reserve_family_plan(true, 5, None, None).is_err());
    assert!(plan.reserve_family_plan(false, 1, None, Some(&[])).is_err());
    let raw_use = fpr(raw(TFO2, &family(3, 4, true, true)), 1, true);
    let consumed = borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&raw_use[4..]).unwrap();
    plan.reserve_family_plan(true, 4, Some(&consumed), None).unwrap();
    assert_eq!(plan.used(), Scheme::MlDsa87.cost().times(18).unwrap());
    for roles in [2, 3] {
        let mut signed = carrier(fpr(raw(TFO2, &family(3, roles, true, true)), 1, true), 1);
        let proposal = borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&signed.payload[4..]).unwrap();
        signed.inputs[0].signature_script.resize(crate::pq_accounts::native::MAX_WITNESS_BYTES, 0);
        signed.inputs[0].sig_op_count = 2;
        let expected = native_static(&signed).ok();
        assert_eq!(expected.is_some(), roles == 2);
        let mut draft = signed;
        draft.inputs[0].signature_script.clear();
        let mut plan = Block::default();
        assert_eq!(plan.reserve_family_plan(true, roles, Some(&proposal), Some(&draft.inputs)).is_ok(), expected.is_some());
        assert_eq!(plan.used(), expected.unwrap_or_default());
        for count in [0, 3] {
            draft.inputs[0].sig_op_count = count;
            assert!(plan.reserve_archive_draft(&draft, None).is_err());
            assert_eq!(plan.used(), expected.unwrap_or_default());
        }
    }
    // All three malformed Prefix proposals would fit by count alone.
    let draft = carrier(raw(TFO2, &family(3, 1, true, false)), 1);
    let decode = |n| borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&fpr(draft.payload.clone(), n, false)[4..]).unwrap();
    let mut duplicate = decode(2);
    duplicate.exports[1].intent.ordinal = 0;
    let mut reversed = decode(2);
    reversed.exports.reverse();
    for bad in [decode(0), duplicate, reversed] {
        assert!(plan.reserve_family_plan(false, 1, Some(&bad), Some(&draft.inputs)).is_err());
        assert!(plan.reserve_archive_draft(&draft, Some(&bad)).is_err());
    }
    assert_eq!(plan.used(), Scheme::MlDsa87.cost().times(18).unwrap());
    let inner = raw(TFO2, &family(3, 1, true, false));
    let other = borsh::from_slice::<prefix::PalwPrefixDependencyEnvelopeV1>(&fpr(inner.clone(), 1, false)[4..]).unwrap();
    let draft = carrier(fpr(inner, 0, true), 1);
    assert!(native_static(&draft).is_ok());
    assert!(plan.reserve_archive_draft(&draft, Some(&other)).is_err());
    assert_eq!(plan.used(), Scheme::MlDsa87.cost().times(18).unwrap());
}

#[test]
fn selected_family_and_exec_trial_share_the_funded_body_and_internal_call_limit() {
    use crate::pq_accounts::auth_limits::{
        Declaration, SignedFields, SourceTotals, recheck_exec_signature, with_source_preparation,
    };
    let internal = Scheme::MlDsa87.cost();
    let bytes = [internal.checks, internal.auth_bytes, internal.units].repeat(2)
        .into_iter().flat_map(u64::to_le_bytes).collect::<Vec<_>>();
    let call = Declaration::read(SignedFields::InternalAndF003, &bytes).unwrap();
    let read = |meter: &mut Block| {
        with_source_preparation(Some(meter), || recheck_exec_signature(|| true))
    };
    for wire in [2, 3] {
        for (roles, history, inputs) in [(4, true, 1), (4, false, 3), (2, true, 5)] {
            let paid = carrier(fpr(raw(TFO2, &family(wire, roles, true, history)), u32::from(history), true), inputs);
            let mut prefix = Block::default();
            for _ in 0..16 {
                prefix.reserve_native(&paid).unwrap();
            }
            assert_eq!(prefix.used(), internal.times(288).unwrap());
            let mut selected = SourceTotals::default();
            assert!(selected.include(&prefix));
            let mut exec = Block::default();
            assert!(read(&mut exec).unwrap());
            let mut calls = Block::default();
            calls.reserve(Scheme::Falcon512.cost(), call).unwrap().finish().unwrap();

            for _ in 0..2 {
                let mut trial = selected;
                assert!(trial.include(&exec));
                assert!(trial.include(&calls));
                assert!(!trial.include(&exec));
                let mut replay = prefix.clone();
                assert!(read(&mut replay).unwrap());
                replay.reserve(Scheme::Falcon512.cost(), call).unwrap().finish().unwrap();
                assert!(read(&mut replay).is_err());
                // A second input on the full family fails its transaction
                // limit. It is never a valid optional group to be truncated.
                assert!(Block::default().reserve_native(&carrier(fpr(raw(TFO2, &family(wire, 4, true, true)), 1, true), 2)).is_err());
            }
        }
    }
}

#[test]
fn protected_original_requires_its_outer_contract_and_counts_both_companion_checks() {
    let header = empty::<PalwPublicTirBindingHeaderV1>();
    let tfp2 = raw(b"TFP2", &(1u16, plain(), header));
    let base = funded(2, tfp2.clone());
    let companion = [0; SignedPublicOriginalV1::WIRE_BYTES];
    let manifest = [0; ManifestV1::WIRE_BYTES as usize];
    assert!(price(&tfp2).is_err());
    assert!(price(&base).is_err());
    let legacy = funded(1, tfp(false));
    let dormant = Public::from_parts_v3(&legacy, b"x", &companion).unwrap().encode_v3().unwrap();
    assert!(price(&dormant).is_err());
    let old_manifest = Public::from_parts_with_manifest_v2(&legacy, b"x", &companion, &manifest, b"h").unwrap().encode_v3().unwrap();
    assert!(price(&old_manifest).is_err());
    for view in [
        Public::from_parts_protected_v3(&base, b"x", &companion, &manifest, b"h").unwrap(),
        Public::from_parts_relative_v4(&base, b"x", &companion, &manifest, b"h").unwrap(),
        Public::from_parts_segmented_v5(&base, b"PPS1\ns:128\nt:1:a", &companion, &manifest, b"h").unwrap(),
    ] {
        let bytes = view.encode_v3().unwrap();
        assert_eq!(price(&bytes).unwrap().checks, 4);
        assert!(price(&bytes[..bytes.len() - 1]).is_err());
        assert!(price(&[bytes.as_slice(), &[1]].concat()).is_err());
        let mut downgraded = bytes;
        downgraded[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(price(&downgraded).is_err());
    }
}
