//! Optional per-packet fee authority for the selected common assignment.
use super::{Exchange, handover_votes, read_key};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::Config,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::{
        common_role::RoleSource,
        ready_carrier,
        rebootstrap::RecoveryPurpose,
        vss_public::{funding, successor_ready::CommonVssEpoch},
    },
    tx::{Transaction, TransactionOutpoint},
};
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    genesis: Hash64,
    maximum_fee_sompi: u64,
    entries: Vec<Entry>,
}

#[derive(PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    assignment: Hash64,
    packet: String,
    outpoint: String,
}

pub(super) struct Fees {
    rows: Vec<(Hash64, String, Option<TransactionOutpoint>)>,
    /// One bounded history scan per authorized fee entry, across role handovers.
    batch_cursors: Vec<Option<Hash64>>,
    next: usize,
    cap: u64,
    payer: libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_fee_plan(path: &Path) -> io::Result<Option<Plan>> {
    let Some(bytes) = bounded_packet(path, 1024 * 1024)? else { return Ok(None) };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

impl Fees {
    pub fn open(root: &Path, genesis: Hash64, allow_extension: bool) -> io::Result<Option<Self>> {
        let Some(mut plan) = read_fee_plan(&root.join("common-fees.json"))? else { return Ok(None) };
        if plan.genesis != genesis || plan.maximum_fee_sompi == 0 || plan.entries.is_empty() {
            return Err(invalid("invalid common TB1 fee authority"));
        }
        // The selected custodian keeps its original key, configuration and signed outbox.
        // Each added packet goes through the same input and packet uniqueness checks below.
        if allow_extension && let Some(next) = read_fee_plan(&root.join("common-fees-next.json"))? {
            if next.genesis != plan.genesis || next.maximum_fee_sompi != plan.maximum_fee_sompi
                || next.entries.len() <= plan.entries.len() || !next.entries.starts_with(&plan.entries)
            {
                return Err(invalid("isolated TB1 fee extension changes the original authority"));
            }
            plan = next;
        }
        let mut inputs = HashSet::new();
        let mut packets = HashSet::new();
        let mut rows = Vec::new();
        for e in plan.entries {
            let point = if e.outpoint=="gc2-reservation" {
                if !is_gc2_packet(&e.packet){return Err(invalid("GC2 reservation may fund only a named GC2 service packet"));}
                None
            } else {
                let point=crate::palw_producer::parse_outpoint(&e.outpoint).map_err(io::Error::other)?;
                if !inputs.insert(point) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id){
                    return Err(invalid("duplicate or ineligible fee input"));
                }
                Some(point)
            };
            if !packets.insert((e.assignment, e.packet.clone()))
                || e.packet.is_empty()
                || e.packet.len() > 255
                || !e.packet.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
            {
                return Err(invalid("duplicate or invalid common fee input or packet name"));
            }
            rows.push((e.assignment, e.packet, point));
        }
        let payer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair(read_key(&root.join("ready-fee.seed"))?);
        Ok(Some(Self { batch_cursors: vec![None; rows.len()], rows, next: 0, cap: plan.maximum_fee_sompi, payer }))
    }
}

fn submitted_packet(root: &Path, assignment: Hash64, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    bounded_packet(&root.join(format!("approved-{assignment}")).join(name), limit)
}

pub(super) fn bounded_packet(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() > limit as u64 {
        return Err(invalid("invalid signed common TB1 packet"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(invalid("oversized signed common TB1 packet"));
    }
    Ok(Some(bytes))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Publication {
    Freeze,
    Batch,
    Reference,
}

impl Publication {
    fn from_name(name: &str) -> Option<(Self, Hash64)> {
        let stem = name.strip_suffix(".packet")?;
        let (stage, raw) = if let Some(round) = stem.strip_prefix("release-batch-") {
            (Self::Batch, round)
        } else if let Some(round) = stem.strip_prefix("freeze-certificate-") {
            (Self::Freeze, round)
        } else {
            (Self::Reference, stem.strip_prefix("certificate-reference-")?)
        };
        let round: Hash64 = raw.parse().ok()?;
        (round.to_string() == raw).then_some((stage, round))
    }
}

/// Compare with the transaction reconstructed under the live fee authority.
/// The carrier signer is deterministic. Comparing the full wire encoding also
/// checks signature, change and mass if a configuration or UTXO changed.
fn retain_funded_transaction(root: &Path, point: TransactionOutpoint, tx: &Transaction) -> io::Result<()> {
    let name = format!("common-fee-{}-{}.borsh", point.transaction_id, point.index);
    let bytes = borsh::to_vec(tx)?;
    match bounded_packet(&root.join(&name), bytes.len())? {
        Some(previous) if previous == bytes => Ok(()),
        Some(_) => Err(invalid("funded TB1 transaction differs from the signed outbox")),
        None => super::retain_once(root, &name, &bytes),
    }
}

fn is_gc2_packet(name:&str)->bool {
    matches!(name,"gc2-preparation.packet"|"gc2-close.packet"|"gc2-consent.packet"|"gc2-batch.packet"|"gc2-certificate.packet")
        || name.starts_with("gc2-vss-") || name.starts_with("gc2-ready-")
}
fn gc2_packet(root:&Path,native:&dyn ConsensusApi,tip:Hash64,slot:Hash64,name:&str)->io::Result<Option<Vec<u8>>> {
    use kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2PublicationAction;
    let reference=match name{"gc2-preparation.packet"=>Some(Gc2PublicationAction::Preparation),
        "gc2-close.packet"=>Some(Gc2PublicationAction::Close),"gc2-certificate.packet"=>Some(Gc2PublicationAction::Certificate),_=>None};
    if let Some(action)=reference{return native.palw_gc2_publication_payload_v1(tip,slot,action);}
    if !is_gc2_packet(name){return Ok(None);}
    let limit=if matches!(name,"gc2-consent.packet"|"gc2-batch.packet"){65536}else{
        kaspa_consensus_core::palw_tb1::vss_public::funding::MAX_PACKET_BYTES.max(kaspa_consensus_core::palw_tb1::ready_carrier::READY_PACKET_BYTES)};
    bounded_packet(&root.join(format!("gc2-{slot}-{name}")),limit)
}
#[allow(clippy::too_many_arguments)]
fn gc2_budget_transaction(root:&Path,native:&dyn ConsensusApi,config:&Config,tip:Hash64,epoch:u64,slot:Hash64,name:&str,
    packet:&[u8],cap:u64,payer:&libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,spent:&impl Fn(TransactionOutpoint)->bool)->io::Result<Option<Transaction>> {
    use kaspa_consensus_core::{palw_state_v2::gc2_dealer_publication::Gc2StageFunding,tx::PopulatedTransaction};
    let payer_id=kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref());
    let digest=blake2b_simd::blake2b(packet);let mut hints=None;
    native.palw_tb1_read_schedule_state(tip,tip,&mut |state|{
        if let Some(context)=state.gc2_publication_context(&config.params,tip,slot)?{hints=Some(state.gc2_stage_wallet_sources(&context)?);}
        Ok(())
    })?;
    let Some(hints)=hints else{return Ok(None)};
    let _lease=kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(8*1024*1024)
        .map_err(|why|io::Error::new(io::ErrorKind::WouldBlock,why.to_string()))?;
    let intent=format!("gc2-fee-{slot}-{name}.inputs");
    let original=bounded_packet(&root.join(&intent),4+64*68)?
        .map(|raw|borsh::from_slice::<Vec<TransactionOutpoint>>(&raw)).transpose()?;
    if original.as_ref().is_some_and(|v|v.is_empty() || v.len()>64 || v.iter().enumerate().any(|(i,p)|v[..i].contains(p))){
        return Err(invalid("GC2 stored sponsor intent lost its unique original source subset"));
    }
    let selected=original.as_deref().unwrap_or(&hints);
    let mut candidates=Vec::new();
    for point in selected{
        if spent(*point) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id){continue;}
        let Some(entry)=native.get_virtual_utxo_entry(*point) else{continue;};
        if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)!=Some(payer_id)
            || native.palw_bond_payout_payload_v2(PalwBondKeyV2(*point)).is_some()
            || entry.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(entry.block_daa_score,native.get_virtual_daa_score(),
                config.params.coinbase_spend_maturity(),None){continue;}
        let lock=format!("common-fee-{}-{}",point.transaction_id,point.index);
        if bounded_packet(&root.join(lock),64)?.is_some_and(|v|v.as_slice()!=digest.as_bytes()){continue;}
        candidates.push((*point,entry));
    }
    if let Some(original)=&original {
        if candidates.iter().map(|(p,_)|*p).ne(original.iter().copied()){return Ok(None);}
    }else{candidates.sort_by_key(|(p,e)|(std::cmp::Reverse(e.amount),p.transaction_id,p.index));}
    let mut proofs=Vec::new();let mut usable=Vec::new();
    for (point,entry) in candidates {
        let Some(quote)=native.palw_gc2_stage_funding_v1(tip,slot,packet,point)? else{return Ok(None)};
        if quote.sponsor()!=payer_id || quote.input()!=point || usable.len()>=quote.max_inputs(){return Ok(None);}
        let fee_cap=cap.min(quote.maximum_fee());proofs.push(quote);usable.push((point,entry));
        if original.as_ref().is_some_and(|v|usable.len()<v.len()){continue;}
        handover_votes::current(native,tip,epoch)?;
        let Some(tx)=kaspa_pq_validator_core::palw_carrier::fund_gc2_sponsor_group(config,payer,packet,&usable,fee_cap).map_err(io::Error::other)? else{continue};
        Gc2StageFunding::verify_group(&config.params,&proofs,&PopulatedTransaction::new(&tx,usable.iter().map(|(_,e)|e.clone()).collect()))?;
        handover_votes::current(native,tip,epoch)?;
        let points:Vec<_>=usable.iter().map(|(p,_)|*p).collect();
        super::retain_once(root,&intent,&borsh::to_vec(&points)?)?;
        for p in points{super::retain_once(root,&format!("common-fee-{}-{}",p.transaction_id,p.index),digest.as_bytes())?;}
        super::retain_once(root,&format!("gc2-fee-{slot}-{name}.signed"),&borsh::to_vec(&tx)?)?;
        handover_votes::current(native,tip,epoch)?;return Ok(Some(tx))
    }
    Ok(None)
}

impl Exchange {
    /// Select only an artifact the worker authenticated on the current branch.
    /// The operator's packet token is never interpreted as a filesystem path.
    fn authorized_packet(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        blue: u64,
        epoch: &CommonVssEpoch,
        name: &str,
        seat: usize,
    ) -> io::Result<Option<Vec<u8>>> {
        let dir = self.root.join(format!("common-tb1-{}", epoch.assignment));
        let on_branch = |cut: Option<Hash64>| -> io::Result<bool> {
            match cut {
                Some(cut) => native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other),
                None => Ok(false),
            }
        };
        if name == "role-freeze.packet" {
            let terms = if epoch.epoch_number == 1 {
                Some(super::read_configuration(&self.root.join("initial-role-terms.borsh"))?)
            } else {
                None
            };
            return native.palw_tb1_role_freeze_payload(tip, epoch.assignment, terms.as_ref());
        }
        if name == "epoch-start.packet" {
            return native.palw_tb1_epoch_start_payload(tip, epoch.assignment);
        }
        if name == "joint-ready.packet" {
            use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::{COMMON_JOINT_TAG, selected_purpose_ready_cut};
            let [exec, panel, _] = &epoch.plan.rounds;
            if blue < exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
                || blue.saturating_add(1) >= exec.vss_and_freeze_blue[5]
                || native.get_virtual_daa_score() >= exec.release_from_daa
                || native.palw_tb1_joint_ready(tip)?.is_some()
            {
                return Ok(None);
            }
            for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
                let start = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue[0];
                if selected_purpose_ready_cut(native, tip, purpose, blue.saturating_sub(start))?
                    .is_none_or(|cut| cut.round != epoch.round_ref(purpose) || cut.qualified_dealers().count() < 3)
                {
                    return Ok(None);
                }
            }
            return Ok(Some([COMMON_JOINT_TAG.as_slice(), epoch.assignment.as_byte_slice()].concat()));
        }
        for (i, purpose) in RecoveryPurpose::ORDERED.into_iter().enumerate() {
            let round = epoch.round_ref(purpose);
            let times = epoch.plan.rounds[i].vss_and_freeze_blue;
            for dealer in 0..4 {
                if (times[3]..times[4]).contains(&blue)
                    && name == format!("ready-packet-{round}-{dealer}-{seat}")
                    && on_branch(self.ready_cuts[i][dealer])?
                {
                    let Some(raw) = handover_votes::read_record::<{ ready_carrier::COMMON_READY_PACKET_BYTES }>(&dir.join(name))?
                    else {
                        return Ok(None);
                    };
                    if ready_carrier::check_common_ready_packet_at(&raw, epoch, purpose, blue + 1) != Some((dealer, seat)) {
                        return Err(invalid("selected common Ready packet differs"));
                    }
                    return Ok(Some(raw.to_vec()));
                }
                let Some(phase) = times[..4].windows(2).position(|w| (w[0]..w[1]).contains(&blue)) else { continue };
                for index in 0..3 {
                    if name != format!("vss-{round}-{dealer}-{seat}-{phase}-{index}.packet") {
                        continue;
                    }
                    if !on_branch(self.common_public_cuts[i][phase][dealer])? {
                        return Ok(None);
                    }
                    let file =
                        match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(dir.join(name)) {
                            Ok(file) => file,
                            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                            Err(e) => return Err(e),
                        };
                    if !file.metadata()?.is_file() {
                        return Err(invalid("invalid common VSS packet file"));
                    }
                    let mut raw = Vec::new();
                    file.take(funding::MAX_PACKET_BYTES as u64 + 1).read_to_end(&mut raw)?;
                    let cut = raw
                        .get(72..136)
                        .and_then(|v| v.try_into().ok())
                        .map(Hash64::from_bytes)
                        .ok_or_else(|| invalid("missing signed VSS phase cut"))?;
                    if funding::check_packet(&raw, epoch, purpose, blue, tip, cut) != Some((dealer, seat, phase as u8))
                        || !on_branch(Some(cut))?
                        || native.get_header(cut).map_err(io::Error::other)?.blue_score != times[phase]
                    {
                        return Err(invalid("selected common VSS packet differs"));
                    }
                    return Ok(Some(raw));
                }
            }
        }
        if let Some(ballot) = &self.ballot
            && self.last_ballot_tip == Some((tip, import))
            && name == format!("{}.packet", ballot.statement.parent_authority)
        {
            use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::CERTIFICATE_BYTES;
            let Some(raw) = handover_votes::read_record::<CERTIFICATE_BYTES>(&ballot.directory.join(name))? else { return Ok(None) };
            ballot.statement.verify_packet(&ballot.opening, &epoch.keys, &raw)?;
            if native.palw_tb1_handover_preview(tip, &raw)?.is_none() {
                return Ok(None);
            }
            return Ok(Some(raw.to_vec()));
        }
        Ok(None)
    }

    pub(in crate::palw_tb1_holder) fn funded(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        spent: impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<(Hash64, u64, Transaction)>> {
        let Some(fees) = &self.fees else { return Ok(None) };
        let tip = native.get_sink();
        let (status, _) = native.pruning_import_status().map_err(io::Error::other)?;
        handover_votes::current(native, tip, status.epoch)?;
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let common_active = config.params.palw_tb1_common_roles_active_at(head.daa_score);
        let gc2_active = config.params.isolated_gc2_profile_at(head.daa_score).is_some();
        if !common_active && !gc2_active { return Ok(None); }
        let epoch = if common_active { native.palw_tb1_role_source(tip)? } else { None };
        let next = fees.next;
        let count = fees.rows.len();
        for offset in 0..count {
            let index = (next + offset) % count;
            let fees = self.fees.as_mut().unwrap();
            fees.next = (index + 1) % count;
            let (assignment, name, point) = &fees.rows[index];
            let assignment = *assignment;
            let point = *point;
            let name = name.clone();
            let Some(point)=point else {
                if !gc2_active{continue;}
                let Some(packet)=gc2_packet(&self.root,native,tip,assignment,&name)? else{continue;};
                let signer=self.fees.as_ref().unwrap();
                if let Some(tx)=gc2_budget_transaction(&self.root,native,config,tip,status.epoch,assignment,&name,&packet,
                    signer.cap,&signer.payer,&spent)? {
                    return Ok(Some((tip,status.epoch,tx)));
                }
                continue;
            };
            if spent(point) {
                continue;
            }
            let Some(entry) = native.get_virtual_utxo_entry(point) else { continue };
            let mut gc2_funding = None;
            let packet = if name==super::gc2::c1::FEE_NAME {
                let Some(profile)=config.params.isolated_gc2_profile_at(head.daa_score).filter(|p|p.manifest().version==2) else{continue};
                // The authoritative ordinary wallet set includes protected PALW principal,
                // service escrow, and every outstanding original PLAN3 sponsor coin.
                if native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point){continue;}
                let Some((_,raw))=super::gc2::c1::checked_frame(&self.root,native,(tip,status.epoch),assignment,profile)? else{continue};
                if !super::c1_payment_needed(native,&config.params,tip,status.epoch,&raw)?{continue;}
                raw
            } else if is_gc2_packet(&name) {
                if !gc2_active { continue; }
                let packet=gc2_packet(&self.root,native,tip,assignment,&name)?;
                let Some(packet) = packet else { continue };
                let Some(quote) = native.palw_gc2_stage_funding_v1(tip, assignment, &packet, point)? else { continue };
                if kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()) != quote.sponsor()
                    || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(quote.sponsor())
                { return Err(invalid("GC2 configured payer differs from the original PLAN2 sponsor")); }
                gc2_funding = Some(quote);
                packet
            } else if !common_active {
                continue;
            } else if let Some(seat) = (0..4u8).find(|s| name == format!("conflict-{s}.packet")) {
                use kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::MAX_PAYLOAD;
                let mut selected = None;
                for path in [self.root.join(format!("common-tb1-{assignment}")).join(&name),
                    self.root.join(format!("schedule-conflict-{assignment}-{seat}.packet")),
                    self.root.join(format!("approved-{assignment}")).join(&name)] {
                    if let Some(packet)=bounded_packet(&path, MAX_PAYLOAD)?
                        && native.palw_tb1_check_conflict_packet(tip,&packet)? == Some((assignment,seat)) {
                        selected=Some(packet);
                        break;
                    }
                }
                let Some(packet)=selected else {continue};
                packet
            } else if let Some(intent) = name.strip_prefix("reservation-").and_then(|s| s.strip_suffix(".packet"))
                .and_then(|s| s.parse::<Hash64>().ok()).filter(|h| name == format!("reservation-{h}.packet")) {
                let Some(policy) = config.params.palw_winner_schedule_policy() else { continue };
                let limit = usize::try_from(policy.flow_cap.wire_bytes).unwrap_or(usize::MAX);
                let Some(packet) = submitted_packet(&self.root, assignment, &name, limit.min(config.params.max_block_mass as usize))? else { continue };
                if native.palw_schedule_reservation_preview(tip, &packet)? != Some((assignment, intent)) { continue; }
                packet
            } else if name.starts_with("schedule-") {
                let Some(packet) = self.schedule.packet(tip, status.epoch, assignment, &name) else {continue};
                packet
            } else if let Some(seat) = (0..4u8).find(|s| name == format!("duty-key-{s}.packet")) {
                use kaspa_consensus_core::palw_tb1::common_keys::SCHEDULE_PAYLOAD_LEN;
                let Some(packet) = submitted_packet(&self.root, assignment, &name, SCHEDULE_PAYLOAD_LEN)? else { continue };
                if !native.palw_tb1_check_duty_key_packet(tip, assignment, seat, &packet)? {
                    continue;
                }
                packet
            } else if let Some(approval) = name
                .strip_prefix("recovery-")
                .and_then(|s| s.strip_suffix(".packet"))
                .and_then(|s| s.parse::<Hash64>().ok())
                .filter(|id| name == format!("recovery-{id}.packet"))
            {
                use kaspa_consensus_core::palw_tb1::common_rebootstrap::{
                    BODY_LEN, CommonRecovery, MAX_FUNDING_CARRIER_BYTES, key_bound_signed_preview,
                };
                if native.palw_tb1_common_initial_recovery(tip)?.is_some() || native.palw_tb1_initial_recovery(tip)?.is_some() {
                    continue;
                }
                let Some(packet) = submitted_packet(&self.root, assignment, &name, MAX_FUNDING_CARRIER_BYTES)? else { continue };
                let daa = native.get_virtual_daa_score();
                let blue = head.blue_score.checked_add(1).ok_or_else(|| invalid("TB1 recovery blue overflow"))?;
                let (approved, preview) = key_bound_signed_preview(&packet, &config.params, daa, blue).map_err(io::Error::other)?;
                if approved != approval
                    || borsh::from_slice::<CommonRecovery>(&preview[..BODY_LEN])?.assignment() != assignment
                    || native.palw_tb1_common_recovery_preview(tip, preview, Some((daa, blue)))?.1 != approval
                {
                    return Err(invalid("initial common recovery differs from the approved fee plan"));
                }
                packet
            } else if let Some((stage, round)) = Publication::from_name(&name) {
                // ROLE publication belongs to the current handover. For EXEC and PANEL
                // a previous cohort may still owe publication under its own PREPARED.
                let historical;
                let (source, current_assignment) = match &epoch {
                    Some(RoleSource::Common(current)) if current.assignment == assignment => (current, true),
                    _ => {
                        let Some(original) = native.palw_tb1_prepared_mining_epoch(tip, assignment)? else { continue };
                        historical = original;
                        (&historical, false)
                    }
                };
                let Some(purpose) = RecoveryPurpose::ORDERED.into_iter().find(|p| source.round_ref(*p) == round)
                    else { continue };
                if source.assignment != assignment { continue; }
                use kaspa_consensus_core::palw_tb1::split_windows::Service;
                let service = match stage {
                    Publication::Freeze => Service::ShortFreeze,
                    Publication::Batch => Service::Release,
                    Publication::Reference => Service::Certificate,
                };
                let clock = if purpose != RecoveryPurpose::Role && native.palw_tb1_event_service(tip, assignment)? {
                    native.get_virtual_daa_score()
                } else { head.daa_score };
                if !native.palw_tb1_service_permits(tip, assignment, purpose, service, clock)? { continue; }
                if current_assignment {
                    if self.current_assignment.is_none_or(|s| s.assignment != assignment) || self.selected_seat.is_none() {
                        continue;
                    }
                } else {
                    if matches!(purpose, RecoveryPurpose::Role) { continue; }
                    let Some(seat) = self.common_journals.mining_seat(source) else { continue };
                    let close = match stage {
                        Publication::Freeze => self.scheduled_mining_close(native, assignment, purpose)?,
                        _ => self.publication_close(native, tip, source, purpose)?.map(|gate| gate.block),
                    };
                    let Some(close) = close else { continue };
                    if native.palw_tb1_funded_mining_duty(tip, assignment, seat, close, purpose)?.is_none() {
                        continue;
                    }
                }
                let publication = match stage {
                    Publication::Freeze => {
                        if native.palw_tb1_short_freeze(tip, round)?.is_some() { continue; }
                        self.freeze_exchange.funded_packet((tip, status.epoch), source, purpose,
                            &self.root.join(format!("common-tb1-{assignment}")))?
                    }
                    Publication::Batch | Publication::Reference => {
                        let Some(gate) = self.publication_close(native, tip, source, purpose)? else { continue };
                        if matches!(stage, Publication::Batch) {
                            super::release_packets::batch(&self.root, native, (tip, status.epoch), source, purpose, gate)?
                        } else {
                            super::release_packets::reference(native, tip, source, purpose, gate,
                                &mut self.fees.as_mut().unwrap().batch_cursors[index])?
                        }
                    }
                };
                let Some(packet) = publication else { continue };
                packet
            } else {
                let Some(RoleSource::Common(epoch)) = &epoch else { continue };
                if epoch.assignment != assignment || self.current_assignment.is_none_or(|s| s.assignment != assignment) {
                    continue;
                }
                let Some(seat) = self.selected_seat else { continue };
                let Some(packet) = self.authorized_packet(native, tip, status.epoch, head.blue_score, epoch, &name, seat)? else {
                    continue;
                };
                packet
            };
            if native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
                || (entry.is_coinbase
                    && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        native.get_virtual_daa_score(),
                        config.params.coinbase_spend_maturity(),
                        None,
                    ))
            {
                return Err(invalid("bonded or immature common TB1 fee input"));
            }
            handover_votes::current(native, tip, status.epoch)?;
            let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
            let c1=name==super::gc2::c1::FEE_NAME;
            let binding=blake2b_simd::blake2b(&packet);
            // Price first for C1: a temporary cap or funding shortage must not
            // irreversibly reserve a named ordinary source.
            if !c1{super::retain_once(&self.root,&lock,binding.as_bytes())?;}
            let fees = self.fees.as_ref().unwrap();
            let cap = gc2_funding.as_ref().map_or(fees.cap, |funding| fees.cap.min(funding.maximum_fee()));
            let tx = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(config, &fees.payer, point, &entry, packet, cap)
                .map_err(io::Error::other)?;
            if let Some(quote) = gc2_funding {
                let carrier = kaspa_consensus_core::tx::PopulatedTransaction::new(&tx, vec![entry]);
                quote.verify_transaction(&config.params, &carrier)?;
            }
            handover_votes::current(native, tip, status.epoch)?;
            if (name == "joint-ready.packet" || (name.starts_with("certificate-reference-") && !tx.payload.starts_with(b"TB1CRA01")))
                && !misaka_palw_remote::tb1_exposure::worker::certificate::common_control_ready(native, tip, &tx)?
            {
                continue;
            }
            if c1{super::retain_once(&self.root,&lock,binding.as_bytes())?;}
            retain_funded_transaction(&self.root, point, &tx)?;
            handover_votes::current(native, tip, status.epoch)?;
            return Ok(Some((tip, status.epoch, tx)));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_names_bind_the_stage_and_full_round() {
        let id = Hash64::from_u64_word(3);
        for (name, stage) in [("release-batch", Publication::Batch), ("certificate-reference", Publication::Reference), ("freeze-certificate", Publication::Freeze)] {
            assert_eq!(Publication::from_name(&format!("{name}-{id}.packet")), Some((stage, id)));
            assert_eq!(Publication::from_name(&format!("{name}-{id}.packet.old")), None);
        }
        assert_eq!(Publication::from_name("release-batch-2.packet"), None);
        assert_eq!(Publication::from_name(&format!("unknown-certificate-{id}.packet")), None);
    }

    #[test]
    fn gc2_panel_c1_wallet_requires_named_ordinary_coin_and_reprices_retries_identically() {
        use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk,palw_gc2::certificate::{MAGIC,HEADER_BYTES,VOTE_BYTES},
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,tx::UtxoEntry};
        use libcrux_ml_dsa::ml_dsa_87;
        let root=tempfile::tempdir().unwrap();let h=Hash64::from_u64_word;
        let point=TransactionOutpoint::new(h(883),4);let slot=h(801);
        assert!(!is_gc2_packet(super::super::gc2::c1::FEE_NAME));
        let plan=|point:&str|serde_json::json!({"genesis":h(8),"maximum_fee_sompi":2_000_000,"entries":[
            {"assignment":slot,"packet":super::super::gc2::c1::FEE_NAME,"outpoint":point}]});
        std::fs::write(root.path().join("common-fees.json"),serde_json::to_vec(&plan("gc2-reservation")).unwrap()).unwrap();
        assert!(matches!(Fees::open(root.path(),h(8),false),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        use std::os::unix::fs::PermissionsExt;
        let seed=root.path().join("ready-fee.seed");std::fs::write(&seed,[95;32]).unwrap();
        std::fs::set_permissions(&seed,std::fs::Permissions::from_mode(0o600)).unwrap();
        let named=format!("{}:{}",point.transaction_id,point.index);
        std::fs::write(root.path().join("common-fees.json"),serde_json::to_vec(&plan(&named)).unwrap()).unwrap();
        let plan=Fees::open(root.path(),h(8),false).unwrap().unwrap();
        assert_eq!(plan.rows,vec![(slot,super::super::gc2::c1::FEE_NAME.to_string(),Some(point))]);
        let payer=plan.payer;
        let script=p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref()).as_bytes());
        let entry=UtxoEntry::new(5_000_000,script,1,false);
        let config=Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        // Wallet boundary only: the native collector independently checks each
        // vote's real original assignment before yielding this canonical frame.
        let mut payload=MAGIC.to_vec();payload.extend_from_slice(&1u16.to_le_bytes());
        for id in [h(1),h(2),h(3),h(4)]{payload.extend_from_slice(id.as_byte_slice());}
        payload.extend_from_slice(&3u16.to_le_bytes());
        for id in [11u8,12,13]{
            payload.extend_from_slice(&[id;64]);
            let voter=ml_dsa_87::generate_key_pair([id;32]);
            let sig=ml_dsa_87::sign(&voter.signing_key,b"wallet-test-fixture",b"MISAKA/test/wallet",[id;32]).unwrap();
            payload.extend_from_slice(sig.as_slice());
        }
        assert_eq!(payload.len(),HEADER_BYTES+3*VOTE_BYTES);
        let fund=|cap|kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(&config,&payer,point,&entry,payload.clone(),cap);
        let tx=fund(2_000_000).unwrap();let fee=entry.amount-tx.outputs[0].value;
        assert_eq!(tx.inputs.len(),1);assert_eq!(tx.inputs[0].previous_outpoint,point);
        assert_eq!(tx.subnetwork_id,SUBNETWORK_ID_PALW_LIFECYCLE);assert_eq!(tx.payload,payload);
        assert_eq!(tx.outputs[0].script_public_key,entry.script_public_key);assert!(fee>0&&fee<=2_000_000);
        assert!(fund(fee-1).is_err());
        retain_funded_transaction(root.path(),point,&tx).unwrap();
        let retry=fund(fee).unwrap();assert_eq!(borsh::to_vec(&retry).unwrap(),borsh::to_vec(&tx).unwrap());
        retain_funded_transaction(root.path(),point,&retry).unwrap();
        let mut changed=retry;changed.payload.push(0);changed.finalize();assert!(retain_funded_transaction(root.path(),point,&changed).is_err());
    }

    #[test]
    fn restart_reopens_identical_transaction_and_rejects_changed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let point = TransactionOutpoint { transaction_id: Hash64::from_u64_word(3), index: 0 };
        let mut tx = Transaction::default();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
        tx.payload.push(1);
        assert!(retain_funded_transaction(dir.path(), point, &tx).is_err());
        tx.payload.clear();
        retain_funded_transaction(dir.path(), point, &tx).unwrap();
    }

    #[test]
    fn isolated_fee_extension_preserves_original_inputs_and_custody() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = Hash64::from_u64_word;
        let old = root.join("common-fees.json");
        let next = root.join("common-fees-next.json");
        let entry = |name, index| serde_json::json!({"assignment":hash(2),"packet":name,"outpoint":format!("{}:{index}",hash(3))});
        let plan = |genesis, cap, entries: Vec<serde_json::Value>| serde_json::json!({"genesis":genesis,"maximum_fee_sompi":cap,"entries":entries});
        let store = |path: &Path, data: serde_json::Value| std::fs::write(path,serde_json::to_vec(&data).unwrap()).unwrap();
        let original = entry("ready-a", 0);
        let additional = entry("ready-b", 1);
        store(&old, plan(hash(1), 50, vec![original.clone()]));
        let pinned = std::fs::read(&old).unwrap();
        let seed = root.join("ready-fee.seed");
        std::fs::write(&seed, [91; 32]).unwrap();
        std::fs::set_permissions(&seed, std::fs::Permissions::from_mode(0o600)).unwrap();
        store(&next, plan(hash(1), 50, vec![original.clone(), additional.clone()]));
        let initial = Fees::open(root, hash(1), false).unwrap().unwrap();
        let extended = Fees::open(root, hash(1), true).unwrap().unwrap();
        assert_eq!((initial.rows.len(), extended.rows.len()), (1, 2));
        assert_eq!(initial.rows, extended.rows[..1]);
        assert_eq!(initial.payer.verification_key.as_ref(), extended.payer.verification_key.as_ref());
        for (genesis, cap, entries) in [
            (hash(1), 50, vec![additional.clone(), original.clone()]),
            (hash(1), 50, vec![original.clone()]),
            (hash(1), 51, vec![original.clone(), additional.clone()]),
            (hash(2), 50, vec![original.clone(), additional]),
            (hash(1), 50, vec![original.clone(), entry("ready-b", 0)]),
            (hash(1), 50, vec![original.clone(), entry("ready-a", 1)]),
        ] {
            store(&next, plan(genesis, cap, entries));
            assert!(matches!(Fees::open(root, hash(1), true), Err(e) if e.kind()==io::ErrorKind::InvalidData));
        }
        assert_eq!(pinned, std::fs::read(old).unwrap());
    }

    #[test]
    fn missing_authority_is_idle_and_ambiguous_inputs_fail_before_loading_payer() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        assert!(Fees::open(dir.path(), id(1), false).unwrap().is_none());
        let point = format!("{}:1", id(3));
        for (first, second) in [("ready-a", "ready-b"), ("ready-a", "ready-a"), ("../key", "ready-a")] {
            let entries = [first, second].map(|packet| serde_json::json!({"assignment":id(2), "packet":packet, "outpoint":point}));
            let plan = serde_json::json!({"genesis":id(1),"maximum_fee_sompi":1000,"entries":entries});
            std::fs::write(dir.path().join("common-fees.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
            assert!(matches!(Fees::open(dir.path(), id(1), false),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        }
    }
}
