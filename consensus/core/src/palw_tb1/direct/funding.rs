//! W12 initial mandates. Rebuild holds from the signed registration
//! records already persisted by the ordinary fold, including after undo.
//! A hold confers no right to spend. Only the exact selected Start can
//! consume seat zero's second payment in its accepting child.
use super::*;
use crate::{api::ConsensusApi, palw_tb1::carriage_genesis};

#[derive(Default)]
pub struct Holds {
    points: Vec<TransactionOutpoint>,
    registrations: [Hash64; 4],
    selected: Option<(TransactionOutpoint, Hash64)>,
}

impl Holds {
    pub fn points(&self) -> &[TransactionOutpoint] {
        &self.points
    }
    pub fn registrations(&self) -> [Hash64; 4] {
        self.registrations
    }
    pub(crate) fn selected(&self) -> Option<(TransactionOutpoint, Hash64)> {
        self.selected
    }

    pub fn pending_payer(&self) -> Option<TransactionOutpoint> {
        if self.points.len() != 4 || self.selected.is_some() {
            return None;
        }
        self.points.first().copied()
    }
}

pub(crate) fn from_rows(state: &PalwChainStateV2, until: u64, daa: u64) -> io::Result<Holds> {
    let mut holds = Holds::default();
    if daa >= until {
        return Ok(holds);
    }
    let start = state.tb1_common_direct_start()?;
    if let Some(s) = &start {
        if s.block != state.last_point().ok_or_else(invalid)?.block {
            return Ok(holds);
        }
    }
    let mut source = None;
    let mut used = std::collections::HashSet::new();
    for i in 0..4u8 {
        let Some(row) = state.tb1_direct_registration(i)? else {
            check(start.is_none())?;
            continue;
        };
        let (network, assignment) = *source.get_or_insert((row.binding.network, row.binding.assignment));
        row.check_identity(network, assignment, usize::from(i))?;
        let m = row.application.mandate;
        check(
            m.until_exclusive_daa >= until
                && m.registration.cap > 0
                && m.join.cap.checked_add(m.registration.cap).is_some_and(|n| n <= m.total_cap)
                && used.insert(m.registration.input)
                && used.insert(m.join.input),
        )?;
        holds.points.push(m.registration.input);
        holds.registrations[usize::from(i)] = row.id();
    }
    if let Some(s) = start {
        check(holds.registrations == s.registrations && holds.points.len() == 4)?;
        holds.selected = Some((holds.points[0], s.transaction));
    }
    Ok(holds)
}

pub fn read(params: &Params, state: &PalwChainStateV2, daa: u64) -> io::Result<Holds> {
    let Some(rules) = params.palw_tb1_carriage.filter(|r| r.per_edge()) else { return Ok(Holds::default()) };
    let config = params.palw_tb1_direct.as_ref().ok_or_else(invalid)?;
    if !(config.open_daa..config.start_until_exclusive).contains(&daa) {
        return Ok(Holds::default());
    }
    carriage_genesis::check(params)?;
    let holds = from_rows(state, config.start_until_exclusive, daa)?;
    if !holds.points.is_empty() {
        state.tb1_selected_position(params.genesis.hash, rules.id())?;
    }
    Ok(holds)
}

/// Mempool relay only. This does not publish a consensus payment grant.
/// A block still needs the normal direct verifier and selected Start ID.
pub fn relay_start(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    tx: &Transaction,
    entry: &UtxoEntry,
    daa: u64,
) -> io::Result<()> {
    let holds = read(params, state, daa)?;
    let debit = holds.pending_payer().ok_or_else(invalid)?;
    let tip = state.last_point().ok_or_else(invalid)?.block;
    let config = Config::selected(params)?;
    let seats = config.resolve(params)?;
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let term = config.selected_assignment(params, network, &seats)?;
    check(
        tx.payload == start_payload(term, holds.registrations)
            && tx.id_is_current()
            && matches!(tx.inputs.as_slice(),[i] if i.previous_outpoint==debit && !i.signature_script.is_empty())
            && !fee_conflict(state, &holds.points)?,
    )?;
    for i in 0..4 {
        let row = state.tb1_direct_registration(i)?.ok_or_else(invalid)?;
        row.check_identity(network, term, i as usize)?;
        check_app(config, &seats, term, i as usize, &row.application)?;
        if i == 0 {
            let m = row.application.mandate;
            m.charge(m.registration, tx, entry, daa, params.coinbase_spend_maturity(), row.paid)?;
        }
        check(config.registration_cut(native, tip, row.block)?.1)?;
    }
    Ok(())
}
