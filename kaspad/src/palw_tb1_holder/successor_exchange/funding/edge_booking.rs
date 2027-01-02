//! The signed common fee plan commits to the descriptor by its file name.
//! The descriptor contains no absolute parent, fee amount or mutable ledger
//! snapshot. Resolve those from one live selected view before authorizing it.
use super::*;
use autonomy_policy::{SourceClass, reservation};
use kaspa_consensus_core::{
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_state_v2::tb1_booking_carrier as carrier,
    palw_tb1::common_role::handover::generation::edge_contract::{
        Funding,
        anchor::{
            consent::{Challenge, Consent, DOMAIN, consistency as scoped_consent},
            fees::{HolderBudget, HolderQuote, consistency::Duty, preflight::ConsistencyFee},
            prepare_booking_from,
            request::{BookingRequest, PaidRequest, ServiceTemplate},
        },
        book::{MAX_SLOTS, Slot},
    },
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote as price;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    owner: Hash64,
    // The order here is also the order of the committed UTXOs.
    packets: Vec<(String, Hash64)>,
    slots: Vec<(u64, u64, [u64; 9])>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    #[serde(default)]
    slot_origin: SlotOrigin,
    role: ServiceTemplate,
    funding: Batch,
    paid: Option<(ServiceTemplate, ServiceTemplate, Batch)>,
    total_cap: u64,
}

#[derive(Default, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum SlotOrigin {
    #[default]
    Absolute,
    AcceptedHandoverV1,
}

fn bad() -> io::Error {
    invalid("invalid or stale signed TB1 booking plan")
}

pub(super) fn descriptor_id(name: &str) -> Option<Hash64> {
    let id: Hash64 = name.strip_prefix("edge-booking-")?.strip_suffix(".packet")?.parse().ok()?;
    (name == format!("edge-booking-{id}.packet")).then_some(id)
}

fn descriptor(bytes: &[u8], id: Hash64, assignment: Hash64) -> io::Result<Descriptor> {
    if autonomy_policy::plan_id(bytes) != id {
        return Err(bad());
    }
    let plan: Descriptor = serde_json::from_slice(bytes).map_err(|_| bad())?;
    if plan.funding.owner != assignment
        || assignment == Hash64::default()
        || plan.total_cap == 0
        || plan.paid.as_ref().is_some_and(|(_, _, b)| b.owner == assignment || b.owner == Hash64::default())
    {
        return Err(bad());
    }
    let mut unique = HashSet::new();
    for b in std::iter::once(&plan.funding).chain(plan.paid.iter().map(|row| &row.2)) {
        if b.slots.is_empty() || b.slots.len() > MAX_SLOTS || b.packets.is_empty() {
            return Err(bad());
        }
        for (name, hash) in &b.packets {
            if matches!(plan.slot_origin, SlotOrigin::AcceptedHandoverV1) {
                let (purpose, _, _) = role_spec(name)?;
                if (purpose == RecoveryPurpose::Role) != (b.owner == assignment) {
                    return Err(bad());
                }
            }
            if name.len() > 255
                || !name.ends_with(".packet")
                || name.starts_with("edge-booking-")
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
                || *hash == Hash64::default()
                || !unique.insert((b.owner, name))
                || unique.len() > 31
            {
                return Err(bad());
            }
        }
    }
    Ok(plan)
}

fn slots(batch: &Batch, origin: SlotOrigin, base: u64) -> io::Result<Vec<Slot>> {
    let offset = match origin {
        SlotOrigin::Absolute => 0,
        SlotOrigin::AcceptedHandoverV1 => base,
    };
    batch
        .slots
        .iter()
        .map(|&(start, end, load)| {
            if start == 0 || start >= end || load == [0; 9] {
                return Err(bad());
            }
            Ok(Slot { start: offset.checked_add(start).ok_or_else(bad)?, end: offset.checked_add(end).ok_or_else(bad)?, load })
        })
        .collect()
}

// A typed mandate, never a lifecycle packet. The descriptor commits to
// the exact bytes and the approved plan names its separate UTXO.
pub(super) const PREFIX: &str = "edge-consistent-";

pub(super) fn role_spec(name: &str) -> io::Result<(RecoveryPurpose, u8, u8)> {
    let raw = name.strip_prefix(PREFIX).and_then(|s| s.strip_suffix(".packet")).ok_or_else(bad)?;
    let [p, b'-', dealer, b'-', seat] = raw.as_bytes() else { return Err(bad()) };
    let purpose = *RecoveryPurpose::ORDERED.get(p.checked_sub(b'0').ok_or_else(bad)? as usize).ok_or_else(bad)?;
    let digit = |n: u8| n.checked_sub(b'0').filter(|v| *v < 4).ok_or_else(bad);
    Ok((purpose, digit(*dealer)?, digit(*seat)?))
}

trait Approval {
    fn digest(&self) -> Hash64;
    fn domain(&self) -> &'static [u8];
    fn verify_one(&self, approval: Consent<'_>) -> io::Result<()>;
}

impl Approval for Challenge {
    fn digest(&self) -> Hash64 {
        self.digest
    }
    fn domain(&self) -> &'static [u8] {
        DOMAIN
    }
    fn verify_one(&self, approval: Consent<'_>) -> io::Result<()> {
        self.verify(&[approval])
    }
}

impl Approval for scoped_consent::Challenge {
    fn digest(&self) -> Hash64 {
        self.digest
    }
    fn domain(&self) -> &'static [u8] {
        scoped_consent::DOMAIN
    }
    fn verify_one(&self, approval: Consent<'_>) -> io::Result<()> {
        self.verify(&[approval])
    }
}

fn sign_once(
    root: &Path,
    action: Hash64,
    challenge: &dyn Approval,
    payer: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    may_create: bool,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<[u8; MLDSA87_SIGNATURE_LEN]> {
    let intent = format!("edge-consent-{action}.intent");
    let signed = format!("edge-consent-{action}.signed");
    let saved = bounded_packet(&root.join(&signed), MLDSA87_SIGNATURE_LEN)?;
    let bytes = match bounded_packet(&root.join(&intent), 64)? {
        Some(digest) if digest == challenge.digest().as_byte_slice() => saved.ok_or_else(bad)?.try_into().map_err(|_| bad())?,
        None if may_create && saved.is_none() => {
            check()?;
            super::super::retain_once(root, &intent, challenge.digest().as_byte_slice())?;
            check()?;
            let sig =
                crate::gc2_bootstrap::sign_leaf(&payer.signing_key, challenge.digest().as_byte_slice(), challenge.domain(), [0; 32])
                    .map_err(|_| bad())?;
            super::super::retain_once(root, &signed, sig.as_slice())?;
            sig.as_slice().try_into().map_err(|_| bad())?
        }
        _ => return Err(invalid("SigningStateUncertain: TB1 consent cannot be replaced")),
    };
    challenge.verify_one(Consent { key: payer.verification_key.as_slice().try_into().map_err(|_| bad())?, signature: &bytes })?;
    check()?;
    Ok(bytes)
}

// A mandate uses a purpose and seat before the round exists. Once selected,
// only the canonical Consistent publication of this round can replace it.
pub(super) fn token_for_frame(purpose: RecoveryPurpose, round: Hash64, seat: usize, name: &str) -> Option<String> {
    if round == Hash64::default() || seat >= 4 {
        return None;
    }
    let suffix = name.strip_prefix("vss-")?.strip_prefix(&round.to_string())?.strip_prefix('-')?;
    let dealer = suffix.strip_suffix(&format!("-{seat}-2-0.packet"))?;
    let token = format!("{PREFIX}{}-{dealer}-{seat}.packet", purpose.ordinal());
    role_spec(&token).ok().map(|_| token)
}

fn check_batch<'a>(batch: &Batch, role: bool, seat: usize, rows: &mut impl Iterator<Item = (Hash64, &'a str)>) -> io::Result<()> {
    for (token, _) in &batch.packets {
        let (purpose, _, sender) = role_spec(token)?;
        if (purpose == RecoveryPurpose::Role) != role || sender as usize != seat || rows.next() != Some((batch.owner, token.as_str()))
        {
            return Err(bad());
        }
    }
    Ok(())
}

pub(super) fn scoped_binding(
    config: &Config,
    assignment: Hash64,
    owner: Hash64,
    name: &str,
    fee: &ConsistencyFee,
    entry: &kaspa_consensus_core::tx::UtxoEntry,
    round: Hash64,
) -> io::Result<Vec<u8>> {
    if (fee.purpose, fee.dealer, fee.sender) != role_spec(name)? {
        return Err(bad());
    }
    let scope = Duty::new(round, fee.dealer.into(), fee.sender.into())
        .and_then(|d| d.commitment(fee.point, fee.payer, fee.change, fee.mass))
        .ok_or_else(bad)?;
    borsh::to_vec(&(
        b"MISAKA/TB1/selected-consistent-reservation/v1".as_slice(),
        config.params.genesis.hash,
        config.params.consensus_params_id(),
        config.params.consensus_schedule_id(),
        assignment,
        owner,
        name,
        scope,
        fee.cap,
        fee.fee,
        fee.point,
        entry,
    ))
}

pub(super) mod sponsor;

// Paid purposes have their own owner. Resolve it only from the booked
// descriptor of this generation, never from a matching alias in another one.
pub(super) fn reserved_frame(fees: &Fees, genesis: Hash64, assignment: Hash64, token: &str) -> io::Result<Option<Hash64>> {
    let Some(policy) = &fees.policy else { return Ok(None) };
    for (id, name, _) in &fees.rows {
        if *id != assignment {
            continue;
        }
        let Some(digest) = descriptor_id(name) else { continue };
        if !policy.has_reservation(action_id(genesis, assignment, name)?) {
            continue;
        }
        let bytes = submitted_packet(&fees.journal, assignment, name, 1 << 20)?.ok_or_else(bad)?;
        let plan = descriptor(&bytes, digest, assignment)?;
        for batch in std::iter::once(&plan.funding).chain(plan.paid.iter().map(|row| &row.2)) {
            if batch.packets.iter().any(|(alias, _)| alias == token) {
                if !policy.has_reservation(action_id(genesis, batch.owner, token)?) {
                    return Err(bad());
                }
                return Ok(Some(batch.owner));
            }
        }
    }
    Ok(None)
}

// The approval token is never a spendable packet. A separate payer may
// only consume a published, duty-signed frame from its approved inbox.
#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub(super) fn pay_consistency(
    fees: &mut Fees,
    root: &Path,
    config: &Config,
    native: &dyn ConsensusApi,
    tip: Hash64,
    import: u64,
    owner: Hash64,
    token: &str,
    point: TransactionOutpoint,
    projection: &kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::Projection,
    epoch: &CommonVssEpoch,
    local: Option<(&Path, &[misaka_palw_remote::tb1_exposure::successor_dealer::common::edge::Publication])>,
    spent: &impl Fn(TransactionOutpoint) -> bool,
) -> io::Result<Option<Transaction>> {
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::{
        edge_contract::anchor::fees::consistency::PACKET_BYTES, selected_edges::Status,
    };
    let (purpose, dealer, sender) = role_spec(token)?;
    let i = purpose.ordinal() as usize;
    let daa = native.get_virtual_daa_score();
    if !carrier::enabled(&config.params, daa)
        || spent(point)
        || fees.original_v7_inputs.contains_key(&point)
        || (purpose == RecoveryPurpose::Role) != (owner == epoch.assignment)
    {
        return Ok(None);
    }
    let action = action_id(config.params.genesis.hash, owner, token)?;
    let Some(policy) = fees.policy.as_mut().filter(|policy| policy.has_reservation(action)) else { return Ok(None) };
    let Some(entry) = job_preflight::selected_coin(native, point)? else { return Ok(None) };
    let lane = if purpose == RecoveryPurpose::Role {
        &projection.progress().role
    } else if let Ok(Some(pair)) = &projection.progress().paid {
        &pair[i]
    } else {
        return Ok(None);
    };
    let Some((2, header, _)) = lane.publication() else { return Ok(None) };
    let round = projection.round(purpose)?;
    let duty = Duty::new(round, dealer.into(), sender.into()).ok_or_else(bad)?;
    let name = duty.name();
    if fees.named_packets.contains(&(epoch.assignment, name.clone())) || fees.named_packets.contains(&(owner, name.clone())) {
        return Err(bad());
    }
    let read = || -> io::Result<Option<Vec<u8>>> {
        let Some((custody, outbox)) = local else { return submitted_packet(root, owner, &name, PACKET_BYTES) };
        let mut rows = outbox.iter().filter(|row| row.name() == name);
        let Some(row) = rows.next() else { return Ok(None) };
        if rows.next().is_some() || row.purpose() != purpose || !row.active(projection, sender.into())? {
            return Err(bad());
        }
        row.recheck(custody, Some((epoch.assignment, sender.into())))?;
        Ok(Some(row.packet().to_vec()))
    };
    let Some(packet) = read()? else { return Ok(None) };
    let cut = Hash64::from_bytes(header.block);
    if !duty.verifies(cut, &epoch.keys[sender as usize], &packet) {
        return Err(bad());
    }
    let clock = CandidateGuard::for_packet(&packet, native.palw_producer_read_generation_v1())?;
    let key = &fees.payer.verification_key;
    let (prepared, cost) = price(config, key, point, &entry, packet, fees.cap).map_err(io::Error::other)?;
    check_group_mass(std::slice::from_ref(&cost), config.params.max_block_mass)?;
    let fee = ConsistencyFee {
        purpose,
        dealer,
        sender,
        point,
        payer: kaspa_hashes::blake2b_512_address_payload(key.as_slice()),
        fee: cost.fee_sompi,
        change: cost.change_sompi,
        mass: cost.storage_mass,
        cap: fees.cap,
    };
    let scope = scoped_binding(config, epoch.assignment, owner, token, &fee, &entry, round)?;
    // reserve() compares all costs and the original scope. Never allocate
    // a fresh action after the group was committed.
    let record =
        reservation(action, &scope, &[(point, entry.clone())], SourceClass::NativeTb1Reservation, &prepared, tip, import, daa)?;
    policy.reserve(root, config, record)?;
    let binding = named_binding(config, owner, token, fees.cap, point, &entry, prepared.unsigned_transaction())?;
    let check = |tx: &Transaction, signed: bool| -> io::Result<()> {
        clock.check(native)?;
        handover_votes::current(native, tip, import)?;
        let Some((_, candidate, statuses)) = projection.next_service_clock(native)? else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        if statuses[i] != Some(Status::Pending)
            || native.get_virtual_daa_score() != daa
            || native.is_consensus_in_transitional_ibd_state()
            || spent(point)
            || job_preflight::selected_coin(native, point)?.as_ref() != Some(&entry)
            || native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
            || !native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
            || read()?.as_deref() != Some(tx.payload.as_slice())
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut checked = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if checked || state.state_root() != projection.receipt().selected.state_root {
                return Err(bad());
            }
            let grants = state.tb1_fee_grants_at_parent(&config.params, native, candidate)?;
            checked = if signed { grants.permits(tx) } else { grants.permits_unsigned(tx) };
            if !checked {
                return Err(bad());
            }
            Ok(())
        })?;
        if !checked {
            return Err(bad());
        }
        projection.check_view(native)?;
        handover_votes::current(native, tip, import)?;
        clock.check(native)
    };
    let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
    let legacy = format!("{lock}.borsh");
    let reserved = bounded_packet(&root.join(&lock), 64)?.is_some();
    let current = || {
        policy.verify_held(action)?;
        check(prepared.unsigned_transaction(), false)
    };
    // The selected duty commits to costs and round before a consistency
    // packet exists. Bind its later exact carrier without changing either ID.
    current()?;
    let pair = borsh::to_vec(&(action, autonomy_policy::digest(&scope), autonomy_policy::digest(&binding)))?;
    super::super::retain_once(root, &format!("resident-consistency-v1-{action}"), &pair)?;
    let tx = action_journal::sign_checked(root, action, &binding, &legacy, reserved, &prepared, &fees.payer, current, || {
        current()?;
        super::super::retain_once(root, &lock, blake2b_simd::blake2b(&prepared.unsigned_transaction().payload).as_bytes())?;
        clock.check(native)
    })?;
    check(&tx, true)?;
    policy.check_shared_send(&tx)?;
    policy.note_signed_change(root, action, &tx)?;
    if !common_publication_ready(config, native, tip, &name, &tx)? {
        return Ok(None);
    }
    handover_votes::current(native, tip, import)?;
    Ok(Some(tx))
}

#[expect(clippy::too_many_arguments, reason = "Keep the existing role, ownership and deadline inputs explicit at this boundary.")]
pub(super) fn prepare(
    fees: &mut Fees,
    root: &Path,
    config: &Config,
    native: &dyn ConsensusApi,
    tip: Hash64,
    import: u64,
    assignment: Hash64,
    name: &str,
    id: Hash64,
    point: TransactionOutpoint,
    entry: &kaspa_consensus_core::tx::UtxoEntry,
    new_payload_admission: bool,
    spent: &impl Fn(TransactionOutpoint) -> bool,
) -> io::Result<Option<Vec<u8>>> {
    if !carrier::enabled(&config.params, native.get_virtual_daa_score()) {
        return Ok(None);
    }
    let Some(bytes) = submitted_packet(root, assignment, name, 1 << 20)? else { return Ok(None) };
    let plan = descriptor(&bytes, id, assignment)?;
    let policy = fees.policy.as_mut().ok_or_else(bad)?;
    policy.check_configured(&config.params)?;
    if fees.original_v7_inputs.contains_key(&point) {
        return Err(bad());
    }
    let clock = CandidateGuard::for_packet(carrier::TAG, native.palw_producer_read_generation_v1())?;
    let action = action_id(config.params.genesis.hash, assignment, name)?;
    let retained = policy.has_reservation(action);
    if !retained && !new_payload_admission {
        return Ok(None);
    }
    let mut inputs = vec![(point, entry.clone())];
    let mut seen = HashSet::from([point]);
    let scoped = plan.funding.packets[0].0.starts_with(PREFIX);
    let mut future = Vec::new();
    let mut widths = Vec::new();
    let mut priced = Vec::new();
    let mut records = Vec::new();
    let mut remaining = config.params.max_block_mass as usize;
    let daa = native.get_virtual_daa_score();
    let mut coins = [Vec::new(), Vec::new()];
    for (index, batch) in std::iter::once(&plan.funding).chain(plan.paid.iter().map(|row| &row.2)).enumerate() {
        for (packet_name, expected) in &batch.packets {
            let src = fees
                .rows
                .iter()
                .find(|(owner, n, _)| *owner == batch.owner && n == packet_name)
                .and_then(|row| row.2)
                .ok_or_else(bad)?;
            if !seen.insert(src) || fees.original_v7_inputs.contains_key(&src) {
                return Err(bad());
            }
            let Some(packet) = submitted_packet(root, batch.owner, packet_name, remaining)? else { return Ok(None) };
            remaining = remaining.checked_sub(packet.len()).ok_or_else(bad)?;
            if blake2b_simd::blake2b(&packet).as_bytes() != expected.as_byte_slice() {
                return Err(bad());
            }
            if packet_name.starts_with(PREFIX) != scoped {
                return Err(bad());
            }
            if scoped {
                let (purpose, dealer, sender) = role_spec(packet_name)?;
                if (purpose == RecoveryPurpose::Role) != (index == 0)
                    || packet != [b"TB1CFQ01".as_slice(), &[purpose.ordinal() as u8, dealer, sender]].concat()
                {
                    return Err(bad());
                }
                let Some(coin) = job_preflight::selected_coin(native, src)? else { return Ok(None) };
                let key = &fees.payer.verification_key;
                let (cost, width) = kaspa_pq_validator_core::palw_carrier::quote_consistency_fee(config, key, src, &coin, fees.cap)
                    .map_err(io::Error::other)?;
                check_group_mass(std::slice::from_ref(&cost), config.params.max_block_mass)?;
                future.push(ConsistencyFee {
                    purpose,
                    dealer,
                    sender,
                    point: src,
                    payer: kaspa_hashes::blake2b_512_address_payload(key.as_slice()),
                    fee: cost.fee_sompi,
                    change: cost.change_sompi,
                    mass: cost.storage_mass,
                    cap: fees.cap,
                });
                widths.push((batch.owner, packet_name, width));
                inputs.push((src, coin));
                coins[index].push((src.transaction_id.as_bytes(), src.index));
                continue;
            }
            if let Some(seat) = (0..4u8).find(|s| *packet_name == format!("duty-key-{s}.packet"))
                && (index != 0 || !native.palw_tb1_check_duty_key_packet(tip, assignment, seat, &packet)?)
            {
                return Ok(None);
            }
            let Some(coin) = job_preflight::selected_coin(native, src)? else { return Ok(None) };
            let (prepared, quote) =
                price(config, &fees.payer.verification_key, src, &coin, packet, fees.cap).map_err(io::Error::other)?;
            check_group_mass(std::slice::from_ref(&quote), config.params.max_block_mass)?;
            let binding = named_binding(config, batch.owner, packet_name, fees.cap, src, &coin, prepared.unsigned_transaction())?;
            records.push(reservation(
                action_id(config.params.genesis.hash, batch.owner, packet_name)?,
                &binding,
                &[(src, coin.clone())],
                SourceClass::NativeTb1Reservation,
                &prepared,
                tip,
                import,
                daa,
            )?);
            coins[index].push((src.transaction_id.as_bytes(), src.index));
            inputs.push((src, coin));
            priced.push((batch.owner, prepared, quote));
        }
    }
    let check = || {
        clock.check(native)?;
        handover_votes::current(native, tip, import)?;
        if native.is_consensus_in_transitional_ibd_state() || native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Snapshot the global lock list once per check, not once per input.
        let locks = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        if locks.iter().any(|out| seen.contains(out))
            || inputs.iter().any(|(out, coin)| {
                spent(*out)
                    || native.get_virtual_utxo_entry(*out).as_ref() != Some(coin)
                    || native.palw_bond_payout_payload_v2(PalwBondKeyV2(*out)).is_some()
            })
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        handover_votes::current(native, tip, import)?;
        clock.check(native)
    };
    check()?;
    // Materialize once at the selected handover. Keep these exact slices
    // through consent, fee quotation and encoding; a retry never advances
    // the start to compensate for elapsed time.
    let resolved = std::cell::OnceCell::<[Vec<Slot>; 2]>::new();
    let request = || -> io::Result<BookingRequest<'_>> {
        let [role_slots, paid_slots] = resolved.get().ok_or_else(bad)?;
        Ok(BookingRequest {
            role: plan.role,
            funding: Funding { owner: assignment.as_bytes(), coins: &coins[0], duties: role_slots },
            paid: plan.paid.as_ref().map(|(exec, panel, b)| PaidRequest {
                exec: *exec,
                panel: *panel,
                funding: Funding { owner: b.owner.as_bytes(), coins: &coins[1], duties: paid_slots },
            }),
        })
    };
    let projection = prepare_booking_from(&config.params, native, tip, assignment, plan.role, |base| {
        let role = slots(&plan.funding, plan.slot_origin, base)?;
        let paid = plan.paid.as_ref().map(|row| slots(&row.2, plan.slot_origin, base)).transpose()?.unwrap_or_default();
        resolved.set([role, paid]).map_err(|_| bad())?;
        let req = request()?;
        Ok((req.funding, req.paid))
    })?;
    if projection.progress().paid.as_ref().map_err(|_| bad())?.is_some() != plan.paid.is_some() {
        return Err(bad());
    }
    let key = &fees.payer.verification_key;
    let payer_address = kaspa_hashes::blake2b_512_address_payload(key.as_slice());
    let quotes = priced
        .iter()
        .map(|(owner, prepared, cost)| {
            let unsigned = prepared.unsigned_transaction();
            HolderQuote {
                reservation: *owner,
                payer_address,
                packet: &unsigned.payload,
                unsigned,
                fee: cost.fee_sompi,
                change: cost.change_sompi,
                cap: fees.cap,
            }
        })
        .collect::<Vec<_>>();
    let budget = HolderBudget { quotes: &quotes, total_cap: plan.total_cap };
    let challenge: Box<dyn Approval> = if scoped {
        let approval = projection.consistency_reservation_challenge(&config.params, native, &future, plan.total_cap)?;
        if approval.payers != [payer_address] || widths.len() != future.len() || inputs.len() != future.len() + 1 {
            return Err(bad());
        }
        for ((fee, (owner, token, width)), (src, coin)) in future.iter().zip(widths).zip(inputs.iter().skip(1)) {
            let binding = scoped_binding(config, assignment, owner, token, fee, coin, projection.round(fee.purpose)?)?;
            records.push(autonomy_policy::priced_reservation(
                action_id(config.params.genesis.hash, owner, token)?,
                &binding,
                &[(*src, coin.clone())],
                SourceClass::NativeTb1Reservation,
                fee.fee,
                coin.amount,
                width,
                tip,
                import,
                daa,
            )?);
        }
        Box::new(approval)
    } else {
        let approval = projection.reservation_challenge(native, &budget)?;
        if approval.payers != [payer_address] {
            return Err(bad());
        }
        Box::new(approval)
    };
    let encode = |signature: &[u8; MLDSA87_SIGNATURE_LEN]| {
        let consent = [Consent { key: key.as_slice().try_into().map_err(|_| bad())?, signature }];
        if scoped {
            carrier::encode_consistency(tip, &request()?, &future, plan.total_cap, &consent)
        } else {
            carrier::encode(tip, &request()?, &budget, &consent)
        }
    };
    let booking = |packet| {
        let (prepared, quote) = price(config, key, point, entry, packet, fees.cap).map_err(io::Error::other)?;
        check_group_mass(&[quote], config.params.max_block_mass)?;
        let binding = named_binding(config, assignment, name, fees.cap, point, entry, prepared.unsigned_transaction())?;
        reservation(action, &binding, &[(point, entry.clone())], SourceClass::SpendableNative, &prepared, tip, import, daa)
    };
    // Size the envelope without exposing a signature. On replay only the
    // exact durable signed packet can match the committed binding.
    if !retained {
        records.insert(0, booking(encode(&[0; MLDSA87_SIGNATURE_LEN])?)?);
        policy.check_booking_group(config, &records)?;
        records.remove(0);
    }
    let signature = sign_once(root, action, challenge.as_ref(), &fees.payer, !retained, check)?;
    let wire = encode(&signature)?;
    records.insert(0, booking(wire.clone())?);
    check()?;
    policy.reserve_booking_group(root, config, records)?;
    check()?;
    Ok(Some(wire))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handover_slots_are_absolute_once_and_cannot_roll_over() {
        let mut batch = Batch { owner: Hash64::from_u64_word(1), packets: vec![], slots: vec![(5, 8, [2; 9])] };
        let relative = SlotOrigin::AcceptedHandoverV1;
        let at = |origin, base| {
            let s = slots(&batch, origin, base).unwrap()[0];
            (s.start, s.end, s.load)
        };
        assert_eq!(at(SlotOrigin::Absolute, 600), (5, 8, [2; 9]));
        assert_eq!(at(relative, 600), (605, 608, [2; 9]));
        let once = slots(&batch, relative, 600).unwrap()[0];
        assert_eq!(once.start, batch.slots[0].0 + 600);
        assert_eq!(at(relative, 610), (615, 618, [2; 9]));
        assert!(slots(&batch, relative, u64::MAX - 7).is_err());
        for (start, end, load) in [(0, 8, [1; 9]), (5, 5, [1; 9]), (5, 6, [0; 9])] {
            batch.slots = vec![(start, end, load)];
            assert!(slots(&batch, relative, 20).is_err());
        }
    }

    #[test]
    fn sponsor_must_cover_exact_sender_owner_purpose_and_order() {
        let id = Hash64::from_u64_word;
        let a = "edge-consistent-2-0-3.packet";
        let b = "edge-consistent-2-1-3.packet";
        let batch = Batch { owner: id(1), packets: vec![(a.into(), id(2)), (b.into(), id(3))], slots: vec![] };
        let rows = [(id(1), a), (id(1), b)];
        assert!(check_batch(&batch, true, 3, &mut rows.into_iter()).is_ok());
        assert!(check_batch(&batch, false, 3, &mut rows.into_iter()).is_err());
        assert!(check_batch(&batch, true, 2, &mut rows.into_iter()).is_err());
        assert!(check_batch(&batch, true, 3, &mut rows.into_iter().rev()).is_err());
        assert!(check_batch(&batch, true, 3, &mut rows.into_iter().take(1)).is_err());
        assert!(check_batch(&batch, true, 3, &mut [(id(2), a), (id(1), b)].into_iter()).is_err());
    }

    #[test]
    fn only_selected_consistent_names_resolve_to_the_pre_cut_token() {
        let round = Hash64::from_u64_word(9);
        let frame = format!("vss-{round}-1-3-2-0.packet");
        let resolve = |name: &str| token_for_frame(RecoveryPurpose::Role, round, 3, name);
        assert_eq!(resolve(&frame).as_deref(), Some("edge-consistent-2-1-3.packet"));
        for suffix in ["01-3-2-0", "4-3-2-0", "1-0-2-0", "1-3-1-0", "1-3-2-1", "1-3-2-0.packet"] {
            assert!(resolve(&format!("vss-{round}-{suffix}.packet")).is_none());
        }
        assert!(token_for_frame(RecoveryPurpose::Role, Hash64::from_u64_word(8), 3, &frame).is_none());
        assert!(token_for_frame(RecoveryPurpose::Role, round, 4, &frame).is_none());
    }

    #[test]
    fn scoped_tokens_and_signature_domains_cannot_be_substituted() {
        assert!(role_spec("edge-consistent-2-1-3.packet").unwrap() == (RecoveryPurpose::Role, 1, 3));
        for token in ["0-1-4", "3-0-1", "02-1-1", "2-0-2-1", "1-4-3", "1-A-0"] {
            assert!(role_spec(&format!("{PREFIX}{token}.packet")).is_err());
        }
        let dir = tempfile::tempdir().unwrap();
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([65; 32]);
        let action = Hash64::from_u64_word(7);
        let scoped = scoped_consent::Challenge {
            digest: Hash64::from_u64_word(9),
            payers: vec![kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice())],
        };
        let first = sign_once(dir.path(), action, &scoped, &key, true, || Ok(())).unwrap();
        let legacy = Challenge { digest: scoped.digest, payers: scoped.payers.clone() };
        assert!(sign_once(dir.path(), action, &legacy, &key, true, || Ok(())).is_err());
        assert_eq!(first, sign_once(dir.path(), action, &scoped, &key, false, || Ok(())).unwrap());
    }

    #[test]
    fn descriptor_is_bound_to_owner_bytes_and_unique_names() {
        let id = Hash64::from_u64_word;
        let mut body = serde_json::json!({
            "role":{"start_edges":2,"phase_edges":[2,2,2,2],"first_freeze":13,"max_edges":22,"freeze_lead_daa":2,"rates":[1,2,3,4]},
            "funding":{"owner":id(1),"packets":[["duty-key-1.packet",id(3)]],"slots":[[1,2,[1,2,3,4,5,6,7,8,9]]]},
            "total_cap":23
        });
        let bytes = serde_json::to_vec(&body).unwrap();
        let digest = autonomy_policy::plan_id(&bytes);
        assert_eq!(descriptor_id(&format!("edge-booking-{digest}.packet")), Some(digest));
        assert!(descriptor(&bytes, digest, id(1)).is_ok());
        assert!(descriptor(&bytes, digest, id(2)).is_err());
        assert!(descriptor(&bytes, id(4), id(1)).is_err());
        for origin in ["current_tip", "accepted_handover_v1"] {
            let mut changed = body.clone();
            changed["slot_origin"] = serde_json::json!(origin);
            let bytes = serde_json::to_vec(&changed).unwrap();
            assert!(descriptor(&bytes, autonomy_policy::plan_id(&bytes), id(1)).is_err());
        }
        body["funding"]["packets"] = serde_json::json!([["duty-key-1.packet", id(3)], ["duty-key-1.packet", id(4)]]);
        let bytes = serde_json::to_vec(&body).unwrap();
        assert!(descriptor(&bytes, autonomy_policy::plan_id(&bytes), id(1)).is_err());
    }

    #[test]
    fn consent_requires_same_selected_digest_and_intact_journal() {
        let dir = tempfile::tempdir().unwrap();
        let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([15; 32]);
        let action = Hash64::from_u64_word(1);
        let mut challenge = Challenge {
            digest: Hash64::from_u64_word(2),
            payers: vec![kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice())],
        };
        let run = |c: &Challenge| sign_once(dir.path(), action, c, &key, true, || Ok(()));
        // Neither a drained policy nor loss of both journals permits signing.
        let restore = || sign_once(dir.path(), action, &challenge, &key, false, || Ok(()));
        assert!(restore().is_err());
        let first = run(&challenge).unwrap();
        assert_eq!(restore().unwrap(), first);
        assert_eq!(run(&challenge).unwrap(), first);
        challenge.digest = Hash64::from_u64_word(3);
        assert!(run(&challenge).is_err());
        challenge.digest = Hash64::from_u64_word(2);
        let path = dir.path().join(format!("edge-consent-{action}.signed"));
        std::fs::write(&path, [0; MLDSA87_SIGNATURE_LEN]).unwrap();
        assert!(run(&challenge).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(run(&challenge).is_err());
        assert!(!path.exists());
    }
}
