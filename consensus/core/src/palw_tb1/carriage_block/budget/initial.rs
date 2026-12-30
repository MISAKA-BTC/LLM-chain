//! W12 pre-signing quote for the immediately following selected position.
//! Never a grant. The actual signed transaction, fees, signature census,
//! Court calendar and the mandatory accepting child are checked again.
use super::*;
use crate::palw_tb1::{common_role::intent::succession, direct::funding};
use serde::{Deserialize, Serialize};

pub const VIEW: &str = "tb1-initial-position-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Quote {
    pub rules: Hash64,
    pub configuration: Hash64,
    pub assignment: Hash64,
    pub parent: Hash64,
    pub root: Hash64,
    pub edge: u64,
    pub accepting_edge: u64,
    pub blue: u64,
    pub daa: u64,
    pub starting: bool,
    pub until_daa: u64,
    pub registrations: [Hash64; 4],
    pub start_payer: Option<TransactionOutpoint>,
    pub remaining: Resources,
    pub envelope: Resources,
}

fn envelope(params: &Params, starting: bool) -> io::Result<Resources> {
    let mut r = succession::carrier::demand(params, starting)?;
    let bytes = super::super::BYTES as u64;
    // Keep the conservative funded envelope even for the shorter Start.
    // Neither a change of custody nor a projection reduces signature work.
    r.0[2] = r.0[2].checked_add(1 + carriage::QUORUM as u64).ok_or_else(invalid)?;
    for axis in [3, 4, 5] {
        r.0[axis] = r.0[axis].checked_add(bytes).ok_or_else(invalid)?;
    }
    // A funded control has one debit and one change on the same
    // fixed-size payer script. Count both UTXO visits as in meter.
    let point = TransactionOutpoint::new(Hash64::default(), 0);
    let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&[0; 64]);
    let entry = UtxoEntry::new(0, script, 0, false);
    let visit = borsh::object_length(&point)?.checked_add(borsh::object_length(&entry)?).ok_or_else(invalid)?;
    r.0[3] = r.0[3].checked_add((visit as u64).checked_mul(2).ok_or_else(invalid)?).ok_or_else(invalid)?;
    Ok(r)
}

impl Quote {
    pub fn check(&self, params: &Params, tip: Hash64, clock: (u64, u64), starting: bool) -> io::Result<()> {
        let config = direct::Config::selected(params)?;
        let rules = params.palw_tb1_carriage.filter(|r| r.per_edge()).ok_or_else(invalid)?;
        let stage = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.partition;
        if self.parent != tip
            || tip == Hash64::default()
            || self.root == Hash64::default()
            || self.edge == 0
            || self.edge.checked_add(1) != Some(self.accepting_edge)
            || (self.blue, self.daa) != clock
            || self.starting != starting
            || self.rules != rules.id()
            || self.configuration != config.id()
            || self.until_daa != config.start_until_exclusive
            || !(config.open_daa..self.until_daa).contains(&self.daa)
            || self.envelope != envelope(params, starting)?
            || stage.subtract(self.remaining).is_none()
            || self.remaining.subtract(self.envelope).is_none()
            || starting != self.start_payer.is_some()
            || starting == self.registrations.contains(&Hash64::default())
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub fn quote(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    clock: (u64, u64),
    starting: bool,
) -> io::Result<Quote> {
    let config = direct::Config::selected(params)?;
    let rules = params.palw_tb1_carriage.filter(|r| r.per_edge()).ok_or_else(invalid)?;
    let (blue, daa) = clock;
    let parent = state.last_point().ok_or_else(invalid)?.block;
    if !params.palw_tb1_common_roles_active_at(daa)
        || !params.resident_service_v3_active_at(daa)
        || !state.fast_job_schedule_room(params, native, daa)?
    {
        return Err(insufficient("inactive TB1 service or live schedule shortage"));
    }
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let seats = config.resolve(params)?;
    let assignment = config.selected_assignment(params, network, &seats)?;
    let holds = funding::read(params, state, daa)?;
    if direct::fee_conflict(state, holds.points())? {
        return Err(invalid());
    }
    for i in 0..4 {
        let Some(row) = state.tb1_direct_registration(i)? else { continue };
        row.check_identity(network, assignment, i as usize)?;
        direct::check_app(config, &seats, assignment, i as usize, &row.application)?;
        let m = row.application.mandate;
        let entry = native.get_checked_selected_utxo_entry_v1(m.registration.input)?.ok_or_else(invalid)?;
        if !m.available(m.registration, &entry, daa, params.coinbase_spend_maturity())
            || starting && !config.registration_cut(native, parent, row.block)?.1
        {
            return Err(insufficient("unavailable initial payment or unstable registration"));
        }
    }
    let edge = state.tb1_selected_position(params.genesis.hash, rules.id())?.checked_add(1).ok_or_else(invalid)?;
    let room = fast_cycle::initial_room(params, state, native, blue, daa)?;
    let plan = config.reviewed_plan(params, &seats)?;
    let booking =
        Allocation::check(params, state, assignment, &plan, blue, daa, config.evidence_until_exclusive)?.ok_or_else(invalid)?;
    let mut reader = SelectedRangeReader::new(state)?;
    if starting {
        reader.include(&booking.reservation)?;
    }
    let held = Resources(reader.upper_at(SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: daa, daa_max: daa })?);
    if held.0[0] != 0 || held.0[1] != 0 {
        return Err(insufficient("another service needs the initial marker"));
    }
    let view = Quote {
        rules: rules.id(),
        configuration: config.id(),
        assignment,
        parent,
        root: state.state_root(),
        edge,
        accepting_edge: edge.checked_add(1).ok_or_else(invalid)?,
        blue,
        daa,
        starting,
        until_daa: config.start_until_exclusive,
        registrations: holds.registrations(),
        start_payer: holds.pending_payer(),
        remaining: room.subtract(held).ok_or_else(invalid)?,
        envelope: envelope(params, starting)?,
    };
    view.check(params, parent, clock, starting)?;
    Ok(view)
}

#[test]
fn w12_initial_quote_keeps_native_mass_witness_and_utxo_visits() {
    use crate::config::params::DEVNET_PARAMS;
    for starting in [false, true] {
        let r = envelope(&DEVNET_PARAMS, starting).unwrap();
        let base = succession::carrier::demand(&DEVNET_PARAMS, starting).unwrap();
        assert_eq!(r.0[..2], base.0[..2]);
        assert_eq!(r.0[2], base.0[2] + 1 + carriage::QUORUM as u64);
        assert!(r.0[3] > r.0[4]);
        assert_eq!(r.0[4] - base.0[4], super::super::BYTES as u64);
        assert_eq!(r.0[5], super::super::BYTES as u64);
        for axis in 0..6 {
            let mut short = r;
            short.0[axis] -= 1;
            assert!(short.subtract(r).is_none());
        }
    }
}
