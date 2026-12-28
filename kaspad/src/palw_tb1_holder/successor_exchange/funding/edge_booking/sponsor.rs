//! A selected v4 Holder may carry a second, independently signed fee plan.
//! It never inherits the resident's wallet, change, or continuation rights.
use super::*;
use std::os::unix::fs::PermissionsExt;

fn private_dir(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && meta.permissions().mode() & 0o077 == 0 => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(bad()),
    }
}

pub(in crate::palw_tb1_holder::successor_exchange::funding) fn open(
    custody: &Path,
    resident: &Fees,
    worker: Hash64,
    config: &Config,
    epoch: &CommonVssEpoch,
    seat: usize,
) -> io::Result<Option<Fees>> {
    let assignment = epoch.assignment;
    let dir = custody.join(format!("edge-sponsor-{assignment}"));
    let pin = format!("edge-payer-{assignment}");
    let retained = bounded_packet(&custody.join(&pin), 64)?;
    if !private_dir(&dir)? {
        return if retained.is_some() { Err(bad()) } else { Ok(None) };
    }
    let genesis = config.params.genesis.hash;
    let fees = Fees::open(&dir, genesis, false, None)?.ok_or_else(bad)?;
    let policy = fees.policy.as_ref().ok_or_else(bad)?;
    policy.check_configured(&config.params)?;
    if fees.payer.verification_key.as_slice() == resident.payer.verification_key.as_slice()
        || !fees.role_publication_policies.is_empty()
        || !fees.resident_policies.is_empty()
        || !fees.resident_job_policies.is_empty()
        || !fees.resident_lease_policies.is_empty()
        || !fees.resident_mining_policies.is_empty()
        || !fees.minimal_randomness_policies.is_empty()
        || !fees.minimal_review_policies.is_empty()
        || !fees.minimal_miner_policies.is_empty()
        || !fees.v7_role_sources.is_empty()
        || !fees.income_rows.is_empty()
        || fees.named_inputs.len() != fees.rows.len()
        || !fees.named_inputs.is_disjoint(&resident.named_inputs)
        || resident.policy.as_ref().is_none_or(|p| !p.independent_of(&fees.named_inputs))
        || !policy.has_only_sources(&fees.named_inputs)
        || policy.has_continuation()
        || dir.join("common-fees-next.json").try_exists()?
    {
        return Err(bad());
    }
    let (owner, name, _) = fees.rows.first().ok_or_else(bad)?;
    if *owner != assignment || !private_dir(&dir.join(format!("approved-{assignment}")))? {
        return Err(bad());
    }
    let bytes = submitted_packet(&dir, assignment, name, 1 << 20)?.ok_or_else(bad)?;
    let desc = descriptor(&bytes, descriptor_id(name).ok_or_else(bad)?, assignment)?;
    let mut rows = fees.rows.iter().skip(1);
    for (index, batch) in std::iter::once(&desc.funding).chain(desc.paid.iter().map(|r| &r.2)).enumerate() {
        if !private_dir(&dir.join(format!("approved-{}", batch.owner)))? {
            return Err(bad());
        }
        check_batch(batch, index == 0, seat, &mut rows.by_ref().map(|(o, n, _)| (*o, n.as_str())))?;
    }
    if rows.next().is_some() {
        return Err(bad());
    }
    let id = autonomy_policy::plan_id(&borsh::to_vec(&(genesis, assignment, worker, seat as u64, policy.sponsor_id()))?);
    if let Some(bytes) = retained {
        if bytes != id.as_byte_slice() {
            return Err(bad());
        }
    } else {
        super::super::super::retain_once(custody, &pin, id.as_byte_slice())?;
    }
    Ok(Some(fees))
}

pub(in crate::palw_tb1_holder::successor_exchange::funding) fn book(
    fees: &mut Fees,
    native: &dyn ConsensusApi,
    config: &Config,
    tip: Hash64,
    import: u64,
    epoch: &CommonVssEpoch,
    admission: bool,
    spent: &impl Fn(TransactionOutpoint) -> bool,
) -> io::Result<Option<Transaction>> {
    let (assignment, name, Some(point)) = fees.rows.first().cloned().ok_or_else(bad)? else { return Err(bad()) };
    let root = fees.journal.clone();
    let Some(entry) = job_preflight::selected_coin(native, point)? else { return Ok(None) };
    let daa = native.get_virtual_daa_score();
    let clock = CandidateGuard::for_packet(carrier::TAG, native.palw_producer_read_generation_v1())?;
    let current = || {
        clock.check(native)?;
        handover_votes::current(native, tip, import)?;
        check_role_source(native, point, &entry, spent)?;
        if daa != native.get_virtual_daa_score()
            || native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
            || (entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    daa,
                    config.params.coinbase_spend_maturity(),
                    None,
                ))
            || !matches!(super::super::super::edge_review::selected(native,tip,import,epoch),Err(e) if e.kind()==io::ErrorKind::WouldBlock)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        clock.check(native)
    };
    current()?;
    let Some(packet) = prepare(
        fees,
        &root,
        config,
        native,
        tip,
        import,
        assignment,
        &name,
        descriptor_id(&name).ok_or_else(bad)?,
        point,
        &entry,
        admission,
        spent,
    )?
    else {
        return Ok(None);
    };
    let (prepared, cost) = price(config, &fees.payer.verification_key, point, &entry, packet, fees.cap).map_err(io::Error::other)?;
    check_group_mass(&[cost], config.params.max_block_mass)?;
    let action = action_id(config.params.genesis.hash, assignment, &name)?;
    let binding = named_binding(config, assignment, &name, fees.cap, point, &entry, prepared.unsigned_transaction())?;
    let policy = fees.policy.as_mut().filter(|p| p.has_reservation(action)).ok_or_else(bad)?;
    policy.reserve(
        &root,
        config,
        reservation(action, &binding, &[(point, entry.clone())], SourceClass::SpendableNative, &prepared, tip, import, daa)?,
    )?;
    let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
    let reserved = bounded_packet(&root.join(&lock), 64)?.is_some();
    let tx = action_journal::sign_checked(
        &root,
        action,
        &binding,
        &format!("{lock}.borsh"),
        reserved,
        &prepared,
        &fees.payer,
        current,
        || {
            current()?;
            super::super::super::retain_once(
                &root,
                &lock,
                blake2b_simd::blake2b(&prepared.unsigned_transaction().payload).as_bytes(),
            )?;
            current()
        },
    )?;
    current()?;
    policy.note_signed_change(&root, action, &tx)?;
    policy.check_shared_send(&tx)?;
    Ok(Some(tx))
}
