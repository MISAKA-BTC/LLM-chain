//! W12 pre-signing quote for the immediately following selected position.
//! Never a grant. The actual signed transaction, fees, signature census,
//! Court calendar and the mandatory accepting child are checked again.
use super::*;
use crate::palw_tb1::{common_role::intent::succession, direct::funding};
use serde::{Deserialize, Serialize};

pub const VIEW: &str = "tb1-initial-position-v1";
const OCCUPIED: &str = "live SCHEDULE or Court load occupies the W12 initial position";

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
        self.check_terms(params, tip, clock, starting)?;
        self.remaining.subtract(self.envelope).ok_or_else(invalid)?;
        Ok(())
    }

    fn check_terms(&self, params: &Params, tip: Hash64, clock: (u64, u64), starting: bool) -> io::Result<Resources> {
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
            || starting != self.start_payer.is_some()
            || starting == self.registrations.contains(&Hash64::default())
        {
            return Err(invalid());
        }
        Ok(stage)
    }

    /// Size a fixed-length witness only. No witness bytes, transaction,
    /// approval or signing material leave this calculation.
    pub fn preview_payment(&self, params: &Params, unsigned: &Transaction, entry: &UtxoEntry) -> io::Result<()> {
        let mut shape = unsigned.clone();
        let [input] = shape.inputs.as_mut_slice() else { return Err(invalid()) };
        if !input.signature_script.is_empty() {
            return Err(invalid());
        }
        let bytes = crate::palw_tb1::winner_capacity::funded_control_envelope().max_signature_script_bytes;
        input.signature_script.resize(usize::try_from(bytes).map_err(|_| invalid())?, 0);
        shape.finalize();
        self.check_packet(params, &shape, entry)
    }

    /// Physical reservation only. The original mandate, signatures and
    /// selected UTXO must independently pass the caller's native checks.
    pub fn check_packet(&self, params: &Params, tx: &Transaction, entry: &UtxoEntry) -> io::Result<()> {
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        if !direct::framed(&tx.payload)
            || tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || self.starting != tx.payload.starts_with(direct::START)
            || self.starting
                && (self.start_payer != Some(input.previous_outpoint)
                    || tx.payload != direct::start_payload(self.assignment, self.registrations))
            || self.edge.checked_add(1) != Some(self.accepting_edge)
            || self.daa >= self.until_daa
            || self.envelope != envelope(params, self.starting)?
            || self.remaining.subtract(self.envelope).is_none()
        {
            return Err(invalid());
        }
        succession::carrier::check_in(params, self.starting, tx, entry, self.remaining)?;
        let charge = meter::initial(params, self.starting, tx, entry)?;
        // A quote and its replacement are alternatives. Never charge both.
        charge.within(self.envelope)?;
        edge::check_charge(self.edge, self.remaining, Resources([0; 6]), Resources([0; 6]), charge)?;
        Ok(())
    }
}

// Only an unsigned observation may wait for another position. The first
// five dimensions vary with the live SCHEDULE and Court calendar. Keep
// all TB1 duties and the full stock reservation even in the comparison.
fn check_live_room(stage: Resources, held: Resources, remaining: Resources, envelope: Resources) -> io::Result<()> {
    let ceiling = stage.subtract(held).ok_or_else(invalid)?;
    ceiling.subtract(remaining).ok_or_else(invalid)?;
    ceiling.subtract(envelope).ok_or_else(invalid)?;
    if remaining.0[5] < envelope.0[5] {
        return Err(invalid());
    }
    remaining.subtract(envelope).ok_or_else(|| insufficient(OCCUPIED))?;
    Ok(())
}

pub fn quote(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    clock: (u64, u64),
    starting: bool,
) -> io::Result<Quote> {
    let config = direct::Config::selected(params)?;
    let (blue, daa) = clock;
    let parent = state.last_point().ok_or_else(invalid)?.block;
    if !(config.open_daa..config.start_until_exclusive).contains(&daa) {
        return Err(invalid());
    }
    if !params.palw_tb1_common_roles_active_at(daa) || !params.resident_service_v3_active_at(daa) {
        return Err(insufficient("inactive TB1 service or live schedule shortage"));
    }
    let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let seats = config.resolve(params)?;
    let assignment = config.selected_assignment(params, network, &seats)?;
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
    let plan = config.reviewed_plan(params, &seats)?;
    let booking =
        Allocation::check(params, state, assignment, &plan, blue, daa, config.evidence_until_exclusive)?.ok_or_else(invalid)?;
    let (view, held) = build(params, state, native, &booking, starting)?;
    let stage = view.check_terms(params, parent, clock, starting)?;
    check_live_room(stage, held, view.remaining, view.envelope)?;
    Ok(view)
}

/// Use the same selected allocation at the RPC and the ordinary block
/// verifier. The verifier resolves coins from its branch, never from an
/// RPC quote or a virtual UTXO view on a different branch.
pub(crate) fn project(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    booking: &Allocation,
    starting: bool,
) -> io::Result<Quote> {
    let (view, _) = build(params, state, native, booking, starting)?;
    let parent = state.last_point().ok_or_else(invalid)?.block;
    view.check(params, parent, (booking.reservation.accepted_blue, booking.reservation.accepted_daa), starting)?;
    Ok(view)
}

fn build(
    params: &Params,
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    booking: &Allocation,
    starting: bool,
) -> io::Result<(Quote, Resources)> {
    let config = direct::Config::selected(params)?;
    let rules = params.palw_tb1_carriage.filter(|r| r.per_edge()).ok_or_else(invalid)?;
    let parent = state.last_point().ok_or_else(invalid)?.block;
    let assignment = booking.reservation.assignment;
    let (blue, daa) = (booking.reservation.accepted_blue, booking.reservation.accepted_daa);
    let holds = funding::read(params, state, daa)?;
    if direct::fee_conflict(state, holds.points())? || !state.fast_job_schedule_room(params, native, daa)? {
        return Err(insufficient("initial payment conflict or unavailable SCHEDULE"));
    }
    let edge = state.tb1_selected_position(params.genesis.hash, rules.id())?.checked_add(1).ok_or_else(invalid)?;
    let room = fast_cycle::initial_room(params, state, native, blue, daa)?;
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
    Ok((view, held))
}

#[test]
fn w12_initial_only_live_position_pressure_can_defer_an_unsigned_quote() {
    use crate::config::params::DEVNET_PARAMS;
    for starting in [false, true] {
        let demand = envelope(&DEVNET_PARAMS, starting).unwrap();
        let mut stage = demand;
        let mut held = Resources([0; 6]);
        // Reserve part of the verifier and stock budget for the initial duties.
        stage.0[2] += 8;
        stage.0[5] += 7;
        held.0[2] = 8;
        held.0[5] = 7;
        check_live_room(stage, held, demand, demand).unwrap();
        for axis in 0..6 {
            let mut short = demand;
            short.0[axis] -= 1;
            let error = check_live_room(stage, held, short, demand).unwrap_err();
            if axis == 5 {
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            } else {
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
                assert_eq!(error.to_string(), OCCUPIED);
            }
            let mut fixed = stage;
            fixed.0[axis] -= 1;
            assert_eq!(check_live_room(fixed, held, short, demand).unwrap_err().kind(), io::ErrorKind::InvalidData);
            let mut excess = demand;
            excess.0[axis] += 1;
            assert_eq!(check_live_room(stage, held, excess, demand).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        held.0[2] += 1;
        let mut short = demand;
        short.0[2] -= 1;
        assert_eq!(check_live_room(stage, held, short, demand).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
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

#[test]
fn w12_first_packet_matches_preview_at_the_exact_envelope_without_a_second_charge() {
    use crate::{
        config::params::DEVNET_PARAMS,
        constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
        mass::MassCalculator,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_tb1::winner_capacity::funded_control_envelope,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
    };
    let params = &DEVNET_PARAMS;
    let h = Hash64::from_u64_word;
    let point = TransactionOutpoint::new(h(1), 2);
    let entry = UtxoEntry::new(100_000_000, p2pkh_mldsa87_spk(h(3).as_byte_slice()), 3, false);
    let registrations = [h(10), h(11), h(12), h(13)];
    for starting in [true, false] {
        let shape = envelope(params, starting).unwrap();
        let q = Quote {
            rules: h(4),
            configuration: h(5),
            assignment: h(6),
            parent: h(7),
            root: h(8),
            edge: 9,
            accepting_edge: 10,
            blue: 90,
            daa: 45,
            starting,
            until_daa: 46,
            registrations: if starting { registrations } else { [Hash64::default(); 4] },
            start_payer: starting.then_some(point),
            remaining: shape,
            envelope: shape,
        };
        let payload = if starting {
            direct::start_payload(q.assignment, registrations)
        } else {
            let mut bytes = direct::REGISTER.to_vec();
            bytes.resize(succession::JOIN_LEN, 0);
            bytes
        };
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            vec![TransactionOutput::new(entry.amount - 1000, entry.script_public_key.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        let mass = MassCalculator::new_with_consensus_params(params);
        let actual = mass.calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()])).unwrap();
        tx.set_mass(actual.storage_mass);
        q.preview_payment(params, &tx, &entry).unwrap();
        assert!(tx.inputs[0].signature_script.is_empty());
        assert!(q.check_packet(params, &tx, &entry).is_err());
        // Size only. An independent native check owns authentication.
        tx.inputs[0].signature_script.resize(funded_control_envelope().max_signature_script_bytes as usize, 7);
        tx.finalize();
        q.check_packet(params, &tx, &entry).unwrap();
        assert!(q.preview_payment(params, &tx, &entry).is_err());
        let charge = meter::initial(params, starting, &tx, &entry).unwrap();
        assert_eq!(charge.fee_sompi, 1000);
        assert_eq!(charge.signatures, if starting { 5 } else { 12 });
        for axis in 0..6 {
            let mut short = q.clone();
            short.remaining.0[axis] -= 1;
            assert!(short.check_packet(params, &tx, &entry).is_err());
        }
        for invalid in [
            Quote { accepting_edge: 11, ..q.clone() },
            Quote { until_daa: q.daa, ..q.clone() },
            Quote { starting: !starting, ..q.clone() },
        ] {
            assert!(invalid.check_packet(params, &tx, &entry).is_err());
        }
        if starting {
            let mut stale = q.clone();
            stale.registrations.swap(1, 2);
            assert!(stale.check_packet(params, &tx, &entry).is_err());
            stale = q.clone();
            stale.start_payer = Some(TransactionOutpoint::new(h(2), 2));
            assert!(stale.check_packet(params, &tx, &entry).is_err());
        }
        tx.inputs[0].signature_script.pop();
        tx.finalize();
        assert!(q.check_packet(params, &tx, &entry).is_err());
    }
}
