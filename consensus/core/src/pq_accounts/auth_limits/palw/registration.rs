//! The MAD2 disclosure, the subsequent lifecycle registration and an
//! optional signed expiry envelope have different authorization inputs.
use super::{
    PALW_LIFECYCLE_TX_VERSION_V2, Usage, collection, invalid,
    material::{signature, skip},
    seats, take,
};
use crate::{
    palw_canonical_ccu_v1::admission,
    palw_qf1::{decoder_spec::DecoderSpec, readout_court::MAX_PROGRAM_DISCLOSURE_BYTES},
    palw_state_v2::PalwPwuRuleV2,
    palw_tb1::mad2_admission::registration,
    palw_tir_class_v1::{PalwTirClassV1, PalwTirLayoutV1},
    palw_v2::PalwJobContextV2,
    pq_accounts::auth_limits::Block,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::io;

const BOND: usize = 64 + 4;

// Read only the regular, post-Genesis form. No allocations for a program,
// graph, canonical context or nested registration supplied by the carrier.
fn bought<'a>(tag: u8, body: &mut &'a [u8]) -> io::Result<&'a [u8]> {
    take(body, 2 * 64 + 8)?;
    skip::<PalwPwuRuleV2>(body)?;
    take(body, 16 + 2 + 8)?;
    match tag {
        3 if take(body, 1)? == [1] => {
            skip::<crate::palw_step::PalwShapeProfileV3>(body)?;
            skip::<PalwJobContextV2>(body)?;
        }
        61 => {
            skip::<PalwTirClassV1>(body)?;
            skip::<PalwJobContextV2>(body)?;
        }
        68 => skip::<crate::palw_gen_class_v1::PalwGenClassV1>(body)?,
        _ => return Err(invalid()),
    }
    let registrant = take(body, BOND)?;
    if registrant == [0; BOND] {
        return Err(invalid()); // palw_genesis_registrant_bond_v1
    }
    signature(body)?;
    Ok(registrant)
}

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    match tag {
        3 | 61 | 68 => {
            bought(tag, &mut body)?;
        }
        39 | 40 | 48 => {
            match tag {
                39 => {
                    take(&mut body, 64 + 4)?;
                }
                40 => {
                    take(&mut body, BOND + 64 + 4)?;
                    collection(&mut body, 4)?;
                }
                _ => {
                    take(&mut body, 64 + 8 + BOND)?;
                }
            }
            signature(&mut body)?;
        }
        108 => {
            let inner = take(&mut body, 1)?[0];
            // palw_lifecycle_objects_v2 excludes wrappers and generative
            // registrations here. The registration itself is not a vector.
            if !matches!(inner, 3 | 61) {
                return Err(invalid());
            }
            let registrant = bought(inner, &mut body)?;
            take(&mut body, 8 + 8 + 32)?;
            if take(&mut body, BOND)? != registrant {
                return Err(invalid());
            }
            signature(&mut body)?;
        }
        _ => return Err(invalid()),
    }
    if !body.is_empty() {
        return Err(invalid());
    }
    seats(if tag == 108 { 2 } else { 1 })
}

pub(super) fn disclosure(tag: &[u8; 8], mut body: &[u8]) -> io::Result<Option<Usage>> {
    match tag {
        registration::CANDIDATE_TAG => {
            if take(&mut body, 1)? != [61] {
                return Err(invalid());
            }
            return price(61, body).map(Some);
        }
        registration::HEX64_TAG if body.len() <= MAX_PROGRAM_DISCLOSURE_BYTES => {
            let (mut layout, base, mut frame) = registration::split_hex64_program(body).ok_or_else(invalid)?;
            skip::<PalwTirLayoutV1>(&mut layout)?;
            if !layout.is_empty() {
                return Err(invalid());
            }
            borsh::from_slice::<DecoderSpec>(base).map_err(|_| invalid())?;
            take(&mut frame, 64)?;
            for segment in 0..4 {
                let n = collection(&mut frame, 4)?;
                if segment == 1 && n != 16 {
                    return Err(invalid());
                }
            }
            if !frame.is_empty() {
                return Err(invalid());
            }
        }
        admission::TAG if body.len() <= 4096 => {
            skip::<admission::ModelWorkAdmissionV1>(&mut body)?;
            if !body.is_empty() {
                return Err(invalid());
            }
        }
        registration::HEX64_TAG | admission::TAG => return Err(invalid()),
        _ => return Ok(None),
    }
    // Digest, inventory, policy and BFT approval are checked at the
    // original opening. Neither disclosure adds a signature of its own.
    Ok(Some(Usage::default()))
}

impl Block {
    /// Called only after native_static. One additional registrant check
    /// precedes the class validator whenever the paid admission gate runs.
    /// The two tests in palw_accept are mutually exclusive for a given row.
    pub fn reserve_registration_gate_v1(
        &mut self,
        tx: &Transaction,
        signed: bool,
        audit: bool,
        tir: bool,
        generative_gate: bool,
    ) -> io::Result<()> {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(());
        }
        let Some(body) = tx.payload.strip_prefix(&PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes()) else { return Ok(()) };
        let kind = if body.first() == Some(&108) && signed { body.get(1) } else { body.first() };
        let needed = match kind {
            Some(3) => audit,
            Some(61) => tir,
            Some(68) => generative_gate,
            _ => false,
        };
        if needed {
            self.reserve_ml_recheck(tx, 1)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
