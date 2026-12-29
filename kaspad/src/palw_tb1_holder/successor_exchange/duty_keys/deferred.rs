//! Locally pinned, unsigned settings for one isolated native successor election.
use super::*;
use kaspa_consensus_core::{config::Config, tx::TransactionOutpoint};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    duty_keys::{DUTY_KEY_FEE_TOKEN, DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_WORKER_DOMAIN},
    legacy::{AutonomousOperationPolicyV1, CommonFeePlanV1, SignedAutonomousOperationPolicyV1},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

const PIN: &str = "MISAKA_HOLDER_SUCCESSOR_SCOPE_BLAKE2B";
const SCOPE: &str = "pending-successor-scope-v1.json";
const INTENT: &str = "pending-successor-activation-v1.intent";
const SIGNED: &str = "pending-successor-activation-v1.signed";
const OP: &str = "autonomous-operation-policy-v1.json";

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub(in crate::palw_tb1_holder) struct Cut {
    pub(super) assignment: Hash64,
    pub(super) seat: u8,
    pub(super) bond: TransactionOutpoint,
    scope: Hash64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    bond: TransactionOutpoint,
    input_sompi: u64,
    duty: DutyKeyPolicyTermsV1,
    payer: AutonomousOperationPolicyV1,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    cut: Cut,
    duty: SignedDutyKeyPolicyV1,
    payer: SignedAutonomousOperationPolicyV1,
}
pub(in crate::palw_tb1_holder) struct Pending {
    scope: Scope,
    digest: Hash64,
    worker: Worker,
    activation_journal: PathBuf,
}
fn load<T: serde::de::DeserializeOwned>(root: &Path, name: &str) -> io::Result<Option<T>> {
    bounded_packet(&root.join(name), 1 << 20)?.map(|raw| serde_json::from_slice(&raw).map_err(invalid)).transpose()
}
fn checked_scope(raw: &[u8], pin: &std::ffi::OsStr) -> io::Result<(Scope, Hash64)> {
    let digest = Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array());
    if pin.to_str() != Some(digest.to_string().as_str()) {
        return Err(invalid("deferred successor operator scope pin mismatch"));
    }
    Ok((serde_json::from_slice(raw)?, digest))
}
pub(super) fn restored_cut(root: &Path) -> io::Result<Option<Cut>> {
    Ok(load::<Bundle>(root, SIGNED)?.map(|record| record.cut))
}
impl Pending {
    pub(in crate::palw_tb1_holder) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        Self::open_pinned(root, root, std::env::var_os(PIN).as_deref(), params)
    }

    pub(in crate::palw_tb1_holder) fn open_additional(root: &Path, params: &Params) -> io::Result<Option<(PathBuf, Option<Self>)>> {
        let journal = root.join("additional-successor-v1");
        let pin = std::env::var_os("MISAKA_HOLDER_ADDITIONAL_SUCCESSOR_SCOPE_BLAKE2B");
        if !journal.try_exists()? && pin.is_none() {
            return Ok(None);
        }
        if !std::fs::symlink_metadata(&journal)?.file_type().is_dir() || pin.is_none() {
            return Err(invalid("additional successor requires its own directory and operator pin"));
        }
        let previous_pin = std::env::var_os(PIN).ok_or_else(|| invalid("additional successor requires the original operator pin"))?;
        let previous_bytes = bounded_packet(&root.join(SCOPE), 1 << 20)?
            .ok_or_else(|| invalid("additional successor requires the original scope"))?;
        let next_bytes = bounded_packet(&journal.join(SCOPE), 1 << 20)?
            .ok_or_else(|| invalid("additional successor scope is missing"))?;
        let (previous, _) = checked_scope(&previous_bytes, &previous_pin)?;
        let pin = pin.ok_or_else(|| invalid("additional successor requires an operator pin"))?;
        let (next, _) = checked_scope(&next_bytes, &pin)?;
        if previous.duty.initial_assignment == next.duty.initial_assignment
            || previous.duty.initial_authority == next.duty.initial_authority
            || previous.payer.authorized_sources.iter().any(|point| next.payer.authorized_sources.contains(point))
        {
            return Err(invalid("additional successor reuses the original predecessor or payer inputs"));
        }
        let pending = Self::open_pinned(root, &journal, Some(&pin), params)?;
        Ok(Some((journal, pending)))
    }

    fn open_pinned(
        root: &Path,
        activation_journal: &Path,
        configured: Option<&std::ffi::OsStr>,
        params: &Params,
    ) -> io::Result<Option<Self>> {
        let raw = bounded_packet(&activation_journal.join(SCOPE), 1 << 20)?;
        let (raw, pin) = match (raw, configured) {
            (None, None) if !activation_journal.join(INTENT).try_exists()? && !activation_journal.join(SIGNED).try_exists()? => return Ok(None),
            (Some(raw), Some(pin)) => (raw, pin),
            _ => return Err(invalid("deferred successor scope and its operator pin are required together")),
        };
        let (scope, digest) = checked_scope(&raw, pin)?;
        let terms = &scope.duty;
        terms.check_finite()?;
        scope.payer.validate()?;
        scope.payer.check_params(params)?;
        if !params.is_paid_rolling_court_v7()
            || params.palw_fast_final600.is_some()
            || terms.version != 2
            || terms.genesis != params.genesis.hash
            || terms.profile != terms.genesis
            || terms.consensus_params != params.consensus_params_id()
            || terms.consensus_schedule != params.consensus_schedule_id()
            || terms.maximum_successor_generations != 1
            || terms.maximum_bindings != 1
            || (terms.not_before_daa, terms.expires_daa, terms.drain_until_daa)
                != (scope.payer.not_before_daa, scope.payer.expires_daa, scope.payer.drain_until_daa)
            || scope.input_sompi == 0
            || scope.payer.authorized_sources.contains(&scope.bond)
        {
            return Err(invalid("deferred successor settings exceed the isolated original duty"));
        }
        let kp = |path: &str| super::super::read_key(&root.join(path)).map(ml_dsa_87::generate_key_pair);
        let owner = kp("resident-duty-owner-87.seed")?;
        let worker_key = kp("common-87-keys/common-signing-87.seed")?;
        let payer = kp("ready-fee.seed")?;
        let keys = [*owner.verification_key.as_ref(), *worker_key.verification_key.as_ref()];
        if [terms.owner, terms.worker] != keys.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k))
            || scope.payer.payer != kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref())
        {
            return Err(invalid("deferred signer identity differs from reviewed custody"));
        }
        let worker = Worker {
            root: root.into(),
            journal: activation_journal.into(),
            params: params.clone(),
            terms: terms.clone(),
            id: terms.id()?,
            keys,
            activation: None,
            intents: Vec::new(),
            role_cursor: 0,
            role_references: BTreeMap::new(),
        };
        worker.check_local_keys()?;
        // The original single-generation configuration keeps its on-disk layout.
        let me = Self { scope, digest, worker, activation_journal: activation_journal.into() };
        me.check_plan()?;
        if let Some(bundle) = load::<Bundle>(&me.activation_journal, SIGNED)? {
            me.restore(&bundle)?;
            return Ok(None);
        }
        if activation_journal.join(DUTY_KEY_POLICY_FILE).try_exists()? || activation_journal.join(OP).try_exists()? {
            return Err(invalid("deferred successor conflicts with pre-existing signed policies"));
        }
        Ok(Some(me))
    }
    pub(in crate::palw_tb1_holder) fn has_initial_fee_entries(&self) -> io::Result<bool> {
        let base: CommonFeePlanV1 = load(&self.activation_journal, "common-fees.json")?
            .ok_or_else(|| invalid("missing initial fee plan"))?;
        Ok(!base.entries.is_empty())
    }

    fn check_plan(&self) -> io::Result<()> {
        let base: CommonFeePlanV1 = load(&self.activation_journal, "common-fees.json")?
            .ok_or_else(|| invalid("missing original plan for this successor authorization"))?;
        let next: CommonFeePlanV1 = load(&self.activation_journal, "common-fees-next.json")?
            .ok_or_else(|| invalid("missing appended plan for this successor authorization"))?;
        let payer = &self.scope.payer;
        if base.genesis != self.worker.terms.genesis
            || next.genesis != base.genesis
            || base.maximum_fee_sompi != next.maximum_fee_sompi
            || next.maximum_fee_sompi != payer.maximum_fee_per_action_sompi
            || !next.entries.starts_with(&base.entries)
            || payer.service_income.is_some()
            || payer.confirmed_change.is_some()
            || super::super::funding::autonomy_policy::plan_id(&borsh::to_vec(&next)?) != payer.fee_plan
        {
            return Err(invalid("deferred fee authority changes the original fee plan"));
        }
        use super::super::funding::role;
        let mut roots = HashSet::new();
        for row in &base.entries {
            let point = role::original_fee_input(row, self.worker.terms.initial_assignment, self.worker.terms.initial_authority)?;
            if !roots.insert(point) {
                return Err(invalid("duplicate original root"));
            }
        }
        let mut next_roots = HashSet::new();
        let mut names = HashSet::new();
        let mut token = false;
        for row in &next.entries[base.entries.len()..] {
            if !role::is_v7_extension(self.worker.id, row)? || !names.insert(&row.packet) {
                return Err(invalid("unapproved extension row"));
            }
            if row.packet == DUTY_KEY_FEE_TOKEN {
                token = true;
                continue;
            }
            let point = crate::palw_producer::parse_outpoint(&row.outpoint).map_err(invalid)?;
            if role::fee_generation(&row.packet)? != Some(1) || roots.contains(&point) || !next_roots.insert(point) {
                return Err(invalid("successor source generation or outpoint differs"));
            }
        }
        if !token
            || next_roots != payer.authorized_sources.iter().copied().collect()
            || next_roots.is_empty()
            || u64::try_from(next_roots.len()).ok().and_then(|n| n.checked_mul(self.scope.input_sompi))
                != Some(payer.maximum_reserved_input_sompi)
        {
            return Err(invalid("deferred source allocation differs from the exact finite plan"));
        }
        Ok(())
    }
    fn restore(&self, bundle: &Bundle) -> io::Result<()> {
        let root = &self.worker.root;
        if bundle.cut.scope != self.digest
            || bundle.cut.bond != self.scope.bond
            || bundle.cut.seat >= 4
            || bundle.duty.terms != self.scope.duty
            || borsh::to_vec(&bundle.payer.terms)? != borsh::to_vec(&self.scope.payer)?
            || load::<Cut>(&self.activation_journal, INTENT)?.as_ref() != Some(&bundle.cut)
        {
            return Err(invalid("deferred signed record differs from original scope/intent"));
        }
        bundle.duty.verify()?;
        let payer_key = ml_dsa_87::generate_key_pair(super::super::read_key(&root.join("ready-fee.seed"))?);
        if bundle.payer.verification_key_hex != faster_hex::hex_string(payer_key.verification_key.as_slice()) {
            return Err(invalid("deferred payer identity changed in the signed journal"));
        }
        let mut proof = [0; 4627];
        faster_hex::hex_decode(bundle.payer.signature_hex.as_bytes(), &mut proof).map_err(invalid)?;
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
            &payer_key.verification_key,
            &borsh::to_vec(&bundle.payer.terms)?,
            b"MISAKA/autonomous-operation-policy/v1",
            &ml_dsa_87::MLDSA87Signature::new(proof),
        )
        .map_err(|_| invalid("invalid deferred payer signature"))?;
        retain_once(&self.activation_journal, DUTY_KEY_POLICY_FILE, &serde_json::to_vec(&bundle.duty)?)?;
        retain_once(&self.activation_journal, OP, &serde_json::to_vec(&bundle.payer)?)?;
        Ok(())
    }
    fn live_cut(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<Cut>> {
        if native.is_consensus_in_transitional_ibd_state() {
            return Ok(None);
        }
        let Some(intent) = self.worker.next_intent(native, tip, import, true)? else {
            return Ok(None);
        };
        let mut owned = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            let Some(epoch) = CommonVssEpoch::from_state(state)? else {
                return Ok(());
            };
            let Some(selected) = state.tb1_common_role_assignment(epoch.round_ref(RecoveryPurpose::Role))? else {
                return Ok(());
            };
            self.worker.check_live(native, state, &intent, None, state, None)?;
            owned = selected.freeze == intent.assignment
                && selected.seats[usize::from(intent.seat)].bond.0 == self.scope.bond
                && intent.parent_assignment == self.scope.duty.initial_assignment
                && intent.parent_authority == self.scope.duty.initial_authority;
            Ok(())
        })?;
        if !owned {
            return Ok(None);
        }
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(invalid)?;
        for point in &self.scope.payer.authorized_sources {
            let Some(entry) = native.get_virtual_utxo_entry(*point) else {
                return Ok(None);
            };
            if spent(*point)
                || locked.contains(point)
                || entry.is_coinbase
                || entry.amount != self.scope.input_sompi
                || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                    != Some(self.scope.payer.payer)
            {
                return Ok(None);
            }
        }
        handover_votes::current(native, tip, import)?;
        Ok(Some(Cut { assignment: intent.assignment, seat: intent.seat, bond: self.scope.bond, scope: self.digest }))
    }
    pub(in crate::palw_tb1_holder) fn activate(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        import: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<bool> {
        let root = &self.worker.root;
        self.scope.payer.check_params(&config.params)?;
        let Some(cut) = self.live_cut(native, tip, import, spent)? else {
            return Ok(false);
        };
        self.check_plan()?;
        if let Some(bundle) = load::<Bundle>(&self.activation_journal, SIGNED)? {
            self.restore(&bundle)?;
            return Ok(true);
        }
        if let Some(original) = load::<Cut>(&self.activation_journal, INTENT)? {
            if original != cut {
                return Err(invalid("selected successor conflicts with the reserved activation"));
            }
        }
        let key = |path: &str| super::super::read_key(&root.join(path)).map(ml_dsa_87::generate_key_pair);
        let owner = key("resident-duty-owner-87.seed")?;
        let worker = key("common-87-keys/common-signing-87.seed")?;
        let payer = key("ready-fee.seed")?;
        if owner.verification_key.as_slice() != self.worker.keys[0]
            || worker.verification_key.as_slice() != self.worker.keys[1]
            || kaspa_hashes::blake2b_512_address_payload(payer.verification_key.as_ref()) != self.scope.payer.payer
        {
            return Err(invalid("deferred signing key changed before activation"));
        }
        let sign = |k: &ml_dsa_87::MLDSA87KeyPair, msg: &[u8], domain: &[u8], kind: &str| {
            signature_once(&self.activation_journal, &cut, k, msg, domain, kind, || {
                if self.live_cut(native, tip, import, spent)?.as_ref() != Some(&cut) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(())
            })
        };
        let d = borsh::to_vec(&self.scope.duty)?;
        let p = borsh::to_vec(&self.scope.payer)?;
        retain_once(&self.activation_journal, INTENT, &serde_json::to_vec(&cut)?)?;
        let duty = SignedDutyKeyPolicyV1 {
            terms: self.scope.duty.clone(),
            owner_key_hex: faster_hex::hex_string(owner.verification_key.as_slice()),
            worker_key_hex: faster_hex::hex_string(worker.verification_key.as_slice()),
            owner_signature_hex: sign(&owner, &d, DUTY_KEY_OWNER_DOMAIN, "owner")?,
            worker_signature_hex: sign(&worker, &d, DUTY_KEY_WORKER_DOMAIN, "worker")?,
        };
        let payer = SignedAutonomousOperationPolicyV1 {
            terms: self.scope.payer.clone(),
            verification_key_hex: faster_hex::hex_string(payer.verification_key.as_slice()),
            signature_hex: sign(&payer, &p, b"MISAKA/autonomous-operation-policy/v1", "payer")?,
        };
        let bundle = Bundle { cut, duty, payer };
        retain_once(&self.activation_journal, SIGNED, &serde_json::to_vec(&bundle)?)?;
        self.restore(&bundle)?;
        Ok(true)
    }
}

fn signature_once(
    root: &Path,
    cut: &Cut,
    k: &ml_dsa_87::MLDSA87KeyPair,
    msg: &[u8],
    domain: &[u8],
    kind: &str,
    validate: impl FnOnce() -> io::Result<()>,
) -> io::Result<String> {
    let record = format!("pending-successor-signature-{kind}");
    let intent = format!("{record}.intent");
    let expected = borsh::to_vec(&(cut.scope, cut.assignment, cut.seat, cut.bond, domain, msg))?;
    if let Some(raw) = bounded_packet(&root.join(&record), 4627)? {
        if bounded_packet(&root.join(&intent), 65536)?.as_deref() != Some(expected.as_slice()) {
            return Err(invalid("deferred policy signature lacks original intent"));
        }
        let signature = ml_dsa_87::MLDSA87Signature::new(raw.try_into().map_err(|_| invalid("invalid stored signature length"))?);
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&k.verification_key, msg, domain, &signature).map_err(|_| invalid("invalid stored signature"))?;
        return Ok(faster_hex::hex_string(signature.as_ref()));
    }
    if root.join(&intent).try_exists()? {
        return Err(invalid("SigningStateUncertain: deferred signer intent without signature"));
    }
    validate()?;
    retain_once(root, &intent, &expected)?;
    let signature = crate::gc2_bootstrap::sign_leaf(&k.signing_key, msg, domain, [0; 32]).map_err(|_| invalid("deferred policy signature failed"))?;
    retain_once(root, &record, signature.as_ref())?;
    Ok(faster_hex::hex_string(signature.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn successor_journals_preserve_independent_activation_intents() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let key = ml_dsa_87::generate_key_pair([74; 32]);
        let id = Hash64::from_u64_word;
        let original = Cut { assignment: id(31), seat: 2, bond: TransactionOutpoint::new(id(33), 1), scope: id(34) };
        let successor = Cut { assignment: id(35), scope: id(36), ..original.clone() };
        let sign = |journal: &Path, cut: &Cut, eligible: bool| {
            let message = cut.scope.as_bytes();
            signature_once(journal, cut, &key, &message, DUTY_KEY_OWNER_DOMAIN, "owner", || {
                if eligible { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
            })
        };
        let first_signature = sign(first.path(), &original, true).unwrap();
        assert!(sign(first.path(), &successor, true).is_err());
        assert_eq!(sign(second.path(), &successor, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(std::fs::read_dir(second.path()).unwrap().count(), 0);
        let second_signature = sign(second.path(), &successor, true).unwrap();
        assert_ne!(first_signature, second_signature);
        assert_eq!(sign(first.path(), &original, false).unwrap(), first_signature);
        assert_eq!(sign(second.path(), &successor, false).unwrap(), second_signature);
    }

    #[test]
    fn selected_deferred_signature_waits_for_eligibility_and_resumes_only_its_original_cut() {
        let root = tempfile::tempdir().unwrap();
        let key = ml_dsa_87::generate_key_pair([73; 32]);
        let id = Hash64::from_u64_word;
        let cut = Cut { assignment: id(21), seat: 2, bond: TransactionOutpoint::new(id(23), 1), scope: id(24) };
        let sign = |cut: &Cut, eligible: bool| {
            signature_once(root.path(), cut, &key, b"reviewed finite terms", DUTY_KEY_OWNER_DOMAIN, "owner", || {
                if eligible { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
            })
        };
        assert_eq!(sign(&cut, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        let signed = sign(&cut, true).unwrap();
        assert_eq!(signed, sign(&cut, false).unwrap());
        for different in [
            Cut { seat: 1, ..cut.clone() },
            Cut { scope: id(25), ..cut.clone() },
            Cut { bond: TransactionOutpoint::new(id(23), 0), ..cut.clone() },
            Cut { assignment: id(22), ..cut.clone() },
        ] {
            assert!(sign(&different, true).is_err());
        }
        std::fs::remove_file(root.path().join("pending-successor-signature-owner")).unwrap();
        assert!(sign(&cut, true).is_err());
    }
}

#[cfg(test)]
mod dispatch_tests;
