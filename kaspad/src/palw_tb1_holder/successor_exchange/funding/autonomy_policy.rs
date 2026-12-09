//! Finite, signed local authority for the existing native holder publication
//! path. It never grants consensus eligibility or makes locked money spendable.
#[path = "change.rs"]
mod change;
#[path = "income.rs"]
mod income;
use super::{bounded_packet, invalid};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{Hash64, config::Config, tx::TransactionOutpoint};
use kaspa_hashes::Hash;
use libcrux_ml_dsa::ml_dsa_87;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    io,
    path::Path,
};

const DOMAIN: &[u8] = b"MISAKA/autonomous-operation-policy/v1";
const MAX_ACTIONS: usize = 131072;
const MAX_POLICY_BYTES: usize = 1 << 20;
const MAX_RESERVATION_BYTES: usize = 16 << 10;

#[derive(Clone, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub(in crate::palw_tb1_holder) struct AutonomousOperationPolicyV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub consensus_params: Hash,
    pub consensus_schedule: Hash,
    pub gc2_profile: Option<Hash64>,
    /// Pin an adopted future FastFinal profile before its activation boundary.
    pub fast_final_profile: Option<Hash64>,
    pub payer: Hash64,
    pub change_recipient: Hash64,
    /// Digest of the complete ordered, finite common-fees plan.
    pub fee_plan: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub maximum_actions: u32,
    pub maximum_fee_per_action_sompi: u64,
    pub maximum_total_fees_sompi: u64,
    /// Conservative lifetime bound; a local observer cannot release it.
    pub maximum_reserved_input_sompi: u64,
    pub maximum_signed_bytes: u64,
    pub maximum_retry_bytes: u64,
    pub authorized_sources: Vec<TransactionOutpoint>,
    /// Separate, opt-in authority for actual new native service payouts.
    #[serde(default)]
    pub service_income: Option<ServiceIncomeAuthorityV1>,
    #[serde(default)]
    pub confirmed_change: Option<ConfirmedChangeAuthorityV1>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub(in crate::palw_tb1_holder) struct ServiceIncomeAuthorityV1 {
    pub from_block: Hash64,
    pub maximum_outputs: u32,
    pub maximum_sompi: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub(in crate::palw_tb1_holder) struct ConfirmedChangeAuthorityV1 {
    pub maximum_depth: u32,
    pub maximum_outputs: u32,
    pub maximum_total_sompi: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedPolicy {
    terms: AutonomousOperationPolicyV1,
    verification_key_hex: String,
    signature_hex: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_tb1_holder) enum SourceClass {
    SpendableNative,
    NativeGc2Reservation,
    NativeSupplierReservation,
    EarnedServiceIncome,
    /// Actual v2 Job fee lock plus an explicit new resident-group fee-plan token.
    NativeOriginalReservation,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_tb1_holder) struct Reservation {
    pub action: Hash64,
    pub binding: Hash64,
    pub sources: Vec<TransactionOutpoint>,
    pub source_class: SourceClass,
    pub fee_sompi: u64,
    pub input_sompi: u64,
    pub signed_bytes: u64,
    pub selected_tip: Hash64,
    pub import_epoch: u64,
    pub admitted_daa: u64,
}

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

pub(in crate::palw_tb1_holder) fn plan_id(bytes: &[u8]) -> Hash64 {
    digest(&[b"MISAKA/autonomous-fee-plan/v1".as_slice(), bytes].concat())
}

fn decode_hex<const N: usize>(raw: &str) -> io::Result<[u8; N]> {
    if raw.len() != N * 2 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid("autonomous policy has invalid fixed-size key or signature"));
    }
    let mut bytes = [0; N];
    for (index, pair) in raw.as_bytes().chunks_exact(2).enumerate() {
        let nibble = |byte: u8| match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => unreachable!(),
        };
        bytes[index] = nibble(pair[0]) * 16 + nibble(pair[1]);
    }
    Ok(bytes)
}

impl AutonomousOperationPolicyV1 {
    fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || self.payer != self.change_recipient
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_actions == 0
            || self.maximum_actions as usize > MAX_ACTIONS
            || self.maximum_fee_per_action_sompi == 0
            || self.maximum_fee_per_action_sompi > self.maximum_total_fees_sompi
            || self.maximum_total_fees_sompi > self.maximum_reserved_input_sompi
            || self.maximum_signed_bytes == 0
            || self.maximum_signed_bytes.checked_mul(5).is_none_or(|bytes| bytes > self.maximum_retry_bytes)
            || (self.authorized_sources.is_empty() && self.service_income.is_none())
            || self.authorized_sources.len() > MAX_ACTIONS
            || self.service_income.is_some_and(|income| {
                income.from_block == Hash64::default()
                    || income.maximum_outputs == 0
                    || income.maximum_outputs as usize > MAX_ACTIONS
                    || income.maximum_sompi == 0
                    || self.gc2_profile.is_none()
            })
            || self.confirmed_change.is_some_and(|change| {
                change.maximum_depth == 0
                    || change.maximum_depth as usize > MAX_ACTIONS
                    || change.maximum_outputs == 0
                    || change.maximum_outputs as usize > MAX_ACTIONS
                    || change.maximum_total_sompi == 0
            })
        {
            return Err(invalid("autonomous operation policy has invalid finite limits"));
        }
        let mut sources = HashSet::new();
        if self.authorized_sources.iter().any(|point| !sources.insert(*point)) {
            return Err(invalid("autonomous operation policy repeats a source"));
        }
        Ok(())
    }

    fn check_params(&self, params: &kaspa_consensus_core::config::params::Params) -> io::Result<()> {
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        if (self.network, self.genesis, self.consensus_params, self.consensus_schedule, self.gc2_profile, self.fast_final_profile)
            != (
                network,
                params.genesis.hash,
                params.consensus_params_id(),
                params.consensus_schedule_id(),
                params.isolated_gc2_profile().map(|profile| profile.id()),
                params.palw_fast_final600.map(|profile| profile.id()),
            )
        {
            return Err(invalid("UnknownProfile: autonomous authority differs from the configured native contracts"));
        }
        Ok(())
    }
}

pub(in crate::palw_tb1_holder) struct Policy {
    terms: AutonomousOperationPolicyV1,
    id: Hash64,
    reservations: BTreeMap<Hash64, Reservation>,
    reserved_fees: u64,
    reserved_input: u64,
    signed_bytes: u64,
    income: income::Book,
    change: change::Book,
}

impl Policy {
    pub(in crate::palw_tb1_holder) fn open(
        root: &Path,
        genesis: Hash64,
        fee_plan: Hash64,
        payer: &ml_dsa_87::MLDSA87VerificationKey,
    ) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&root.join("autonomous-operation-policy-v1.json"), MAX_POLICY_BYTES)? else { return Ok(None) };
        let signed: SignedPolicy = serde_json::from_slice(&raw)?;
        signed.terms.validate()?;
        let key = ml_dsa_87::MLDSA87VerificationKey::new(decode_hex::<2592>(&signed.verification_key_hex)?);
        let signature = ml_dsa_87::MLDSA87Signature::new(decode_hex::<4627>(&signed.signature_hex)?);
        if key.as_slice() != payer.as_slice()
            || signed.terms.payer != kaspa_hashes::blake2b_512_address_payload(key.as_slice())
            || signed.terms.genesis != genesis
            || signed.terms.fee_plan != fee_plan
        {
            return Err(invalid("autonomous policy changes the payer, genesis or named fee authority"));
        }
        let body = borsh::to_vec(&signed.terms)?;
        ml_dsa_87::portable::verify(&key, &body, DOMAIN, &signature)
            .map_err(|_| invalid("autonomous operation policy signature is invalid"))?;
        let id = digest(&[DOMAIN, body.as_slice()].concat());
        // Canonical body and signature are retained independently of the input filename.
        super::super::retain_once(root, &format!("autonomous-policy-{id}"), &[body.as_slice(), signature.as_ref()].concat())?;
        let mut policy = Self {
            terms: signed.terms,
            id,
            reservations: BTreeMap::new(),
            reserved_fees: 0,
            reserved_input: 0,
            signed_bytes: 0,
            income: Default::default(),
            change: Default::default(),
        };
        policy.restore_income(root)?;
        policy.restore_changes(root)?;
        let mut missing = false;
        for index in 0..policy.terms.maximum_actions as usize {
            let name = format!("autonomous-reservation-{}-{index}", policy.id);
            match bounded_packet(&root.join(name), MAX_RESERVATION_BYTES)? {
                Some(bytes) => {
                    if missing {
                        return Err(invalid("SigningStateUncertain: autonomy reservation journal has a gap"));
                    }
                    let record: Reservation =
                        borsh::from_slice(&bytes).map_err(|_| invalid("SigningStateUncertain: corrupt autonomy reservation"))?;
                    policy.check_new(&record)?;
                    policy.add(record)?;
                }
                None => missing = true,
            }
        }
        policy.validate_changes(root)?;
        policy.reconcile_changes(root)?;
        Ok(Some(policy))
    }

    fn check_new(&self, record: &Reservation) -> io::Result<()> {
        if record.admitted_daa < self.terms.not_before_daa || record.admitted_daa >= self.terms.expires_daa {
            return Err(invalid("PolicyExpired: no new autonomous obligation is authorized"));
        }
        if self.reservations.contains_key(&record.action)
            || record.sources.is_empty()
            || record.sources.len() > 64
            || record.sources.iter().enumerate().any(|(i, point)| {
                record.sources[..i].contains(point)
                    || (if record.source_class == SourceClass::EarnedServiceIncome {
                        !self.income.owns(*point, record.input_sompi, record.sources.len())
                    } else {
                        !self.terms.authorized_sources.contains(point) && !self.change.contains(*point)
                    })
                    || self.reservations.values().any(|old| old.sources.contains(point))
            })
        {
            return Err(invalid("autonomous source is duplicated, already reserved or outside signed authority"));
        }
        if self.reservations.len() >= self.terms.maximum_actions as usize
            || record.fee_sompi == 0
            || record.fee_sompi > self.terms.maximum_fee_per_action_sompi
            || record.input_sompi <= record.fee_sompi
            || record.signed_bytes == 0
            || self.reserved_fees.checked_add(record.fee_sompi).is_none_or(|n| n > self.terms.maximum_total_fees_sompi)
            || self.reserved_input.checked_add(record.input_sompi).is_none_or(|n| n > self.terms.maximum_reserved_input_sompi)
            || self.signed_bytes.checked_add(record.signed_bytes).is_none_or(|n| n > self.terms.maximum_signed_bytes)
        {
            return Err(invalid("FundingAuthorityExhausted: autonomous policy finite budget is exhausted"));
        }
        Ok(())
    }

    fn add(&mut self, record: Reservation) -> io::Result<()> {
        self.reserved_fees = self.reserved_fees.checked_add(record.fee_sompi).ok_or_else(|| invalid("fee budget overflow"))?;
        self.reserved_input = self.reserved_input.checked_add(record.input_sompi).ok_or_else(|| invalid("input budget overflow"))?;
        self.signed_bytes =
            self.signed_bytes.checked_add(record.signed_bytes).ok_or_else(|| invalid("signed byte budget overflow"))?;
        self.reservations.insert(record.action, record);
        Ok(())
    }

    /// Select an ordinary spend only from explicit signed sources, confirmed
    /// own change, or the separately authorized native earned-income book.
    pub(in crate::palw_tb1_holder) fn select_ordinary(
        &mut self,
        root: &Path,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        action: Hash64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<(TransactionOutpoint, kaspa_consensus_core::tx::UtxoEntry, SourceClass)>> {
        self.terms.check_params(&config.params)?;
        let prior = self.reservations.get(&action).cloned();
        if prior.as_ref().is_some_and(|r| {
            r.sources.len() != 1 || !matches!(r.source_class, SourceClass::SpendableNative | SourceClass::EarnedServiceIncome)
        }) {
            return Err(invalid("dynamic cycle action changes its original ordinary funding class"));
        }
        if (prior.is_none() || prior.as_ref().is_some_and(|r| r.source_class == SourceClass::EarnedServiceIncome))
            && self.permits_income()
        {
            if let Some(point) = self.select_income(root, native, config, tip, action, spent)? {
                if let Some(entry) = native.get_virtual_utxo_entry(point) {
                    return Ok(Some((point, entry, SourceClass::EarnedServiceIncome)));
                }
            }
            if prior.is_some() {
                return Ok(None);
            }
        }
        let points: Vec<_> = if let Some(prior) = prior {
            prior.sources
        } else {
            self.terms.authorized_sources.iter().copied().chain(self.change.points()).collect()
        };
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        for point in points {
            if spent(point)
                || locked.contains(&point)
                || self.reservations.values().any(|r| r.action != action && r.sources.contains(&point))
            {
                continue;
            }
            let Some(entry) = native.get_virtual_utxo_entry(point) else { continue };
            if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                != Some(self.terms.payer)
                || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
                || entry.is_coinbase
                    && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        native.get_virtual_daa_score(),
                        config.params.coinbase_spend_maturity(),
                        None,
                    )
            {
                continue;
            }
            self.authorize_change_sources(root, native, config, tip, epoch, &[(point, entry.clone())])?;
            return Ok(Some((point, entry, SourceClass::SpendableNative)));
        }
        Ok(None)
    }

    pub(in crate::palw_tb1_holder) fn permits_income(&self) -> bool {
        self.terms.service_income.is_some()
    }

    pub(in crate::palw_tb1_holder) fn check_configured(
        &self,
        params: &kaspa_consensus_core::config::params::Params,
    ) -> io::Result<()> {
        self.terms.check_params(params)
    }

    pub(in crate::palw_tb1_holder) fn reserve(&mut self, root: &Path, config: &Config, record: Reservation) -> io::Result<()> {
        self.terms.check_params(&config.params)?;
        if record.admitted_daa > self.terms.drain_until_daa {
            return Err(invalid("PolicyExpired: signed drain authority ended"));
        }
        if let Some(original) = self.reservations.get(&record.action) {
            // Current tip/import/clock may move. The original action, money,
            // contract bytes and source class may not change across a retry.
            if (
                original.binding,
                &original.sources,
                original.source_class,
                original.fee_sompi,
                original.input_sompi,
                original.signed_bytes,
            ) != (record.binding, &record.sources, record.source_class, record.fee_sompi, record.input_sompi, record.signed_bytes)
            {
                return Err(invalid("SigningStateUncertain: autonomous reservation changed"));
            }
            return Ok(());
        }
        self.check_new(&record)?;
        let bytes = borsh::to_vec(&record)?;
        if bytes.len() > MAX_RESERVATION_BYTES {
            return Err(invalid("autonomous reservation exceeds its storage budget"));
        }
        super::super::retain_once(root, &format!("autonomous-reservation-{}-{}", self.id, self.reservations.len()), &bytes)?;
        self.add(record)
    }
}

pub(in crate::palw_tb1_holder) fn reservation(
    action: Hash64,
    binding: &[u8],
    coins: &[(TransactionOutpoint, kaspa_consensus_core::tx::UtxoEntry)],
    source_class: SourceClass,
    prepared: &kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier,
    selected_tip: Hash64,
    import_epoch: u64,
    admitted_daa: u64,
) -> io::Result<Reservation> {
    let input = coins
        .iter()
        .try_fold(0u64, |sum, (_, entry)| sum.checked_add(entry.amount))
        .ok_or_else(|| invalid("autonomous source amount overflows"))?;
    let output = prepared
        .unsigned_transaction()
        .outputs
        .iter()
        .try_fold(0u64, |sum, output| sum.checked_add(output.value))
        .ok_or_else(|| invalid("autonomous output amount overflows"))?;
    let fee = input.checked_sub(output).ok_or_else(|| invalid("autonomous output exceeds its source"))?;
    let unsigned = borsh::to_vec(prepared.unsigned_transaction())?.len() as u64;
    let signatures = (coins.len() as u64).checked_mul(3 + 4628 + 3 + 2592).ok_or_else(|| invalid("signature bytes overflow"))?;
    Ok(Reservation {
        action,
        binding: digest(binding),
        sources: coins.iter().map(|(point, _)| *point).collect(),
        source_class,
        fee_sompi: fee,
        input_sompi: input,
        signed_bytes: unsigned.checked_add(signatures).ok_or_else(|| invalid("signed bytes overflow"))?,
        selected_tip,
        import_epoch,
        admitted_daa,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Config, ml_dsa_87::MLDSA87KeyPair, AutonomousOperationPolicyV1) {
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let key = ml_dsa_87::generate_key_pair([68; 32]);
        let payer = kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice());
        let terms = AutonomousOperationPolicyV1 {
            version: 1,
            network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                config.params.net.to_string().as_bytes(),
                Some(config.params.genesis.hash),
            ),
            genesis: config.params.genesis.hash,
            consensus_params: config.params.consensus_params_id(),
            consensus_schedule: config.params.consensus_schedule_id(),
            gc2_profile: None,
            fast_final_profile: None,
            payer,
            change_recipient: payer,
            fee_plan: Hash64::from_u64_word(2),
            not_before_daa: 10,
            expires_daa: 20,
            drain_until_daa: 30,
            maximum_actions: 3,
            maximum_fee_per_action_sompi: 100,
            maximum_total_fees_sompi: 150,
            maximum_reserved_input_sompi: 5000,
            maximum_signed_bytes: 500,
            maximum_retry_bytes: 2500,
            authorized_sources: vec![point(1), point(2), point(3)],
            service_income: None,
            confirmed_change: None,
        };
        (config, key, terms)
    }

    fn point(n: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(n), 0)
    }
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
    fn save(root: &Path, key: &ml_dsa_87::MLDSA87KeyPair, terms: &AutonomousOperationPolicyV1) {
        let signature = ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(terms).unwrap(), DOMAIN, [0; 32]).unwrap();
        std::fs::write(
            root.join("autonomous-operation-policy-v1.json"),
            serde_json::to_vec(&serde_json::json!({
                "terms": terms, "verification_key_hex": hex(key.verification_key.as_slice()), "signature_hex": hex(signature.as_ref())
            }))
            .unwrap(),
        )
        .unwrap();
    }
    fn record(n: u64) -> Reservation {
        Reservation {
            action: Hash64::from_u64_word(n),
            binding: Hash64::from_u64_word(7),
            sources: vec![point(n)],
            source_class: SourceClass::SpendableNative,
            fee_sompi: 100,
            input_sompi: 1000,
            signed_bytes: 100,
            selected_tip: Hash64::from_u64_word(8),
            import_epoch: 1,
            admitted_daa: 10,
        }
    }

    #[test]
    fn policy_signature_binds_genesis_plan_owner_and_finite_limits() {
        let root = tempfile::tempdir().unwrap();
        let (_, key, terms) = fixture();
        save(root.path(), &key, &terms);
        assert!(Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().is_some());
        assert!(Policy::open(root.path(), terms.genesis, Hash64::default(), &key.verification_key).is_err());
        let path = root.path().join("autonomous-operation-policy-v1.json");
        let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        value["terms"]["maximum_total_fees_sompi"] = serde_json::json!(200);
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).is_err());
        let mut invalid_terms = terms;
        invalid_terms.drain_until_daa = u64::MAX;
        assert!(invalid_terms.validate().is_err());
        invalid_terms.drain_until_daa = 30;
        invalid_terms.change_recipient = Hash64::default();
        assert!(invalid_terms.validate().is_err());
    }

    #[test]
    fn restart_keeps_budget_and_expiry_only_drains_original_actions() {
        let root = tempfile::tempdir().unwrap();
        let (config, key, terms) = fixture();
        save(root.path(), &key, &terms);
        let mut policy = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        policy.reserve(root.path(), &config, record(1)).unwrap();
        drop(policy);
        let mut restored = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        assert_eq!(restored.reserved_fees, 100);
        let mut drain = record(1);
        drain.admitted_daa = 25;
        drain.import_epoch = 2;
        drain.selected_tip = Hash64::from_u64_word(9);
        restored.reserve(root.path(), &config, drain.clone()).unwrap();
        let mut late_new = record(2);
        late_new.admitted_daa = 25;
        assert!(restored.reserve(root.path(), &config, late_new).is_err());
        drain.admitted_daa = 31;
        assert!(restored.reserve(root.path(), &config, drain).is_err());
        assert!(restored.reserve(root.path(), &config, record(2)).is_err());
    }

    #[test]
    fn no_reclassification_double_reservation_or_authority_extension() {
        let root = tempfile::tempdir().unwrap();
        let (config, key, terms) = fixture();
        save(root.path(), &key, &terms);
        let mut policy = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        policy.reserve(root.path(), &config, record(1)).unwrap();
        let mut changed = record(1);
        changed.source_class = SourceClass::NativeGc2Reservation;
        assert!(policy.reserve(root.path(), &config, changed).is_err());
        let mut duplicate = record(2);
        duplicate.sources = vec![point(1)];
        assert!(policy.reserve(root.path(), &config, duplicate).is_err());
        let mut outside = record(2);
        outside.sources = vec![point(20)];
        assert!(policy.reserve(root.path(), &config, outside).is_err());
        let mut changed = record(1);
        changed.binding = Hash64::from_u64_word(500);
        assert!(policy.reserve(root.path(), &config, changed).is_err());
        assert_eq!(policy.reservations.len(), 1);
    }

    #[test]
    fn confirmed_change_survives_restart_but_is_never_earned_income_or_unconfirmed_money() {
        use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};
        let root = tempfile::tempdir().unwrap();
        let (config, key, mut terms) = fixture();
        terms.maximum_fee_per_action_sompi = 1_000_000;
        terms.maximum_total_fees_sompi = 3_000_000;
        terms.maximum_reserved_input_sompi = 30_000_000;
        terms.maximum_signed_bytes = 100_000;
        terms.maximum_retry_bytes = 500_000;
        terms.confirmed_change =
            Some(ConfirmedChangeAuthorityV1 { maximum_depth: 2, maximum_outputs: 2, maximum_total_sompi: 20_000_000 });
        save(root.path(), &key, &terms);
        let mut policy = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let entry =
            UtxoEntry::new(10_000_000, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes()), 1, false);
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            &config,
            &key.verification_key,
            point(1),
            &entry,
            b"change-fixture".to_vec(),
            1_000_000,
        )
        .unwrap();
        let action = Hash64::from_u64_word(77);
        let row = reservation(
            action,
            b"first",
            &[(point(1), entry)],
            SourceClass::SpendableNative,
            &prepared,
            Hash64::from_u64_word(88),
            0,
            10,
        )
        .unwrap();
        policy.reserve(root.path(), &config, row).unwrap();
        let tx = super::super::action_journal::sign_once(
            root.path(),
            action,
            b"first",
            "change-test.borsh",
            false,
            &prepared,
            &key,
            || Ok(()),
        )
        .unwrap();
        // Simulate restart after durable Signed bytes but before the candidate index.
        drop(policy);
        let restored = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let change = TransactionOutpoint::new(tx.id(), 0);
        assert!(restored.change.contains(change));
        assert!(!restored.income.owns(change, tx.outputs[0].value, 1));
        let mut next = record(2);
        next.sources = vec![change];
        next.input_sompi = tx.outputs[0].value;
        assert!(restored.check_new(&next).is_ok());
        next.source_class = SourceClass::EarnedServiceIncome;
        assert!(restored.check_new(&next).is_err());
        struct Missing;
        impl ConsensusApi for Missing {
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(88)
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn pruning_import_status(
                &self,
            ) -> kaspa_consensus_core::errors::pruning::PruningImportResult<(
                kaspa_consensus_core::pruning::PruningImportSessionStateV1,
                bool,
            )> {
                Ok((Default::default(), true))
            }
            fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<UtxoEntry> {
                None
            }
        }
        let coin = UtxoEntry::new(tx.outputs[0].value, tx.outputs[0].script_public_key.clone(), 11, false);
        assert_eq!(
            restored
                .authorize_change_sources(root.path(), &Missing, &config, Hash64::from_u64_word(88), 0, &[(change, coin)])
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        let mut stolen = tx.clone();
        stolen.outputs[0].value -= 1;
        stolen.finalize();
        let mut restored = restored;
        assert!(restored.note_signed_change(root.path(), action, &stolen).is_err());
    }
}
