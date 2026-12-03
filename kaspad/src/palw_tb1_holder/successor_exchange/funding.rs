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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    assignment: Hash64,
    packet: String,
    outpoint: String,
}

pub(super) struct Fees {
    rows: Vec<(Hash64, String, TransactionOutpoint)>,
    next: usize,
    cap: u64,
    payer: libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Fees {
    pub fn open(root: &Path, genesis: Hash64) -> io::Result<Option<Self>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root.join("common-fees.json"))
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        const LIMIT: u64 = 1024 * 1024;
        if !file.metadata()?.is_file() || file.metadata()?.len() > LIMIT {
            return Err(invalid("invalid common TB1 fee plan extent"));
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(invalid("oversized common TB1 fee plan"));
        }
        let plan: Plan = serde_json::from_slice(&bytes)?;
        if plan.genesis != genesis || plan.maximum_fee_sompi == 0 || plan.entries.is_empty() {
            return Err(invalid("invalid common TB1 fee authority"));
        }
        let mut inputs = HashSet::new();
        let mut packets = HashSet::new();
        let mut rows = Vec::new();
        for e in plan.entries {
            let point = crate::palw_producer::parse_outpoint(&e.outpoint).map_err(io::Error::other)?;
            if !inputs.insert(point)
                || !packets.insert((e.assignment, e.packet.clone()))
                || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&point.transaction_id)
                || e.packet.is_empty()
                || e.packet.len() > 255
                || !e.packet.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
            {
                return Err(invalid("duplicate or invalid common fee input or packet name"));
            }
            rows.push((e.assignment, e.packet, point));
        }
        let payer = libcrux_ml_dsa::ml_dsa_87::generate_key_pair(read_key(&root.join("ready-fee.seed"))?);
        Ok(Some(Self { rows, next: 0, cap: plan.maximum_fee_sompi, payer }))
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
            if name == format!("certificate-reference-{round}.packet") {
                return super::release_packets::reference(native, tip, epoch, purpose, &mut self.batch_cursor[i]);
            }
            if name == format!("release-batch-{round}.packet") {
                return super::release_packets::batch(&self.root, native, (tip, import), epoch, purpose);
            }
            if name == format!("freeze-certificate-{round}.packet") {
                if native.palw_tb1_short_freeze(tip, round)?.is_some() {
                    return Ok(None);
                }
                return self.freeze_exchange.funded_packet((tip, import), epoch, purpose, &dir);
            }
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
        if !config.params.palw_tb1_common_roles_active_at(head.daa_score) {
            return Ok(None);
        }
        let epoch = native.palw_tb1_role_source(tip)?;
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
            if spent(point) {
                continue;
            }
            let Some(entry) = native.get_virtual_utxo_entry(point) else { continue };
            let packet = if let Some(seat) = (0..4u8).find(|s| name == format!("conflict-{s}.packet")) {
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
                use kaspa_consensus_core::palw_tb1::common_keys::PAYLOAD_LEN;
                let Some(packet) = submitted_packet(&self.root, assignment, &name, PAYLOAD_LEN)? else { continue };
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
            super::retain_once(&self.root, &lock, blake2b_simd::blake2b(&packet).as_bytes())?;
            let fees = self.fees.as_ref().unwrap();
            let tx = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(config, &fees.payer, point, &entry, packet, fees.cap)
                .map_err(io::Error::other)?;
            handover_votes::current(native, tip, status.epoch)?;
            if (name == "joint-ready.packet" || (name.starts_with("certificate-reference-") && !tx.payload.starts_with(b"TB1CRA01")))
                && !misaka_palw_remote::tb1_exposure::worker::certificate::common_control_ready(native, tip, &tx)?
            {
                continue;
            }
            return Ok(Some((tip, status.epoch, tx)));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_authority_is_idle_and_ambiguous_inputs_fail_before_loading_payer() {
        let dir = tempfile::tempdir().unwrap();
        let id = Hash64::from_u64_word;
        assert!(Fees::open(dir.path(), id(1)).unwrap().is_none());
        let point = format!("{}:1", id(3));
        for (first, second) in [("ready-a", "ready-b"), ("ready-a", "ready-a"), ("../key", "ready-a")] {
            let entries = [first, second].map(|packet| serde_json::json!({"assignment":id(2), "packet":packet, "outpoint":point}));
            let plan = serde_json::json!({"genesis":id(1),"maximum_fee_sompi":1000,"entries":entries});
            std::fs::write(dir.path().join("common-fees.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
            assert!(matches!(Fees::open(dir.path(), id(1)),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        }
    }
}
