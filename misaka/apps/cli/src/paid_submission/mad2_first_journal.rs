//! Local first-enrollment reservations. The reviewed tip is a live condition,
//! not a new grant. Reopening a role never creates another signing opportunity.
use super::{
    CliError, CliResult, Hash64, RpcTransaction, Transaction, error, hash,
    signing_journal::{self as records, Journal, Step},
};
use kaspa_consensus_core::{
    config::{Config, params::Params},
    palw_tb1::mad2_authority,
};
use misaka_cli::{
    mad2_enrollment::service,
    paid_hex64::{self, Funding},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const LIMIT: usize = 2 << 20;
const ORIGIN_LIMIT: usize = 4096;

pub(super) struct First {
    stage: Hash64,
    deadline: u64,
    block: Hash64,
    parent: Hash64,
    daa: u64,
}

impl First {
    pub(super) fn at(params: &Params, block: Hash64, parent: Hash64, daa: u64) -> Result<Option<Self>, CliError> {
        let Some(stage) = params.palw_mad2_first.filter(|stage| daa >= stage.activation_daa) else { return Ok(None) };
        if !stage.accepts(daa)
            || stage.genesis != params.genesis.hash
            || block == parent
            || block == Hash64::default()
            || parent == Hash64::default()
        {
            return Err(error("invalid first enrollment point or expired term"));
        }
        Ok(Some(Self {
            stage: stage.id().map_err(error)?,
            deadline: stage.end().ok_or_else(|| error("invalid first enrollment deadline"))?,
            block,
            parent,
            daa,
        }))
    }

    fn origin(&self) -> Value {
        json!({"block":self.block,"parent":self.parent,"daa":self.daa})
    }

    fn retain<T: Serialize + DeserializeOwned>(
        &self,
        grant: &Path,
        role: &str,
        request: Value,
        sign: impl FnOnce() -> Result<T, CliError>,
        verify: impl Fn(&T) -> CliResult,
    ) -> Result<(T, PathBuf), CliError> {
        // Independent of output names, current tip, and the digest of a replacement grant.
        let file = fs::canonicalize(grant).map_err(error)?;
        if !file.is_file() {
            return Err(error("first enrollment grant must be a regular file"));
        }
        let dir = file.with_file_name(format!(".testnet12-mad2-first-{role}"));
        let binding = records::digest(&("T12/first-enrollment/v1", self.stage, self.deadline, role, &request))?;
        let fresh = match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                File::open(dir.parent().ok_or_else(|| error("missing grant directory"))?).and_then(|d| d.sync_all()).map_err(error)?;
                true
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
            Err(e) => return Err(error(e)),
        };
        let journal = if fresh { Journal::open(&dir, binding)? } else { Journal::resume(&dir, binding)? };
        let path = dir.join("original.json");
        if fresh {
            records::retain(&path, &self.origin(), ORIGIN_LIMIT)?;
        }
        let origin = records::read::<Value>(&path, ORIGIN_LIMIT)?
            .ok_or_else(|| error("missing original MAD2 signing point; preserve reservation"))?;
        let intent = json!({"stage":self.stage,"deadlineExclusive":self.deadline,"role":role,
                            "original":origin,"approved":request});
        if fresh {
            let Step::Fresh(token) = journal.begin::<T>("signature", &intent, LIMIT)? else {
                return Err(error("unexpected existing first enrollment signature"));
            };
            let signed = sign()?;
            verify(&signed)?;
            token.complete(&signed)?;
        }
        // A lost intent AND result must not turn a reserved directory into a fresh grant.
        let saved = journal
            .inspect::<T>("signature", &intent, LIMIT)?
            .ok_or_else(|| error("missing reserved MAD2 signature; automatic re-signing forbidden"))?;
        verify(&saved)?;
        Ok((saved, dir))
    }

    pub(super) fn owner(
        &self,
        path: &Path,
        slot: u32,
        message: Hash64,
        prepared: &service::PreparedConsent,
    ) -> Result<service::SignedConsent, CliError> {
        self.retain(
            path,
            &format!("owner-{slot}"),
            json!({"slot":slot,"message":message}),
            || prepared.sign().map_err(error),
            |saved| prepared.verify(saved).map_err(error),
        )
        .map(|r| r.0)
    }
}

pub(super) struct Handoff {
    path: PathBuf,
    receipt: Value,
}

impl Handoff {
    /// Once the pair could have left the CLI, never wrap it for another parent.
    pub(super) fn seal(&self) -> CliResult {
        records::retain(&self.path, &self.receipt, ORIGIN_LIMIT)
    }
}

pub(super) enum Payment {
    Consent { enrollment: Vec<u8> },
    Enrollment { class: Hash64, container: Hash64, consent: Option<Transaction> },
}

pub(super) fn fund(
    first: Option<&First>,
    config: &Config,
    grant: &Path,
    input: Funding,
    payload: Vec<u8>,
    payment: Payment,
) -> Result<(RpcTransaction, Option<Handoff>), CliError> {
    let Some(first) = first else {
        return Ok((paid_hex64::fund(config, input, payload).map_err(error)?, None));
    };
    let (role, companion, paired) = match payment {
        Payment::Consent { enrollment }
            if payload.starts_with(mad2_authority::BOND_CONSENT_TAG) && enrollment.starts_with(mad2_authority::TAG) =>
        {
            ("consent", json!({"enrollment":records::digest(&enrollment)?}), false)
        }
        Payment::Enrollment { class, container, consent: Some(tx) }
            if payload.starts_with(mad2_authority::TAG)
                && tx.payload.starts_with(mad2_authority::BOND_CONSENT_TAG)
                && tx.inputs.len() == 1
                && tx.inputs[0].previous_outpoint != input.point =>
        {
            ("enrollment", json!({"class":class,"container":container,"consentId":tx.id(),"consentHash":hash(&tx)}), true)
        }
        _ => return Err(error("first enrollment requires the complete reviewed pair with distinct inputs")),
    };
    let prepared = input.prepare_holder_payment(config, payload.clone()).map_err(error)?;
    let request = json!({"input":input.point,"output":input.output,"acceptingDaa":input.accepting_daa,
                         "cap":input.approved_fee_cap(),"unsigned":hash(prepared.unsigned_transaction()),"companion":companion});
    let (wire, directory) = first.retain(
        grant,
        role,
        request,
        || paid_hex64::fund(config, input, payload).map_err(error),
        |saved: &RpcTransaction| {
            let tx = Transaction::try_from(saved.clone()).map_err(error)?;
            prepared.verify_signed(&tx).map_err(error)
        },
    )?;
    let handoff = if paired {
        let tx = Transaction::try_from(wire.clone()).map_err(error)?;
        Some(Handoff {
            path: directory.join("handoff.json"),
            receipt: json!({"stage":first.stage,"origin":first.origin(),"id":tx.id(),"hash":hash(&tx),"companion":companion}),
        })
    } else {
        None
    };
    Ok((wire, handoff))
}

// FirstEnrollmentV1 is only installed for a chain with the old term already
// expired. Even a packet pinned below A can be included by the crossing child.
pub(super) fn reject_individual_send(params: &Params, group: &[Transaction]) -> CliResult {
    if params.palw_mad2_first.is_some()
        && group.iter().any(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && (tx.payload.starts_with(mad2_authority::TAG) || tx.payload.starts_with(mad2_authority::BOND_CONSENT_TAG))
        })
    {
        return Err(error("first enrollment and consent require a single reviewed heartbeat block; individual submission refused"));
    }
    Ok(())
}

/// The consent may come from a different payer. Check its existing signature
/// and live outpoint without reading that payer's seed or issuing another fee.
fn verify_consent_fee(tx: &Transaction, entry: &kaspa_consensus_core::tx::UtxoEntry) -> CliResult {
    use kaspa_consensus_core::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_spk};
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
        return Err(error("first consent needs one fee input and one change output"));
    };
    let key = input.signature_script.last_chunk::<MLDSA87_PUBKEY_LEN>().ok_or_else(|| error("missing consent fee key"))?;
    let spk = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
    if spk != entry.script_public_key
        || change.script_public_key != spk
        || change.value == 0
        || change.value >= entry.amount
        || !tx.payload.starts_with(mad2_authority::BOND_CONSENT_TAG)
        || tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
    {
        return Err(error("first consent fee differs from its holder or selected output"));
    }
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    kaspa_pq_validator_core::palw_carrier::verify_retained_fee_carrier(unsigned, entry.clone(), &MLDSA87VerificationKey::new(*key), tx)
        .map_err(error)
}

pub(super) async fn check_companion(
    node: &crate::wallet::NodeView,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    tx: &Transaction,
) -> CliResult {
    use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;
    use kaspa_rpc_core::api::rpc::RpcApi;
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
        return Err(error("invalid consent fee payment shape"));
    };
    let point = input.previous_outpoint;
    if state.qf1_supplier_input_reserved(point) || state.bond(&PalwBondKeyV2(point)).is_some() {
        return Err(error("first consent fee input is reserved or bonded"));
    }
    let address = kaspa_txscript::extract_script_pub_key_address(&change.script_public_key, node.params.prefix()).map_err(error)?;
    let coins = crate::wallet::page_all(node, &address).await?;
    let coin = coins
        .iter()
        .find(|u| u.selectable() && u.outpoint == point)
        .ok_or_else(|| error("first consent fee input is no longer spendable"))?;
    verify_consent_fee(tx, &coin.entry)?;
    let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
    if pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving)).any(|entry| {
        entry.transaction.inputs.iter().any(|i| i.previous_outpoint == kaspa_rpc_core::RpcTransactionOutpoint::from(point))
    }) {
        return Err(error("first consent fee input has a pending spend; reconcile before signing"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::params::{OverrideParams, palw_t12_shipped_params},
        palw_gc2::capacity_v1::CapacityAnchorV1,
        palw_tb1::mad2_first::FirstEnrollmentV1,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn first(n: u64) -> First {
        First { stage: h(1), deadline: 10_000, block: h(n), parent: h(n - 1), daa: n }
    }

    #[test]
    fn incomplete_or_lost_signature_cannot_be_recreated() {
        let tmp = tempfile::tempdir().unwrap();
        let grant = tmp.path().join("grant");
        fs::write(&grant, b"test").unwrap();
        let reserve = |role: &str, ok| {
            first(3).retain(
                &grant,
                role,
                json!({"message":"A"}),
                || if ok { Ok(17u64) } else { Err(error("signer disconnected")) },
                |_| Ok(()),
            )
        };
        assert!(reserve("owner-0", false).is_err());
        assert!(reserve("owner-0", true).is_err());
        for (i, name) in ["scope.json", "original.json", "signature.completed.json", "signature.intent.json"].iter().enumerate() {
            let role = format!("test-{i}");
            let (_, dir) = reserve(&role, true).unwrap();
            fs::remove_file(dir.join(name)).unwrap();
            assert!(reserve(&role, true).is_err());
        }
        let (_, dir) = reserve("both", true).unwrap();
        fs::remove_file(dir.join("signature.completed.json")).unwrap();
        fs::remove_file(dir.join("signature.intent.json")).unwrap();
        assert!(reserve("both", true).is_err());
    }

    #[test]
    fn simultaneous_grants_and_fresh_tips_cannot_repeat_a_signature() {
        let tmp = tempfile::tempdir().unwrap();
        let grant = tmp.path().join("grant");
        fs::write(&grant, b"test").unwrap();
        let calls = AtomicUsize::new(0);
        let sign = |point: First, grant: &Path, request: Value| {
            point.retain(grant, "owner-1", request, || Ok(calls.fetch_add(1, Ordering::SeqCst)), |_| Ok(()))
        };
        let request = json!({"message":"fixed"});
        std::thread::scope(|scope| {
            let left = scope.spawn(|| sign(first(3), &grant, request.clone()));
            let right = scope.spawn(|| sign(first(4), &grant, request.clone()));
            let ok = [left.join().unwrap(), right.join().unwrap()];
            assert!(ok.iter().any(Result::is_ok));
        });
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&grant, &alias).unwrap();
        assert_eq!(sign(first(5), &alias, request.clone()).unwrap().0, 0);
        assert!(sign(first(5), &grant, json!({"message":"other"})).is_err());
        assert!(sign(First { stage: h(8), ..first(5) }, &grant, request.clone()).is_err());
        assert!(sign(First { deadline: 9999, ..first(5) }, &grant, request).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    fn fixture() -> (Params, u64) {
        let overrides: OverrideParams =
            serde_json::from_slice(include_bytes!("../../tests/fixtures/testnet12-paid-review-only.json")).unwrap();
        let mut params = palw_t12_shipped_params().override_params(overrides).unwrap();
        let cut = params.public_model_profile_at(100_000).unwrap().service_until_exclusive + 100;
        let stage = FirstEnrollmentV1::new(
            &params,
            cut,
            CapacityAnchorV1 { block: h(7), daa_score: cut - 1, blue_score: cut - 2, palw_state: h(8) },
        )
        .unwrap();
        params.install_mad2_first_activation(stage).unwrap();
        (params, cut)
    }

    #[test]
    fn first_only_refuses_individual_sends_before_any_member() {
        let (params, cut) = fixture();
        assert!(First::at(&params, h(4), h(3), cut - 1).unwrap().is_none());
        assert!(First::at(&params, h(4), h(4), cut).is_err());
        assert!(First::at(&params, h(4), h(3), cut + 4096).is_err());
        let carrier = |payload: &[u8]| super::super::unsigned_committee_carrier(payload.to_vec(), None);
        let a = carrier(mad2_authority::TAG);
        let b = carrier(mad2_authority::BOND_CONSENT_TAG);
        let unrelated = carrier(b"other");
        for group in [
            vec![a.clone()],
            vec![b.clone()],
            vec![a.clone(), b.clone()],
            vec![b, a],
            vec![unrelated.clone(), carrier(mad2_authority::TAG)],
        ] {
            assert!(reject_individual_send(&params, &group).is_err());
            assert!(reject_individual_send(&palw_t12_shipped_params(), &group).is_ok());
        }
        assert!(reject_individual_send(&params, &[unrelated]).is_ok());
    }

    #[test]
    fn real_fee_signatures_survive_rpc_failure_and_handoff_is_pinned() {
        use libcrux_ml_dsa::ml_dsa_87;
        let tmp = tempfile::tempdir().unwrap();
        let grant = tmp.path().join("funding.json");
        let seed = tmp.path().join("fixture-seed");
        fs::write(&seed, [0x37u8; 32]).unwrap();
        let key = ml_dsa_87::generate_key_pair([0x37; 32]);
        let spk = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes(),
        );
        let output =
            kaspa_rpc_core::RpcTransactionOutput { value: 10_000_000_000, script_public_key: spk.clone(), verbose_data: None };
        let funding = |index: u32, cap: u64| -> Funding {
            let data = json!({"point":TransactionOutpoint::new(h(19),index),"output":output,"accepting_daa":1,
                              "payer_seed":seed,"fee_cap":cap});
            fs::write(&grant, serde_json::to_vec(&data).unwrap()).unwrap();
            serde_json::from_value(data).unwrap()
        };
        let (params, cut) = fixture();
        let origin = First::at(&params, h(3), h(2), cut).unwrap().unwrap();
        let later = First::at(&params, h(4), h(3), cut + 1).unwrap().unwrap();
        let config = Config::new(params);
        let mut a = mad2_authority::TAG.to_vec();
        let mut b = mad2_authority::BOND_CONSENT_TAG.to_vec();
        a.resize(20980, 1);
        b.resize(39524, 2);
        let consent =
            |at: &First, cap| fund(Some(at), &config, &grant, funding(0, cap), b.clone(), Payment::Consent { enrollment: a.clone() });
        assert!(consent(&origin, 1).is_err());
        assert!(!tmp.path().join(".testnet12-mad2-first-consent").exists());
        let (wire, handoff) = consent(&origin, 1_000_000).unwrap();
        assert!(handoff.is_none());
        assert_eq!(serde_json::to_vec(&wire).unwrap(), serde_json::to_vec(&consent(&later, 1_000_000).unwrap().0).unwrap());
        assert!(consent(&later, 1_000_001).is_err());
        let signed = Transaction::try_from(wire).unwrap();
        let entry = UtxoEntry::new(output.value, spk, 1, false);
        verify_consent_fee(&signed, &entry).unwrap();
        let mut changed = signed.clone();
        changed.inputs[0].signature_script[4] ^= 1;
        changed.finalize();
        assert_eq!(changed.id(), signed.id());
        assert!(verify_consent_fee(&changed, &entry).is_err());

        let enrollment = |at: &First, index, companion| {
            fund(
                Some(at),
                &config,
                &grant,
                funding(index, 1_000_000),
                a.clone(),
                Payment::Enrollment { class: h(30), container: h(31), consent: Some(companion) },
            )
        };
        assert!(enrollment(&origin, 0, signed.clone()).is_err());
        let (saved, _) = enrollment(&origin, 1, signed.clone()).unwrap();
        // No export: tip changed during the final RPC. Reuse only identical bytes on a new review.
        let (recovered, release) = enrollment(&later, 1, signed.clone()).unwrap();
        assert_eq!(serde_json::to_vec(&saved).unwrap(), serde_json::to_vec(&recovered).unwrap());
        let release = release.unwrap();
        release.seal().unwrap();
        release.seal().unwrap();
        assert!(enrollment(&origin, 1, signed.clone()).unwrap().1.unwrap().seal().is_err());
        assert!(enrollment(&later, 1, changed).is_err());
        assert!(enrollment(&later, 2, signed).is_err());

        // A valid checksum of a modified completion cannot replace a signature.
        let path = tmp.path().join(".testnet12-mad2-first-consent/signature.completed.json");
        let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut forged: RpcTransaction = serde_json::from_value(raw["payload"].clone()).unwrap();
        forged.inputs[0].signature_script[4] ^= 1;
        raw["payload"] = json!(forged);
        raw["payload_digest"] = json!(records::digest(&raw["payload"]).unwrap());
        fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
        let why = consent(&later, 1_000_000).err().unwrap();
        assert!(why.msg.contains("signature verification failed"), "{}", why.msg);
        assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&raw).unwrap());
    }
}
