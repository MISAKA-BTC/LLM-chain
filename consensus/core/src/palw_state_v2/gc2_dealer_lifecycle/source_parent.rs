//! PLAN3 consents name the observable parent of the signed carrier. The
//! later accepting transition independently resolves all collateral and capacity.
use super::{ConsensusApi, Hash64, PalwBondKeyV2, PalwChainStateV2, invalid};
use std::io;

pub(in crate::palw_state_v2) fn verify(
    native: &dyn ConsensusApi,
    conditional: bool,
    source: Hash64,
    signed: Hash64,
    acceptance_parent: Hash64,
) -> io::Result<()> {
    if !conditional {
        return if signed == acceptance_parent {
            Ok(())
        } else {
            Err(invalid("legacy GC2 signed acceptance parent differs"))
        };
    }
    let actual = native
        .get_selected_parent_hash(source)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    if actual != signed || !native.palw_gc2_checked_ancestor_v1(signed, acceptance_parent)? {
        return Err(invalid(
            "GC2 signed source parent differs or lies outside the accepting branch",
        ));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_original_bonds(
    native: &dyn ConsensusApi,
    source: Hash64,
    acceptance: &PalwChainStateV2,
    bonds: &[PalwBondKeyV2; 4],
) -> io::Result<()> {
    let mut checked = false;
    native.palw_gc2_read_parent_state_v1(source, source, &mut |original| {
        if checked {
            return Err(invalid("GC2 repeated original Bond authority"));
        }
        for bond in bonds {
            let first = original
                .bond(bond)
                .ok_or_else(|| invalid("GC2 source parent lacks the named original Bond"))?;
            let current = acceptance
                .bond(bond)
                .ok_or_else(|| invalid("GC2 accepting parent lacks the named original Bond"))?;
            if first.operator_id != current.operator_id || first.pubkey != current.pubkey {
                return Err(invalid(
                    "GC2 original bond owner changed before native acceptance",
                ));
            }
        }
        checked = true;
        Ok(())
    })?;
    if !checked {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "GC2 original Bond state unavailable",
        ));
    }
    Ok(())
}
