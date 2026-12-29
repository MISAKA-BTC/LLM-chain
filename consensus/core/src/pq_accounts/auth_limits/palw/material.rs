//! Borrowed authentication shapes corresponding to palw_validate's
//! execution, class_registration and kernel_material arms. Validating the
//! selected bond, provider set, finality and applicability stays there.
use super::{SIG, Usage, collection, count, invalid, seats, take};
use crate::{
    palw_material_release_recovery_v2::{PalwMaterialRecoveryActionV2, PalwMaterialRecoveryTermsV2},
    palw_monetary_material_v1::{
        PALW_MONETARY_MATERIAL_MAX_PROVIDERS_V1 as PROVIDERS, PalwMonetaryMaterialActionV1, PalwMonetaryMaterialTermsV1,
    },
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
    palw_work_slice_v2::{PALW_EXEC_ORIGIN_HEADER_MAX_BYTES_V1, PALW_EXEC_V2_MAX_EXTRA_EXECUTORS},
};
use std::io;

const BOND: usize = 64 + 4;

// Skip the existing typed Borsh fields without allocating their vectors.
// Only use this for frames known to have no inner authorizations.
pub(super) fn skip<T: NativeWireScanV1>(body: &mut &[u8]) -> io::Result<()> {
    let mut reader = NativeWireReaderV1::new(*body, body.len() as u64);
    T::scan_native_wire_v1(&mut reader).map_err(|_| invalid())?;
    *body = reader.into_inner();
    Ok(())
}

pub(super) fn signature(body: &mut &[u8]) -> io::Result<()> {
    if collection(body, 1)? != SIG {
        return Err(invalid());
    }
    Ok(())
}

fn providers(body: &mut &[u8], fields: usize) -> io::Result<usize> {
    let n = count(body, u32::from_le_bytes)?;
    if !(2..=PROVIDERS).contains(&n) {
        return Err(invalid());
    }
    for _ in 0..n {
        take(body, fields)?;
        signature(body)?;
    }
    Ok(n)
}

fn offers(body: &mut &[u8], replacement: bool) -> io::Result<usize> {
    if replacement {
        take(body, 2 * 64 + 8)?;
    }
    skip::<PalwMonetaryMaterialTermsV1>(body)?;
    providers(body, BOND + 2 * 8)
}

// Number of checks in addition to the action signer. Each fee, recovery
// and service consent counts separately even for the same provider.
fn recovery(body: &mut &[u8]) -> io::Result<usize> {
    let variant = *body.first().ok_or_else(invalid)?;
    match variant {
        2 | 3 | 5 => {
            skip::<PalwMaterialRecoveryActionV2>(body)?;
            return Ok(0);
        }
        0 => {
            take(body, 1)?;
            skip::<PalwMaterialRecoveryTermsV2>(body)?;
            return providers(body, BOND);
        }
        1 | 4 | 6 => {}
        _ => return Err(invalid()),
    }
    take(body, 1)?;
    let n = if variant == 4 {
        let n = offers(body, false)?;
        skip::<PalwMaterialRecoveryTermsV2>(body)?;
        n
    } else {
        // ReplaceBeforeV4 prepends the signed admission deadline.
        take(body, if variant == 6 { 8 + 64 } else { 64 })?;
        offers(body, true)?
    };
    if providers(body, BOND)? != n {
        return Err(invalid());
    }
    signature(body)?; // independent sponsor for the wrapped service
    Ok(2 * n + 1)
}

fn action(body: &mut &[u8]) -> io::Result<usize> {
    let variant = *body.first().ok_or_else(invalid)?;
    let embedded = match variant {
        0..=5 | 8 => {
            skip::<PalwMonetaryMaterialActionV1>(body)?;
            0
        }
        6 => {
            // The release worker supplies the sponsor identifier but no
            // signature. The selected tail and finality authorize release.
            skip::<PalwMonetaryMaterialActionV1>(body)?;
            take(body, BOND)?;
            if collection(body, 1)? != 0 {
                return Err(invalid());
            }
            return Ok(0);
        }
        7 => {
            take(body, 1)?;
            recovery(body)?
        }
        9 | 10 => {
            take(body, if variant == 10 { 1 + 64 + 8 } else { 1 })?;
            take(body, 64)?; // fee ruleset
            let n = offers(body, false)?;
            if providers(body, 0)? != n {
                return Err(invalid());
            }
            2 * n
        }
        _ => return Err(invalid()),
    };
    take(body, BOND)?;
    signature(body)?;
    Ok(embedded + 1)
}

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    let checks = match tag {
        16 => {
            // The executor key is carried by the derivation itself.
            if take(&mut body, 2)? != crate::palw_derived_v1::PALW_DERIVED_V1_VERSION.to_le_bytes() {
                return Err(invalid());
            }
            take(&mut body, 5 * 64)?;
            if take(&mut body, 2)? == [0; 2] {
                return Err(invalid());
            }
            take(&mut body, 2 * 64)?;
            if take(&mut body, 8)? == [0; 8] || collection(&mut body, 1)? != super::KEY {
                return Err(invalid());
            }
            signature(&mut body)?;
            1
        }
        130 => {
            take(&mut body, 4 * 64 + 4 + 8)?;
            let n = collection(&mut body, 8)?;
            if !(2..=crate::palw_exec_v2::PALW_EXEC_V2_MAX_SLICES_PER_ROOT as usize + 1).contains(&n) {
                return Err(invalid());
            }
            take(&mut body, 3 * 64)?;
            if collection(&mut body, BOND)? > PALW_EXEC_V2_MAX_EXTRA_EXECUTORS {
                return Err(invalid());
            }
            take(&mut body, 8)?;
            signature(&mut body)?;
            1
        }
        131 => {
            take(&mut body, 64)?;
            if !(1..=PALW_EXEC_ORIGIN_HEADER_MAX_BYTES_V1).contains(&collection(&mut body, 1)?) {
                return Err(invalid());
            }
            0
        }
        150..=153 => {
            if tag == 153 {
                take(&mut body, 64 + BOND)?;
            } else {
                skip::<crate::palw_provider_court_v1::ProviderSubjectV1>(&mut body)?;
                if tag == 150 {
                    take(&mut body, 16 + BOND)?;
                } else {
                    take(&mut body, BOND)?;
                    skip::<crate::palw_public_material_v1::PublicUnitV1>(&mut body)?;
                    if tag == 151 {
                        take(&mut body, 8 + BOND)?;
                    } else {
                        skip::<crate::palw_public_material_v1::PublicUnitAnswerV1>(&mut body)?;
                    }
                }
            }
            signature(&mut body)?;
            1
        }
        164 => {
            skip::<crate::palw_class_semantics_v1::PalwClassSemanticsDeclarationV1>(&mut body)?;
            signature(&mut body)?;
            1
        }
        240 | 241 => {
            let n = offers(&mut body, tag == 241)?;
            signature(&mut body)?;
            n + 1
        }
        242 => action(&mut body)?,
        // The four direct palw_validate arms each authorize the complete
        // object once. A receipt, opening or slot reference is not a signer.
        246 => {
            take(&mut body, BOND)?;
            skip::<crate::palw_source_bootstrap_v1::PalwSourceBootstrapActionV1>(&mut body)?;
            signature(&mut body)?;
            1
        }
        247 => {
            use crate::palw_routed_material_v2::{PalwRoutedMaterialReceiptV2, PalwRoutedMaterialTargetV2};
            take(&mut body, 2 + 64 + BOND)?;
            skip::<PalwRoutedMaterialTargetV2>(&mut body)?;
            skip::<crate::palw_step_refute::routing_v2::PalwRoutedStepRefutationV2>(&mut body)?;
            skip::<Option<PalwRoutedMaterialReceiptV2>>(&mut body)?;
            signature(&mut body)?;
            1
        }
        248 => {
            skip::<crate::palw_reader_router_v2::PalwReaderRouterDeclarationV2>(&mut body)?;
            signature(&mut body)?;
            1
        }
        249 => {
            take(&mut body, 2 + 3 * 64 + 2 * BOND + 8)?;
            skip::<crate::palw_step_refute::routing_v2::PalwRoutedStepRefutationV2>(&mut body)?;
            skip::<Vec<crate::palw_artifact::PalwArtifactOpeningV1>>(&mut body)?;
            signature(&mut body)?;
            1
        }
        _ => return Err(invalid()),
    };
    if !body.is_empty() {
        return Err(invalid());
    }
    if checks == 0 { Ok(Usage::default()) } else { seats(checks) }
}

#[cfg(test)]
mod tests;
