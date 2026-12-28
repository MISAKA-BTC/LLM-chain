//! Read-only recovery of the exact paid KEY of a pre-enrolled winner.
//! No signer, substituted UTXO, new seat, regenerated schedule or deadline.
mod pooled;

use super::super::funding::{CandidateGuard, SendPermit, action_journal};
use super::*;
use kaspa_consensus_core::{
    config::Config,
    palw_tb1::common_role::RoleSource,
    tx::{Transaction, TransactionOutpoint},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use misaka_palw_remote::tb1_exposure::resident_authority::enrollment::{FILE, Mandate, ROLES};
use std::time::{Duration, Instant};

const MODE: &str = "role-key-relay-v1.json";
const STOP: &str = "role-key-relay.stop";
const MAX_RECORD: usize = 65536;
const MARK: &[u8; 8] = b"TB1KRP01";

fn name(id: Hash64, generation: u16) -> String {
    format!("elected-{id}-{generation}.key")
}
#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Mode {
    approval: Hash64,
    #[serde(default)]
    source_dir: Option<PathBuf>,
}

impl Mode {
    fn source(&self, root: &Path) -> io::Result<PathBuf> {
        match &self.source_dir {
            None => Ok(root.join("key-relay")),
            Some(path) if path.is_absolute() && path.file_name() == Some(std::ffi::OsStr::new("key-relay")) => Ok(path.clone()),
            _ => Err(invalid("expected absolute path to the public key-relay outbox")),
        }
    }
}

// Never treat an unreadable or dangling stop marker as authorization.
fn stopped(root: &Path) -> io::Result<bool> {
    match root.join(STOP).symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn inbox(root: &Path) -> io::Result<PathBuf> {
    checked_directory(root.join("key-relay"))
}
fn checked_directory(directory: PathBuf) -> io::Result<PathBuf> {
    if !directory.symlink_metadata()?.is_dir() {
        return Err(invalid("expected dedicated KEY relay directory"));
    }
    Ok(directory)
}
fn grant_at(root: &Path) -> io::Result<Mandate> {
    serde_json::from_slice(&bounded_packet(&root.join(FILE), 65536)?.ok_or_else(|| invalid("missing KEY relay mandate"))?)
        .map_err(invalid)
}
fn source(grant: &Mandate, generation: u16) -> io::Result<TransactionOutpoint> {
    generation
        .checked_sub(grant.first_successor)
        .filter(|_| generation <= grant.last_successor)
        .and_then(|n| grant.key_inputs.get(usize::from(n)).copied())
        .ok_or_else(|| invalid("unapproved KEY relay generation"))
}

fn encode(id: Hash64, intent: &Intent, tx: &Transaction) -> io::Result<Vec<u8>> {
    let raw = borsh::to_vec(&(MARK, id, intent, tx))?;
    if raw.len() > MAX_RECORD {
        return Err(invalid("oversized KEY relay record"));
    }
    Ok(raw)
}
fn decode(raw: &[u8], id: Hash64, generation: u16) -> io::Result<(Intent, Transaction)> {
    if raw.len() > MAX_RECORD || !raw.starts_with(MARK) {
        return Err(invalid("invalid KEY relay frame"));
    }
    let (domain, grant, intent, mut tx): ([u8; 8], Hash64, Intent, Transaction) = borsh::from_slice(raw)?;
    tx.finalize();
    if &domain != MARK || grant != id || intent.generation != generation || encode(id, &intent, &tx)? != raw {
        return Err(invalid("KEY relay changed its scope or signed bytes"));
    }
    Ok((intent, tx))
}

pub(in crate::palw_tb1_holder) fn preflight(root: &Path, grant: &Mandate, fee: u64) -> io::Result<()> {
    let Some(cap) = grant.relay_key_fee_cap_sompi else { return Ok(()) };
    if stopped(root)? || fee > cap {
        return Err(invalid("KEY relay stopped or quote exceeds its own fee cap"));
    }
    let path = inbox(root)?;
    // This private local spooling directory must be writable before the
    // holder commits a new application. Remote delivery is not inferred.
    let probe = tempfile::NamedTempFile::new_in(&path)?;
    probe.as_file().sync_all()?;
    probe.close()?;
    std::fs::File::open(path)?.sync_all()
}

/// Only the exact transaction inside a canonical, generation-specific record
/// can be used to finish the private journal. Reopening is not a send permit.
pub(in crate::palw_tb1_holder::successor_exchange) fn retained(
    root: &Path,
    id: Hash64,
    generation: u16,
) -> io::Result<Option<(Intent, Transaction)>> {
    let directory = match inbox(root) {
        Ok(directory) => directory,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    bounded_packet(&directory.join(name(id, generation)), MAX_RECORD)?.map(|raw| decode(&raw, id, generation)).transpose()
}

// The caller has checked the payment against a durable reservation and
// the selected duty. Never export on a replacement JSON document alone.
pub(in crate::palw_tb1_holder) fn publish(
    root: &Path,
    worker: Hash64,
    policy: Hash64,
    intent: &Intent,
    tx: &Transaction,
    fee: u64,
    daa: u64,
) -> io::Result<()> {
    let grant = grant_at(root)?;
    let Some(cap) = grant.relay_key_fee_cap_sompi else { return Ok(()) };
    if stopped(root)? || daa >= grant.expires_daa {
        return Ok(());
    }
    let id = grant.id()?;
    if grant.duty_policy != worker
        || grant.fee_policy != policy
        || fee > cap
        || bounded_packet(&root.join("role-intent-key-pool-v1"), 64)?.as_deref() != Some(id.as_byte_slice())
        || tx.inputs.len() != 1
        || tx.inputs[0].previous_outpoint != source(&grant, intent.generation)?
    {
        return Err(invalid("signed KEY exceeds its relay mandate"));
    }
    let directory = inbox(root)?;
    let file = name(id, intent.generation);
    let bytes = encode(id, intent, tx)?;
    if bounded_packet(&directory.join(&file), MAX_RECORD)?.as_deref() != Some(bytes.as_slice()) {
        retain_once(&directory, &file, &bytes)?;
    }
    Ok(())
}

pub(in crate::palw_tb1_holder) struct KeyRelay {
    worker: Worker,
    grant: Mandate,
    id: Hash64,
    payer: MLDSA87VerificationKey,
    payment: super::super::funding::autonomy_policy::RelayPayment,
    mode: Mode,
    retry: Option<Instant>,
}

impl KeyRelay {
    fn read_settings(root: &Path, params: &Params) -> io::Result<Option<(Mode, Mandate, Hash64)>> {
        let Some(raw) = bounded_packet(&root.join(MODE), 4096)? else { return Ok(None) };
        let mode: Mode = serde_json::from_slice(&raw)?;
        let grant = grant_at(root)?;
        let id = grant.id()?;
        if mode.approval != id
            || grant.relay_key_fee_cap_sompi.is_none()
            || params.palw_tb1_generation.is_none_or(|r| !r.candidate_intent || r.id() != grant.rules)
        {
            return Err(invalid("unapproved relay, profile or generation"));
        }
        // The source may be offline on restart. A retained, fully verified
        // original can still be checked against the current selected state.
        let path = mode.source(root)?;
        if path.try_exists()? {
            checked_directory(path)?;
        }
        for key in [
            "ready-fee.seed",
            "resident-duty-owner-87.seed",
            "resident-duty-operator-87.seed",
            "common-87-keys",
            "owner-mode",
            "worker-mode",
        ] {
            if root.join(key).try_exists()? {
                return Err(invalid("KEY relay must have separate read-only custody"));
            }
        }
        Ok(Some((mode, grant, id)))
    }

    pub(in crate::palw_tb1_holder) fn preflight(root: &Path, params: &Params) -> io::Result<bool> {
        let Some((_, grant, _)) = Self::read_settings(root, params)? else { return Ok(false) };
        let (terms, _, _) = Worker::read_policy(root, params)?.ok_or_else(|| invalid("missing signed duty contract"))?;
        grant.scope(&terms)?;
        Ok(true)
    }

    pub(in crate::palw_tb1_holder) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some((mode, grant, id)) = Self::read_settings(root, params)? else { return Ok(None) };
        let worker = Worker::open(root, params)?.ok_or_else(|| invalid("missing signed duty contract"))?;
        if worker.activation.is_some() || !worker.intents.is_empty() {
            return Err(invalid("KEY relay cannot share signing records"));
        }
        grant.scope(&worker.terms)?;
        let mut payer = None;
        for role in ROLES {
            let proof = bounded_packet(&root.join(format!("role-intent-{role}.approval")), 2592 + 4627)?
                .ok_or_else(|| invalid("missing KEY relay approval"))?;
            grant.verify(role, &proof)?;
            if role == "payer" {
                payer = Some(MLDSA87VerificationKey::new(proof[..2592].try_into().map_err(invalid)?));
            }
        }
        let payer = payer.ok_or_else(|| invalid("missing KEY relay payer"))?;
        let payment = super::super::funding::autonomy_policy::RelayPayment::open(root, params, &payer, &grant)?;
        retain_once(root, "key-relay-authority-v1", id.as_byte_slice())?;
        Ok(Some(Self { worker, grant, id, payer, payment, mode, retry: None }))
    }

    fn enabled(&self, daa: u64) -> io::Result<bool> {
        let root = &self.worker.root;
        if !self.payment.enabled(root, daa)?
            || daa < self.worker.terms.not_before_daa
            || daa >= self.grant.expires_daa
            || stopped(root)?
        {
            return Ok(false);
        }
        let raw = bounded_packet(&root.join(MODE), 4096)?.ok_or_else(|| invalid("missing KEY relay pin"))?;
        Ok(serde_json::from_slice::<Mode>(&raw)? == self.mode
            && grant_at(root)? == self.grant
            && bounded_packet(&root.join("key-relay-authority-v1"), 64)?.as_deref() == Some(self.id.as_byte_slice()))
    }

    /// Use only the selected predecessor. Do not scan arbitrary input files or
    /// derive authority from the generation number supplied by an outbox.
    fn next(&self, native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Option<u16>> {
        let mut result = None;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            called = true;
            let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(()) };
            let round = epoch.round_ref(RecoveryPurpose::Role);
            let Some(elected) = state.tb1_common_role_assignment(round)? else { return Ok(()) };
            if elected.round != round || state.tb1_role_key_lock(elected.freeze)?.is_none() {
                return Ok(());
            }
            let Some(seat) = elected.seats.iter().position(|s| s.operator == self.grant.operator && s.bond == self.grant.bond) else {
                return Ok(());
            };
            if state.tb1_common_duty_keys(elected.freeze, seat as u8)?.is_some() {
                return Ok(());
            }
            result = self
                .worker
                .permitted_generation(state, epoch.assignment)?
                .and_then(|g| g.checked_add(1))
                .filter(|g| (self.grant.first_successor..=self.grant.last_successor).contains(g));
            Ok(())
        })?;
        Ok(result)
    }

    fn check_key(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        intent: &Intent,
        tx: &Transaction,
        candidate: u64,
    ) -> io::Result<()> {
        let worker = &self.worker;
        worker.check_shape(intent)?;
        let (tag, width) = intent.wire_format();
        let body = &tx.payload;
        if body.len() != width || !body.starts_with(tag) {
            return Err(invalid("wrong KEY relay packet type"));
        }
        let key: CommonDutyKeyBinding = borsh::from_slice(&body[8..8 + common_keys::BODY_LEN])?;
        if key.assignment != intent.assignment
            || key.seat != intent.seat
            || key.operator != self.grant.operator
            || key.bond != self.grant.bond
            || !worker.matches_operational_keys(&key.signing_key, &key.channels)
        {
            return Err(invalid("wrong KEY relay candidate"));
        }
        let proposal = CommonDutyKeyBinding::schedule_proposal(body).map_err(invalid)?;
        if proposal.as_ref().map(borsh::to_vec).transpose()?.unwrap_or_default() != intent.proposal {
            return Err(invalid("changed KEY relay schedule"));
        }
        let mut called = false;
        let mut edge = None;
        let mut visit = |state: &PalwChainStateV2, origin: &PalwChainStateV2| {
            if called || state.last_point().is_none_or(|p| p.block != tip) || state.tb1_role_key_lock(intent.assignment)?.is_none() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            called = true;
            worker.check_live(native, state, intent, proposal.as_ref(), origin, Some(candidate))?;
            let epoch = CommonVssEpoch::from_state(state)?.ok_or(io::ErrorKind::WouldBlock)?;
            if kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::role_lock::applies(
                &worker.params,
                state,
                &RoleSource::Common(epoch),
            )? {
                edge = Some(self.grant.rules)
            }
            Ok(())
        };
        if let Some(p) = &proposal {
            native.palw_tb1_read_schedule_state(tip, p.source_parent, &mut |origin| {
                native.palw_tb1_read_schedule_state(tip, tip, &mut |s| visit(s, origin))
            })?;
        } else {
            native.palw_tb1_read_schedule_state(tip, tip, &mut |s| visit(s, s))?;
        }
        if !called
            || !super::super::edge_review::successor_binding(
                native,
                tip,
                import,
                intent.parent_assignment,
                intent.parent_authority,
                intent.assignment,
                edge,
            )?
            || !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, body)?
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
    pub(in crate::palw_tb1_holder) fn prepare(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        connected: bool,
        occupied: impl Fn(TransactionOutpoint) -> bool,
        spend: impl Fn(TransactionOutpoint) -> io::Result<Option<Transaction>>,
    ) -> io::Result<Option<(Hash64, u64, Transaction, CandidateGuard, Option<u64>)>> {
        if (!connected && !self.grant.recover_pooled_key) || self.retry.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return Ok(None);
        }
        self.retry = Some(Instant::now());
        if native.is_consensus_in_transitional_ibd_state() || !self.enabled(native.get_virtual_daa_score())? {
            return Ok(None);
        }
        let tip = native.get_sink();
        let epoch = native.pruning_import_status().map_err(io::Error::other)?.0.epoch;
        handover_votes::current(native, tip, epoch)?;
        let view = native.palw_producer_read_generation_v1();
        let Some(generation) = self.next(native, tip)? else { return Ok(None) };
        let root = &self.worker.root;
        let file = name(self.id, generation);
        let original = bounded_packet(&root.join(&file), MAX_RECORD)?;
        let incoming = match checked_directory(self.mode.source(root)?) {
            Ok(directory) => bounded_packet(&directory.join(&file), MAX_RECORD)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound && (original.is_some() || self.grant.recover_pooled_key) => None,
            Err(e) => return Err(e),
        };
        let point = source(&self.grant, generation)?;
        // A legacy approval only authorizes checking whether the input
        // is free. Never read or derive an envelope from a pool row for it.
        if !self.grant.recover_pooled_key && occupied(point) {
            return Ok(None);
        }
        let snapshot = || if self.grant.recover_pooled_key { spend(point) } else { Ok(None) };
        let Some(record) = pooled::Candidate::select(
            self.id,
            generation,
            point,
            self.grant.recover_pooled_key,
            original.as_deref(),
            incoming.as_deref(),
            snapshot()?,
            || self.worker.next_intent(native, tip, epoch, true),
        )?
        else {
            return Ok(None);
        };
        let tx = &record.tx;
        if original.is_some()
            && action_journal::key_permit(root, tx, kaspa_core::time::unix_now(), action_journal::KeySender::Relay, false)?
                != SendPermit::Ready
        {
            return Ok(None);
        }
        let clock = CandidateGuard::for_packet(&tx.payload, view)?;
        clock.check(native)?;
        let (_, candidate) = native.palw_tb1_candidate_clock(tip)?;
        if !self.enabled(candidate)? || !self.worker.staged_scope(candidate) {
            return Ok(None);
        }
        let Some(entry) = native.get_checked_selected_utxo_entry_v1(point)? else { return Ok(None) };
        if native.get_checked_virtual_utxo_entry_v1(point)?.as_ref() != Some(&entry)
            || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point)
            || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
            || entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    native.get_virtual_daa_score(),
                    config.params.coinbase_spend_maturity(),
                    None,
                )
        {
            return Ok(None);
        }
        let cap = self.grant.relay_key_fee_cap_sompi.ok_or_else(|| invalid("no relay authority"))?;
        kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(config, &self.payer, point, &entry, tx.payload.clone(), cap)
            .map_err(invalid)?
            .verify_signed(tx)
            .map_err(invalid)?;
        kaspa_consensus_core::palw_tb1::common_role::funded::check_payment(&config.params, candidate, tx, &entry, true)?;
        self.check_key(native, tip, epoch, &record.intent, tx, candidate)?;
        handover_votes::current(native, tip, epoch)?;
        clock.check(native)?;
        if !self.enabled(candidate)? {
            return Ok(None);
        }
        let dispatch = record.can_dispatch(snapshot()?.as_ref())?;
        if original.is_none() {
            retain_once(root, &file, &record.bytes)?;
            kaspa_core::info!(
                "[palw-tb1-key-relay] retained verified KEY approval={} generation={} from_pool={}",
                self.id,
                generation,
                incoming.is_none()
            );
        }
        if !connected || !dispatch || occupied(point) {
            return Ok(None);
        }
        if action_journal::key_permit(root, tx, kaspa_core::time::unix_now(), action_journal::KeySender::Relay, false)?
            != SendPermit::Ready
        {
            return Ok(None);
        }
        handover_votes::current(native, tip, epoch)?;
        clock.check(native)?;
        Ok(Some((tip, epoch, record.tx, clock, view)))
    }

    pub(in crate::palw_tb1_holder) fn authorized(&self, tx: &Transaction, daa: u64) -> io::Result<bool> {
        let root = &self.worker.root;
        if !self.enabled(daa)? || !self.worker.staged_scope(daa) {
            return Ok(false);
        }
        let [input] = tx.inputs.as_slice() else { return Err(invalid("unexpected KEY relay input count")) };
        let offset = self
            .grant
            .key_inputs
            .iter()
            .position(|p| *p == input.previous_outpoint)
            .ok_or_else(|| invalid("unapproved relay input"))?;
        let generation = self
            .grant
            .first_successor
            .checked_add(u16::try_from(offset).map_err(invalid)?)
            .ok_or_else(|| invalid("invalid relay ordinal"))?;
        let raw = bounded_packet(&root.join(name(self.id, generation)), MAX_RECORD)?
            .ok_or_else(|| invalid("missing verified KEY relay original"))?;
        let (_, original) = decode(&raw, self.id, generation)?;
        if borsh::to_vec(tx)? != borsh::to_vec(&original)? {
            return Err(invalid("relay payment or witness changed"));
        }
        let incoming = match checked_directory(self.mode.source(root)?) {
            Ok(directory) => bounded_packet(&directory.join(name(self.id, generation)), MAX_RECORD)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        reconcile(Some(&raw), incoming.as_deref())?;
        Ok(true)
    }

    pub(in crate::palw_tb1_holder) fn reserve(&self, tx: &Transaction, now: u64, daa: u64, tip: Hash64) -> io::Result<SendPermit> {
        if !self.authorized(tx, daa)? {
            return Ok(SendPermit::Backoff);
        }
        let permit = action_journal::reserve_key_at(&self.worker.root, tx, now, action_journal::KeySender::Relay, tip)?;
        if permit == SendPermit::Ready && !self.authorized(tx, daa)? {
            return Ok(SendPermit::Backoff);
        }
        Ok(permit)
    }
}

fn reconcile<'a>(retained: Option<&'a [u8]>, received: Option<&'a [u8]>) -> io::Result<Option<&'a [u8]>> {
    if let (Some(old), Some(new)) = (retained, received)
        && old != new
    {
        return Err(invalid("conflicting elected KEY relay original"));
    }
    Ok(retained.or(received))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relay_inhibition_survives_a_dangling_stop_link() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!stopped(tmp.path()).unwrap());
        std::os::unix::fs::symlink("missing", tmp.path().join(STOP)).unwrap();
        assert!(stopped(tmp.path()).unwrap());
    }
    #[test]
    fn relay_loads_only_a_dedicated_outbox_and_refuses_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let mut mode = Mode { approval: Hash64::from_u64_word(1), source_dir: None };
        assert_eq!(mode.source(tmp.path()).unwrap(), tmp.path().join("key-relay"));
        mode.source_dir = Some("relative/key-relay".into());
        assert!(mode.source(tmp.path()).is_err());
        mode.source_dir = Some(tmp.path().join("common-87-keys"));
        assert!(mode.source(tmp.path()).is_err());
        let path = tmp.path().join("key-relay");
        std::os::unix::fs::symlink(tmp.path(), &path).unwrap();
        mode.source_dir = Some(path);
        assert!(checked_directory(mode.source(tmp.path()).unwrap()).is_err());
    }

    #[test]
    fn relay_can_reopen_an_original_but_never_replace_the_witness() {
        let original = &[1, 2, 3][..];
        assert!(reconcile(None, None).unwrap().is_none());
        assert_eq!(reconcile(None, Some(original)).unwrap(), Some(original));
        assert_eq!(reconcile(Some(original), None).unwrap(), Some(original));
        assert_eq!(reconcile(Some(original), Some(original)).unwrap(), Some(original));
        assert!(reconcile(Some(original), Some(&[1, 2, 4])).is_err());
    }
    #[test]
    fn relay_record_is_generation_and_grant_specific() {
        let h = Hash64::from_u64_word;
        let intent = Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            generation: 4,
            assignment: h(3),
            seat: 1,
            terms: Hash64::default(),
            proposal: vec![],
        };
        let tx = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![1, 2, 3]);
        let mut raw = encode(h(8), &intent, &tx).unwrap();
        assert_eq!(decode(&raw, h(8), 4).unwrap().0, intent);
        assert!(decode(&raw, h(9), 4).is_err());
        assert!(decode(&raw, h(8), 5).is_err());
        assert!(decode(&raw[..raw.len() - 1], h(8), 4).is_err());
        raw.push(0);
        assert!(decode(&raw, h(8), 4).is_err());
    }
}
