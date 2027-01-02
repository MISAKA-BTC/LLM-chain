//! Versioned Genesis binding for the bounded, paid TB1 control lane.
//! The direct registration config remains byte-for-byte compatible with W10.
//! No RPC, override or late activation can install these rules.
use super::{
    carriage::Rules,
    direct::{AUTHENTICATED, Config},
};
use crate::config::params::Params;
use std::io;

const TAG: &[u8; 8] = b"TB1CCG01";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 control carriage Genesis")
}

fn validate(config: &Config, rules: &Rules) -> io::Result<()> {
    rules.validate()?;
    if config.version != AUTHENTICATED || config.fault_bound != 1 || rules.max_faults != config.fault_bound {
        return Err(invalid());
    }
    Ok(())
}

/// The old decoder still requires exact exhaustion and never interprets
/// trailing bytes as activation. The new decoder requires both records.
pub fn decode(magic: &[u8; 8], raw: &[u8]) -> io::Result<(Config, Option<Rules>)> {
    let (config, rules) = match magic {
        b"MSKPDW10" => (borsh::from_slice::<Config>(raw)?, None),
        b"MSKPDW11" | b"MSKPDW12" | b"MSKPDW13" | b"MSKPDW14" | b"MSKPDW15" | b"MSKPDW16" => {
            let (config, rules): (Config, Rules) = borsh::from_slice(raw)?;
            validate(&config, &rules)?;
            let expected = if rules.paid_transport() { b"MSKPDW13" } else if rules.per_edge() { b"MSKPDW12" } else { b"MSKPDW11" };
            if magic != expected && !(matches!(magic, b"MSKPDW14" | b"MSKPDW15" | b"MSKPDW16") && rules.reserved_control()) {
                return Err(invalid());
            }
            (config, Some(rules))
        }
        _ => return Err(invalid()),
    };
    config.validate()?;
    Ok((config, rules))
}

pub fn commitment(rules: &Rules) -> Vec<u8> {
    [TAG.as_slice(), rules.id().as_byte_slice()].concat()
}

pub fn check(params: &Params) -> io::Result<()> {
    // Construction of the base Bond registry precedes the direct overlay.
    // No authority can be used without both the overlay and its commitment.
    let Some(direct) = params.palw_tb1_direct.as_deref() else {
        return if params.palw_tb1_carriage.is_none() { Ok(()) } else { Err(invalid()) };
    };
    let prefix = params.genesis.coinbase_payload.strip_suffix(direct.commitment().as_slice()).ok_or_else(invalid)?;
    match params.palw_tb1_carriage {
        Some(rules) => {
            validate(direct, &rules)?;
            if rules.per_edge() && params.palw_tx_profile.is_some_and(|tx|
                tx.t13_market_1.is_some() != rules.market_custody())
            {
                return Err(invalid());
            }
            if !prefix.ends_with(&commitment(&rules)) {
                return Err(invalid());
            }
        }
        None => {
            if prefix.len() >= 72 && prefix[prefix.len() - 72..].starts_with(TAG) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}
