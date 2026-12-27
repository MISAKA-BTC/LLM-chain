//! Fee selection uses fixed-size placeholders. Exactly one final set of
//! reviewed inputs reaches the signer, after the journal reservation.
use super::*;
use kaspa_consensus_core::{
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
};
use std::collections::HashSet;

pub(super) type Input = (TransactionOutpoint, UtxoEntry);
pub(super) struct Plan {
    pub inputs: Vec<Input>,
    pub template: Transaction,
    pub fee: u64,
}

fn error(e: impl std::fmt::Display) -> CliError {
    CliError::generic(e.to_string())
}

impl Plan {
    pub fn sign(&self, params: &Params, key: &ValidatorKey, order: Order) -> Result<Transaction, CliError> {
        let tx = key.build_moe3_order_tx(order, &self.inputs, self.fee, params.storage_mass_parameter).map_err(error)?;
        self.matches(&tx)?;
        Ok(tx)
    }

    pub fn matches(&self, tx: &Transaction) -> CliResult {
        if !tx.id_is_current() || tx.inputs.len() != self.inputs.len() || tx.id() != self.template.id() {
            return Err(error("signed POSITION transaction differs from the reviewed funding"));
        }
        let mut shape = tx.clone();
        for (real, sized) in shape.inputs.iter_mut().zip(&self.template.inputs) {
            if real.signature_script.len() != sized.signature_script.len() || real.signature_script == sized.signature_script {
                return Err(error("incomplete POSITION funding signature"));
            }
            real.signature_script.clone_from(&sized.signature_script);
        }
        if borsh::to_vec(&shape).map_err(error)? != borsh::to_vec(&self.template).map_err(error)? {
            return Err(error("unexpected POSITION transaction fields or mass"));
        }
        Ok(())
    }
}

pub(super) fn plan(params: &Params, payer: Hash64, order: Order, mut candidates: Vec<Input>) -> Result<Plan, CliError> {
    if order.genesis != params.genesis.hash {
        return Err(error("POSITION genesis mismatch"));
    }
    let calc = MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    );
    let cash = match order.side {
        Side::Buy { .. } | Side::Limit { buy: true, .. } | Side::Replace { buy: true, .. } => {
            order
                .side
                .deposit()
                .filter(|(amount, index)| *amount > 0 && *index == 0)
                .ok_or_else(|| error("invalid POSITION deposit"))?
                .0
        }
        _ => 0,
    };
    let script = crate::wallet::signature_size_only()?;
    let payer_script = p2pkh_mldsa87_spk(&payer.as_bytes());
    candidates.sort_by_key(|(_, e)| std::cmp::Reverse(e.amount));
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut funding = Vec::new();
    for (point, entry) in candidates.into_iter().take(crate::palw_model::PALW_CARRIER_MAX_INPUTS) {
        if !seen.insert(point) || entry.script_public_key != payer_script || entry.amount == 0 {
            return Err(error("duplicate or invalid POSITION funding input"));
        }
        total = total.checked_add(entry.amount).ok_or_else(|| error("funding total overflow"))?;
        funding.push((point, entry));
        let Some(room) = total.checked_sub(cash) else { continue };
        let mut fee = PALW_TX_FEE_FLOOR_SOMPI;
        while fee <= room && (cash != 0 || fee < room) {
            let mut outputs = Vec::new();
            if cash > 0 {
                outputs.push(TransactionOutput::new(cash, order.sink(payer)));
            }
            if room > fee {
                outputs.push(TransactionOutput::new(room - fee, payer_script.clone()));
            }
            let inputs =
                funding.iter().map(|(point, _)| TransactionInput::new(*point, script.clone(), MAX_TX_IN_SEQUENCE_NUM, 1)).collect();
            let tx = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, order.payload());
            let entries = funding.iter().map(|(_, entry)| entry.clone()).collect();
            let contextual = calc
                .calc_contextual_masses(&PopulatedTransaction::new(&tx, entries))
                .ok_or_else(|| error("POSITION contextual mass unavailable"))?;
            tx.set_mass(contextual.storage_mass);
            let masses = calc.calc_non_contextual_masses(&tx);
            let required = relay_fee_for_compute_mass(masses.compute_mass);
            if fee < required {
                // Removing change can make an exact-spend quote fit.
                if fee == room {
                    break;
                }
                fee = required.min(room);
                continue;
            }
            if masses.max().max(tx.mass()) <= kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS {
                return Ok(Plan { inputs: funding, template: tx, fee });
            }
            break;
        }
    }
    Err(error("no spendable input set covers the order and fee within the relay mass limit"))
}
