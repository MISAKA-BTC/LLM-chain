//! Local T12 check for a fresh, exact close. Use the whole candidate body.
//! Future TB1/Court capacity remains with the selected reservation fold.
//! Neither a stage ceiling nor a past template is another transaction here.
use super::{Config, Funding, Params, TransactionOutpoint, quote_fee};
use kaspa_consensus_core::{block::Block, hashing::tx::hash, mass::MassCalculator, merkle::calc_hash_merkle_root, tx::Transaction};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug)]
pub struct Occupied(&'static str);

impl std::fmt::Display for Occupied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Occupied {}

fn add(total: &mut [u64; 3], mass: [u64; 3], limit: u64) -> Result<(), Occupied> {
    for ((n, amount), why) in total.iter_mut().zip(mass).zip([
        "candidate compute Mass exhausted",
        "candidate transient Mass exhausted",
        "candidate storage Mass exhausted",
    ]) {
        *n = n.checked_add(amount).filter(|v| *v <= limit).ok_or(Occupied(why))?;
    }
    Ok(())
}

/// Native fee rows are generated in-process. A program already selected
/// byte-for-byte by the pool contributes once to the producer's merged group.
fn check(
    params: &Params,
    block: &Block,
    fees: &[Value],
    extra: &[Value],
    programs: &[&Transaction],
) -> Result<(), Box<dyn std::error::Error>> {
    let rows = &block.transactions;
    if fees.is_empty()
        || !rows.first().is_some_and(|tx| tx.is_coinbase())
        || rows.iter().skip(1).any(|tx| tx.is_coinbase())
        || calc_hash_merkle_root(rows.iter()) != block.header.hash_merkle_root
    {
        return Err("invalid paid close template or empty fee group".into());
    }
    let mut inputs = HashSet::new();
    let mut total = [0; 3];
    let limit = params.max_block_mass;
    for fee in fees.iter().chain(extra) {
        let point: TransactionOutpoint = serde_json::from_value(fee["fundingOutpoint"].clone())?;
        if !inputs.insert(point) {
            return Err("paid close repeats a quoted input".into());
        }
        let mass = |key: &str| fee[key].as_u64().ok_or("missing unsigned native Mass");
        add(
            &mut total,
            [mass("computeMass")?, mass("transientMass")?, mass("storageMass")?],
            limit,
        )?;
    }
    let calculator = MassCalculator::new_with_consensus_params(params);
    let mut charge = |tx: &Transaction| -> Result<(), Occupied> {
        if tx.inputs.iter().any(|i| !inputs.insert(i.previous_outpoint)) {
            return Err(Occupied("candidate conflicts with a paid close input"));
        }
        let m = calculator.calc_non_contextual_masses(tx);
        add(&mut total, [m.compute_mass, m.transient_mass, tx.mass()], limit)
    };
    for tx in programs {
        charge(tx)?;
    }
    for tx in rows.iter() {
        if let Some(local) = programs.iter().find(|local| local.id() == tx.id()) {
            if hash(tx) != hash(local) {
                return Err(Occupied("candidate changed a retained program witness").into());
            }
            continue;
        }
        charge(tx)?;
    }
    Ok(())
}

pub fn registration(params: &Params, block: &Block, report: &Value, extra: &[Value]) -> Result<(), Box<dyn std::error::Error>> {
    if report["candidateBlue"].as_u64() != Some(block.header.blue_score)
        || report["candidateDaa"].as_u64() != Some(block.header.daa_score)
    {
        return Err("paid quote and current template clock differ".into());
    }
    check(
        params,
        block,
        report["feeQuotes"].as_array().ok_or("missing paid carrier quotes")?,
        extra,
        &[],
    )
}

pub fn carrier(
    params: &Params,
    block: &Block,
    fee: &Funding,
    payload: &[u8],
    extra: &[Value],
    programs: &[&Transaction],
) -> Result<(), Box<dyn std::error::Error>> {
    let row = quote_fee(&Config::new(params.clone()), "close", fee, payload)?;
    check(params, block, &[row], extra, programs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        config::params::palw_t12_shipped_params,
        header::Header,
        subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_NATIVE},
        tx::TransactionInput,
    };
    use serde_json::json;

    fn point(i: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(i), 0)
    }
    fn quote(i: u64) -> Value {
        json!({"fundingOutpoint":point(i), "computeMass":1, "transientMass":1, "storageMass":1})
    }
    fn tx(witness: u8) -> Transaction {
        let input = TransactionInput::new(point(3), vec![witness], 0, 1);
        Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![])
    }
    fn template(t: Transaction) -> Block {
        let coinbase = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let rows = vec![coinbase, t];
        let mut header = Header::from_precomputed_hash(Hash64::default(), vec![Hash64::from_u64_word(7)]);
        header.hash_merkle_root = calc_hash_merkle_root(rows.iter());
        Block::new(header, rows)
    }

    #[test]
    fn every_axis_includes_traffic_and_pending_panel_fees() {
        let p = palw_t12_shipped_params();
        let payment = tx(1);
        payment.set_mass(100);
        let m = MassCalculator::new_with_consensus_params(&p).calc_non_contextual_masses(&payment);
        let block = template(payment);
        for (name, used) in [
            ("computeMass", m.compute_mass),
            ("transientMass", m.transient_mass),
            ("storageMass", 100),
        ] {
            let mut row = quote(1);
            row[name] = json!(p.max_block_mass - used - 1);
            assert!(check(&p, &block, &[row.clone()], &[quote(2)], &[]).is_ok());
            for n in [p.max_block_mass - used, u64::MAX] {
                row[name] = json!(n);
                let err = check(&p, &block, &[row.clone()], &[quote(2)], &[]).unwrap_err();
                assert!(err.is::<Occupied>());
            }
        }
        assert!(check(&p, &block, &[quote(1)], &[quote(3)], &[]).is_err());
        block.transactions[1].set_mass(0);
        assert!(check(&p, &block, &[quote(1)], &[], &[]).is_err());
    }

    #[test]
    fn shared_program_needs_the_same_witness_and_counts_once() {
        let p = palw_t12_shipped_params();
        let program = tx(1);
        program.set_mass(p.max_block_mass - 1);
        let block = template(program.clone());
        assert!(check(&p, &block, &[quote(1)], &[], &[&program]).is_ok());
        let changed = tx(2);
        changed.set_mass(program.mass());
        assert_eq!(program.id(), changed.id());
        assert!(check(&p, &block, &[quote(1)], &[], &[&changed]).is_err());
    }
}
