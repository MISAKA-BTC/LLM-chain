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
            consent::{Challenge, Consent, DOMAIN},
            fees::{HolderBudget, HolderQuote},
            prepare_booking,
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
    role: ServiceTemplate,
    funding: Batch,
    paid: Option<(ServiceTemplate, ServiceTemplate, Batch)>,
    total_cap: u64,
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

fn slots(batch: &Batch) -> Vec<Slot> {
    batch.slots.iter().map(|&(start, end, load)| Slot { start, end, load }).collect()
}

fn sign_once(
    root: &Path,
    action: Hash64,
    challenge: &Challenge,
    payer: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    may_create: bool,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<[u8; MLDSA87_SIGNATURE_LEN]> {
    let intent = format!("edge-consent-{action}.intent");
    let signed = format!("edge-consent-{action}.signed");
    let saved = bounded_packet(&root.join(&signed), MLDSA87_SIGNATURE_LEN)?;
    let bytes = match bounded_packet(&root.join(&intent), 64)? {
        Some(digest) if digest == challenge.digest.as_byte_slice() => saved.ok_or_else(bad)?.try_into().map_err(|_| bad())?,
        None if may_create && saved.is_none() => {
            check()?;
            super::super::retain_once(root, &intent, challenge.digest.as_byte_slice())?;
            check()?;
            let sig = libcrux_ml_dsa::ml_dsa_87::sign(&payer.signing_key, challenge.digest.as_byte_slice(), DOMAIN, [0; 32])
                .map_err(|_| bad())?;
            super::super::retain_once(root, &signed, sig.as_slice())?;
            sig.as_slice().try_into().map_err(|_| bad())?
        }
        _ => return Err(invalid("SigningStateUncertain: TB1 consent cannot be replaced")),
    };
    challenge.verify(&[Consent { key: payer.verification_key.as_slice().try_into().map_err(|_| bad())?, signature: &bytes }])?;
    check()?;
    Ok(bytes)
}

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
            if let Some(seat) = (0..4u8).find(|s| *packet_name == format!("duty-key-{s}.packet")) {
                if index != 0 || !native.palw_tb1_check_duty_key_packet(tip, assignment, seat, &packet)? {
                    return Ok(None);
                }
            }
            let Some(coin) = native.get_virtual_utxo_entry(src) else { return Ok(None) };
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
    let role_slots = slots(&plan.funding);
    let paid_slots = plan.paid.as_ref().map(|row| slots(&row.2)).unwrap_or_default();
    let request = || BookingRequest {
        role: plan.role,
        funding: Funding { owner: assignment.as_bytes(), coins: &coins[0], duties: &role_slots },
        paid: plan.paid.as_ref().map(|(exec, panel, b)| PaidRequest {
            exec: *exec,
            panel: *panel,
            funding: Funding { owner: b.owner.as_bytes(), coins: &coins[1], duties: &paid_slots },
        }),
    };
    let projection = prepare_booking(&config.params, native, tip, assignment, request())?;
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
    let challenge = projection.reservation_challenge(native, &budget)?;
    if challenge.payers != [payer_address] {
        return Err(bad());
    }
    let encode = |signature: &[u8; MLDSA87_SIGNATURE_LEN]| {
        carrier::encode(tip, &request(), &budget, &[Consent { key: key.as_slice().try_into().map_err(|_| bad())?, signature }])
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
    let signature = sign_once(root, action, &challenge, &fees.payer, !retained, check)?;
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
