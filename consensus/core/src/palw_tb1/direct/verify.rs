use super::*;
use crate::palw_tb1::common_role::intent::binding_keys;

fn decode(raw: &[u8]) -> io::Result<Application> {
    check(raw.starts_with(REGISTER) && raw.len() == succession::JOIN_LEN)?;
    borsh::from_slice(&raw[8..succession::WITHDRAW_LEN - 4627]).map_err(|_| invalid())
}

pub fn verify_registration_payload(app: &Application, owner: &[u8; 2592], raw: &[u8]) -> io::Result<()> {
    check(
        decode(raw)? == *app
            && !app.keys.contains(&super::super::common_keys::channel_commitment(owner))
            && !app.keys.contains(&Hash64::default())
            && app.keys.iter().enumerate().all(|(i, k)| !app.keys[..i].contains(k)),
    )?;
    app.verify_signers(owner, raw, DOMAINS)
}

pub fn check_app(config: &Config, seats: &[CommonRoleSeat; 4], assignment: Hash64, i: usize, app: &Application) -> io::Result<()> {
    let spec = config.seats.get(i).ok_or_else(invalid)?;
    let m = app.mandate;
    check(
        app.scope == config.scope(assignment, i as u8)
            && app.participant == seats[i]
            && spec.keys == app.keys
            && spec.payer == m.payer
            && m.join.input != m.registration.input
            && [m.join, m.registration]
                .iter()
                .all(|f| f.cap > 0 && f.input.transaction_id != Hash64::default() && seats.iter().all(|s| s.bond.0 != f.input))
            && m.join.cap.checked_add(m.registration.cap).is_some_and(|n| n <= m.total_cap)
            && m.total_cap <= spec.fee_cap
            && m.until_exclusive_daa >= config.start_until_exclusive
            && m.until_exclusive_daa <= config.evidence_until_exclusive,
    )
}

impl Registration {
    pub(crate) fn check_identity(&self, network: Hash64, assignment: Hash64, i: usize) -> io::Result<()> {
        let b = &self.binding;
        check(
            b.network == network
                && b.assignment == assignment
                && usize::from(b.seat) == i
                && b.operator == self.application.participant.operator
                && b.bond == self.application.participant.bond
                && binding_keys(b) == self.application.keys
                && self.block != Hash64::default()
                && self.transaction != Hash64::default()
                && self.paid > 0
                && self.paid <= self.application.mandate.join.cap,
        )
    }
}

/// The lookup contains the carrier's fee input before debit. It excludes
/// every *other* debit in the candidate, including later transactions.
#[allow(clippy::too_many_arguments)]
pub fn verify(
    params: &Params,
    state: &PalwChainStateV2,
    network: Hash64,
    parent: Hash64,
    block: Hash64,
    blue: u64,
    daa: u64,
    tx: &Transaction,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
    history: &dyn crate::api::ConsensusApi,
    mut recovery_stable: impl FnMut(Hash64) -> io::Result<bool>,
) -> io::Result<Verified> {
    let c = Config::selected(params)?;
    let point = state.last_point().ok_or_else(invalid)?;
    check(
        point.block == parent
            && point.blue_score < blue
            && point.daa_score <= daa
            && block != parent
            && network != Hash64::default()
            && block != Hash64::default()
            && framed(&tx.payload)
            && params.palw_tb1_common_roles_active_at(daa)
            && daa >= c.open_daa
            && daa < c.start_until_exclusive
            && state.tb1_initial_recovery()?.is_none()
            && state.tb1_common_initial_recovery()?.is_none()
            && state.tb1_common_direct_start()?.is_none()
            && state.tb1_current_common_handover()?.is_none(),
    )?;
    let seats = c.resolve(params)?;
    let plan = c.reviewed_plan(params, &seats)?;
    check(
        params.resident_service_v3_active_at(daa)
            && params.palw_fast_final600_at(daa).is_some_and(|p| p.network == network)
            && params.palw_tb1_generation.is_some_and(|r| daa >= r.activation_daa),
    )?;
    let assignment = c.assignment_with_plan(network, params.genesis.hash, &seats, &plan);
    let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
    let debit = input.previous_outpoint;
    let entry = lookup(&debit).ok_or_else(invalid)?;
    let starting = tx.payload.starts_with(START);
    let per_edge = params.palw_tb1_carriage.is_some_and(|r| r.per_edge());
    if !per_edge {
        succession::carrier::check(params, starting, tx, &entry)?;
    }
    let funded = funded_common_candidates(params, state, c.exposure_sompi, c.max_candidates, |p| {
        if *p == debit { None } else { lookup(p).map(|e| e.amount) }
    })
    .map_err(|_| invalid())?;
    check(seats.iter().all(|s| funded.contains(s)) && !succession::conflict(state, &[debit])?)?;
    let mut registrations = [Hash64::default(); 4];
    let mut commitments = registrations;
    let mut used = std::collections::HashSet::new();
    let maturity = params.coinbase_spend_maturity();
    let mut billed = 0u64;
    for (i, seat) in seats.iter().enumerate() {
        let Some(row) = state.tb1_direct_registration(i as u8)? else {
            check(!starting)?;
            continue;
        };
        row.check_identity(network, assignment, i)?;
        check_app(c, &seats, assignment, i, &row.application)?;
        let m = row.application.mandate;
        check(
            row.blue <= point.blue_score
                && row.daa <= point.daa_score
                && row.daa >= c.open_daa
                && used.insert(m.registration.input)
                && used.insert(m.join.input)
                && state.bond(&seat.bond).is_some_and(|b| palw_operator_id_v2(&b.pubkey) == c.seats[i].owner),
        )?;
        if starting {
            // The configuration selects one rule. Failure cannot choose another.
            if c.version == AUTHENTICATED {
                let header = history.get_header(row.block).map_err(io::Error::other)?;
                check(header.blue_score == row.blue && header.daa_score == row.daa)?;
                check(c.registration_cut(history, parent, row.block)?.1)?;
            } else {
                check(recovery_stable(row.block)?)?;
            }
        }
        if starting && i == 0 {
            let fee = m.charge(m.registration, tx, &entry, daa, maturity, row.paid)?;
            billed = billed.checked_add(fee).ok_or_else(invalid)?;
        } else {
            let retained = m.registration;
            check(
                retained.input != debit
                    && !succession::conflict(state, &[retained.input])?
                    && lookup(&retained.input).is_some_and(|coin| m.available(retained, &coin, daa, maturity)),
            )?;
        }
        billed = billed.checked_add(row.paid).ok_or_else(invalid)?;
        commitments[i] = row.binding.successor_key_commitment();
        registrations[i] = row.id();
    }

    plan.commitments().map_err(|_| invalid())?;
    let allocation =
        Allocation::check(params, state, assignment, &plan, blue, daa, c.evidence_until_exclusive)?.ok_or_else(invalid)?;
    if per_edge {
        let quote = crate::palw_tb1::carriage_block::budget::initial::project(params, state, history, &allocation, starting)?;
        check(quote.registrations == registrations && quote.assignment == assignment && quote.parent == parent)?;
        quote.check_packet(params, tx, &entry)?;
    }
    if starting {
        check(billed <= c.cumulative_cap && tx.payload == start_payload(assignment, registrations))?;
        let mut receipt = StartReceipt {
            network,
            genesis: params.genesis.hash,
            configuration: c.id(),
            assignment,
            authority: Hash64::default(),
            seats,
            plan,
            commitments,
            registrations,
            transaction: tx.id(),
            block,
            parent,
            policy: c.policy,
            reservations: allocation.reservation.id(),
            blue,
            daa,
            service_from_daa: daa,
            service_until_exclusive: c.service_until_exclusive,
            evidence_until_exclusive: c.evidence_until_exclusive,
            exposure_sompi: c.exposure_sompi,
        };
        receipt.authority = receipt.derive_authority();
        receipt.validate(c, params)?;
        return Ok(Verified { parent, action: Action::Start(Box::new(receipt), Box::new(allocation)) });
    }
    let app = decode(&tx.payload)?;
    let i = seats.iter().position(|s| *s == app.participant).ok_or_else(invalid)?;
    check_app(c, &seats, assignment, i, &app)?;
    let m = app.mandate;
    let next = m.registration;
    check(
        registrations[i] == Hash64::default()
            && !used.contains(&debit)
            && !used.contains(&next.input)
            && !succession::conflict(state, &[next.input])?
            && lookup(&next.input).is_some_and(|coin| m.available(next, &coin, daa, maturity)),
    )?;
    let paid = m.charge(m.join, tx, &entry, daa, maturity, 0)?;
    check(billed.checked_add(paid).is_some_and(|n| n <= c.cumulative_cap))?;
    let bond = state.bond(&seats[i].bond).ok_or_else(invalid)?;
    check(palw_operator_id_v2(&bond.pubkey) == c.seats[i].owner)?;
    verify_registration_payload(&app, bond.pubkey.as_slice().try_into().map_err(|_| invalid())?, &tx.payload)?;
    let signing_key = tx.payload[succession::WITHDRAW_LEN + 2592 + 4627..].first_chunk::<2592>().ok_or_else(invalid)?;
    let binding = CommonDutyKeyBinding {
        network,
        assignment,
        operator: seats[i].operator,
        bond: seats[i].bond,
        seat: i as u8,
        signing_key: *signing_key,
        channels: [app.keys[1], app.keys[2], app.keys[3]],
    };
    let row = Registration { application: app, binding, transaction: tx.id(), block, blue, daa, paid };
    row.check_identity(network, assignment, i)?;
    Ok(Verified { parent, action: Action::Seat(Box::new(row)) })
}
