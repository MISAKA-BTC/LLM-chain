//! Finite, signed local authority for the existing native holder publication
//! path. It never grants consensus eligibility or makes locked money spendable.
#[path = "change.rs"]
mod change;
mod continuation;
mod group;
#[path = "income.rs"]
mod income;
#[path = "reservation_limits.rs"]
mod reservation_limits;
use super::{bounded_packet, invalid};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{Hash64, config::Config, tx::TransactionOutpoint};
use kaspa_hashes::Hash;
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::resident_authority::g14_transition;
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

pub(in crate::palw_tb1_holder) use misaka_palw_remote::tb1_exposure::resident_authority::legacy::{
    AutonomousOperationPolicyV1, ConfirmedChangeAuthorityV1, ServiceIncomeAuthorityV1,
    SignedAutonomousOperationPolicyV1 as SignedPolicy,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_tb1_holder) enum SourceClass {
    SpendableNative,
    NativeGc2Reservation,
    NativeSupplierReservation,
    EarnedServiceIncome,
    /// Actual v2 Job fee lock plus an explicit new resident-group fee-plan token.
    NativeOriginalReservation,
    /// Bound by the selected ROLE fee grant and the local named source policy.
    NativeTb1Reservation,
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

pub(in crate::palw_tb1_holder) struct Policy {
    transition: Option<g14_transition::Verified>,
    continuation: Option<continuation::Grant>,
    terms: AutonomousOperationPolicyV1,
    id: Hash64,
    reservations: BTreeMap<Hash64, Reservation>,
    reserved_fees: u64,
    reserved_input: u64,
    signed_bytes: u64,
    income: income::Book,
    change: change::Book,
}

/// Limits for a fresh ordinary input only. A bound retry must reopen its
/// original source and let the intent and signed-byte checks decide.
#[derive(Clone, Copy)]
pub(super) struct PacketCost<'a> {
    pub payload: &'a [u8],
    pub fee_cap: u64,
    pub pending_input: u64,
    pub pending_storage: u64,
    /// Only for isolated-role-split-v4. True selects output zero's lineage.
    pub seat_source: Option<bool>,
}

impl<'a> PacketCost<'a> {
    pub(super) fn single(payload: &'a [u8], fee_cap: u64) -> Self {
        Self { payload, fee_cap, pending_input: 0, pending_storage: 0, seat_source: None }
    }

    fn affordable(
        self,
        config: &Config,
        point: TransactionOutpoint,
        entry: &kaspa_consensus_core::tx::UtxoEntry,
        input_room: u64,
    ) -> io::Result<bool> {
        if entry.amount > input_room {
            return Ok(false);
        }
        let Some(quote) =
            kaspa_pq_validator_core::palw_carrier::try_quote_holder_carrier(config, point, entry, self.payload, self.fee_cap)
                .map_err(io::Error::other)?
        else {
            return Ok(false);
        };
        let limit = config.params.max_block_mass;
        Ok(quote.compute_mass <= limit
            && quote.transient_mass <= limit
            && quote.storage_mass.checked_add(self.pending_storage).is_some_and(|total| total <= limit))
    }
}

impl Policy {
    pub(super) fn t12_standby_sources(&self) -> io::Result<HashSet<TransactionOutpoint>> {
        if self.terms.service_income.is_some() || self.continuation.is_some() || self.terms.authorized_sources.is_empty() {
            return Err(invalid("standby requires a finite dedicated source set"));
        }
        let mut inputs: HashSet<_> = self.terms.authorized_sources.iter().copied().collect();
        inputs.extend(self.change.points());
        inputs.extend(self.reservations.values().flat_map(|row| row.sources.iter().copied()));
        Ok(inputs)
    }

    pub(in crate::palw_tb1_holder) fn open(
        root: &Path,
        genesis: Hash64,
        fee_plan: Hash64,
        payer: &ml_dsa_87::MLDSA87VerificationKey,
    ) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&root.join("autonomous-operation-policy-v1.json"), MAX_POLICY_BYTES)? else {
            continuation::Grant::check_absent(root)?;
            return Ok(None);
        };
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
        if root.join(g14_transition::FILE).try_exists()? {
            let retained = bounded_packet(&root.join(format!("autonomous-policy-{id}")), MAX_POLICY_BYTES)?;
            if retained.as_deref() != Some([body.as_slice(), signature.as_ref()].concat().as_slice()) {
                return Err(invalid("missing original fee authorization for G14 transition"));
            }
        }
        // Canonical body and signature are retained independently of the input filename.
        super::super::retain_once(root, &format!("autonomous-policy-{id}"), &[body.as_slice(), signature.as_ref()].concat())?;
        let mut policy = Self {
            transition: None,
            continuation: continuation::Grant::open(root, id, &signed.terms, &raw, payer)?,
            terms: signed.terms,
            id,
            reservations: BTreeMap::new(),
            reserved_fees: 0,
            reserved_input: 0,
            signed_bytes: 0,
            income: Default::default(),
            change: Default::default(),
        };
        if policy.continuation.is_some() && (!policy.has_split_sources() || policy.terms.authorized_sources.len() < 3) {
            return Err(invalid("TB1 continuation requires separate seat, shared and successor sources"));
        }
        policy.restore_income(root)?;
        policy.restore_changes(root)?;
        policy.restore_reservations(root)?;
        policy.check_pending_pin(root)?;
        policy.validate_changes(root)?;
        policy.reconcile_changes(root)?;
        Ok(Some(policy))
    }

    fn restore_reservations(&mut self, root: &Path) -> io::Result<()> {
        for index in 0..self.terms.maximum_actions as usize {
            let name = format!("autonomous-reservation-{}-{index}", self.id);
            let Some(bytes) = bounded_packet(&root.join(name), MAX_RESERVATION_BYTES)? else { continue };
            // A multi-action file consumes several logical indices. Any file
            // inside its span, or beyond a missing prefix, is inconsistent.
            if index != self.reservations.len() {
                return Err(invalid("SigningStateUncertain: autonomy reservation journal has a gap or overlap"));
            }
            let records = group::decode(self.id, index, &bytes)?;
            if records.len() > 1 && self.continuation.is_some() {
                return Err(invalid("resident group cannot reuse single-action continuation authority"));
            }
            for record in records {
                if let Some(grant) = &self.continuation {
                    grant.restore(index, &record)?;
                }
                self.check_new(&record)?;
                self.add(record)?;
            }
        }
        Ok(())
    }

    pub(super) fn reserve_resident_group(&mut self, root: &Path, config: &Config, records: Vec<Reservation>) -> io::Result<()> {
        self.check_configured(&config.params)?;
        if self.continuation.is_some() || !(3..=4).contains(&records.len()) {
            return Err(invalid("resident group lacks independent fee authority"));
        }
        self.reserve_group(root, config, records)
    }

    pub(super) fn check_booking_group(&self, config: &Config, records: &[Reservation]) -> io::Result<()> {
        self.check_configured(&config.params)?;
        if self.continuation.is_some()
            || !(2..=group::MAX_BOOKING).contains(&records.len())
            || records[0].source_class != SourceClass::SpendableNative
            || records[1..].iter().any(|r| r.source_class != SourceClass::NativeTb1Reservation)
        {
            return Err(invalid("invalid TB1 booking funding authority"));
        }
        let retained = records.iter().filter(|r| self.has_reservation(r.action)).count();
        if retained != 0 && retained != records.len() {
            return Err(invalid("partial TB1 fee commitment cannot fund a new booking"));
        }
        self.preflight_members(records)
    }

    pub(super) fn reserve_booking_group(&mut self, root: &Path, config: &Config, records: Vec<Reservation>) -> io::Result<()> {
        self.check_booking_group(config, &records)?;
        self.reserve_group(root, config, records)
    }

    fn reserve_group(&mut self, root: &Path, config: &Config, records: Vec<Reservation>) -> io::Result<()> {
        self.preflight_members(&records)?;
        let mut fresh: Vec<_> = records.into_iter().filter(|r| !self.has_reservation(r.action)).collect();
        match fresh.len() {
            0 => return Ok(()),
            1 => return self.reserve(root, config, fresh.remove(0)),
            _ => {}
        }
        let index = self.reservations.len();
        let bytes = group::encode(self.id, index, &fresh)?;
        if bytes.len() > MAX_RESERVATION_BYTES {
            return Err(invalid("resident group exceeds journal limit"));
        }
        super::super::retain_once(root, &format!("autonomous-reservation-{}-{index}", self.id), &bytes)?;
        for record in fresh {
            self.add(record)?;
        }
        Ok(())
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
        if record.fee_sompi == 0
            || record.fee_sompi > self.terms.maximum_fee_per_action_sompi
            || record.input_sompi <= record.fee_sompi
            || record.signed_bytes == 0
        {
            return Err(invalid("FundingAuthorityExhausted: autonomous policy finite budget is exhausted"));
        }
        self.check_budget(std::iter::once(record))
    }

    fn check_budget<'a>(&self, fresh: impl Iterator<Item = &'a Reservation>) -> io::Result<()> {
        let mut count = self.reservations.len();
        let mut fees = self.reserved_fees;
        let mut input = self.reserved_input;
        let mut bytes = self.signed_bytes;
        let exhausted = || invalid("FundingAuthorityExhausted: autonomous policy finite budget is exhausted");
        for record in fresh {
            count = count.checked_add(1).filter(|n| *n <= self.terms.maximum_actions as usize).ok_or_else(exhausted)?;
            fees = fees.checked_add(record.fee_sompi).filter(|n| *n <= self.terms.maximum_total_fees_sompi).ok_or_else(exhausted)?;
            input = input
                .checked_add(record.input_sompi)
                .filter(|n| *n <= self.terms.maximum_reserved_input_sompi)
                .ok_or_else(exhausted)?;
            bytes = bytes.checked_add(record.signed_bytes).filter(|n| *n <= self.terms.maximum_signed_bytes).ok_or_else(exhausted)?;
        }
        Ok(())
    }

    /// Check the exact fixed-width carrier costs before an owner signs its duty packet.
    /// The reservation made with the real payload still binds all signed bytes.
    pub(super) fn check_unsigned_cost(&self, record: &Reservation) -> io::Result<()> {
        if let Some(prior) = self.reservations.get(&record.action) {
            if record.admitted_daa > self.terms.drain_until_daa
                || record.sources != prior.sources
                || record.source_class != prior.source_class
                || record.input_sompi != prior.input_sompi
                || record.fee_sompi != prior.fee_sompi
                || record.signed_bytes != prior.signed_bytes
            {
                return Err(invalid("stored duty carrier costs differ or its drain expired"));
            }
            return Ok(());
        }
        self.check_new(record)
    }

    /// A completed group must already have a reservation for each exact action.
    /// Legacy members retain their original binding only if its digest matches.
    pub(super) fn resident_binding(
        &self,
        action: Hash64,
        mut binding: Vec<u8>,
        deadline: Option<u64>,
        restored: bool,
    ) -> io::Result<Vec<u8>> {
        let old = self.reservations.get(&action);
        if restored && old.is_none() {
            return Err(invalid("SigningStateUncertain: saved group lost its original fee reservation"));
        }
        if let Some(deadline) = deadline {
            if !old.is_some_and(|record| record.binding == digest(&binding)) {
                binding.extend_from_slice(b"MISAKA/resident-final-deadline/v1");
                binding.extend_from_slice(&deadline.to_le_bytes());
            }
        }
        if old.is_some_and(|record| record.binding != digest(&binding)) {
            return Err(invalid("SigningStateUncertain: resident source, deadline or contract changed"));
        }
        Ok(binding)
    }

    pub(super) fn has_split_sources(&self) -> bool {
        let roots = &self.terms.authorized_sources;
        (2..=64).contains(&roots.len())
            && self.terms.confirmed_change.is_some()
            && self.terms.service_income.is_none()
            && self.terms.gc2_profile.is_none()
            && self.terms.fast_final_profile.is_none()
            && roots[0].transaction_id != Hash64::default()
            && roots.iter().enumerate().all(|(i, p)| p.transaction_id == roots[0].transaction_id && p.index == i as u32)
    }

    pub(super) fn independent_of(&self, points: &HashSet<TransactionOutpoint>) -> bool {
        self.terms.authorized_sources.iter().all(|point| !points.contains(point))
            && points.iter().all(|point| !self.change.contains(*point))
            && self.reservations.values().all(|r| r.sources.iter().all(|point| !points.contains(point)))
    }

    pub(super) fn sponsor_id(&self) -> Hash64 {
        self.id
    }

    pub(super) fn has_only_sources(&self, expected: &HashSet<TransactionOutpoint>) -> bool {
        self.terms.service_income.is_none()
            && self.terms.confirmed_change.is_none()
            && self.terms.authorized_sources.len() == expected.len()
            && self.terms.authorized_sources.iter().all(|point| expected.contains(point))
    }

    fn add(&mut self, record: Reservation) -> io::Result<()> {
        self.reserved_fees = self.reserved_fees.checked_add(record.fee_sompi).ok_or_else(|| invalid("fee budget overflow"))?;
        self.reserved_input = self.reserved_input.checked_add(record.input_sompi).ok_or_else(|| invalid("input budget overflow"))?;
        self.signed_bytes =
            self.signed_bytes.checked_add(record.signed_bytes).ok_or_else(|| invalid("signed byte budget overflow"))?;
        if let Some(grant) = &mut self.continuation {
            grant.remember(record.action, self.reservations.len());
        }
        self.reservations.insert(record.action, record);
        Ok(())
    }

    pub(super) fn admission_window(&self) -> std::ops::Range<u64> {
        self.terms.not_before_daa..self.terms.expires_daa
    }

    pub(super) fn has_reservation(&self, action: Hash64) -> bool {
        self.reservations.contains_key(&action)
    }

    /// Select an ordinary spend only from explicit signed sources, confirmed
    /// own change, or the separately authorized native earned-income book.
    pub(super) fn select_ordinary(
        &mut self,
        root: &Path,
        native: &dyn kaspa_consensus_core::api::ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        action: Hash64,
        mut cost: PacketCost<'_>,
        spent: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<(TransactionOutpoint, kaspa_consensus_core::tx::UtxoEntry, SourceClass)>> {
        self.check_configured(&config.params)?;
        if self.has_continuation() {
            self.check_continuation_action(action, native.get_virtual_daa_score())?;
        }
        if cost.seat_source.is_some() && !self.has_split_sources() {
            return Err(invalid("missing split ROLE source authority"));
        }
        let prior = self.reservations.get(&action).cloned();
        let fresh = prior.is_none();
        let room = self.terms.maximum_reserved_input_sompi.saturating_sub(self.reserved_input).saturating_sub(cost.pending_input);
        cost.fee_cap = cost.fee_cap.min(self.terms.maximum_fee_per_action_sompi);
        if prior.as_ref().is_some_and(|r| {
            r.sources.len() != 1 || !matches!(r.source_class, SourceClass::SpendableNative | SourceClass::EarnedServiceIncome)
        }) {
            return Err(invalid("dynamic cycle action changes its original ordinary funding class"));
        }
        if (prior.is_none() || prior.as_ref().is_some_and(|r| r.source_class == SourceClass::EarnedServiceIncome))
            && self.permits_income()
        {
            let fits = |point| {
                let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(false) };
                cost.affordable(config, point, &entry, room)
            };
            if let Some(point) = self.select_income_matching(root, native, config, tip, action, spent, fits)? {
                let entry = native.get_virtual_utxo_entry(point).ok_or(io::ErrorKind::WouldBlock)?;
                if !self.income.owns(point, entry.amount, 1) {
                    return Err(invalid("earned source differs from its retained receipt"));
                }
                return Ok(Some((point, entry, SourceClass::EarnedServiceIncome)));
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
            if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) != Some(self.terms.payer)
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
            if let Some(individual) = cost.seat_source
                && self.from_seat_source(point)? != individual
            {
                continue;
            }
            if fresh && !cost.affordable(config, point, &entry, room)? {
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

    pub(super) fn bind_transition(
        &mut self,
        root: &Path,
        params: &kaspa_consensus_core::config::params::Params,
        scope: g14_transition::Verified,
        duty: Hash64,
    ) -> io::Result<()> {
        if self.transition.is_some() || self.continuation.is_some() || !scope.permits(params, duty, self.id) {
            return Err(invalid("changed G14 duty or payer scope"));
        }
        let mut prior = params.clone();
        prior.palw_t12_g14_roles = None;
        self.terms.check_params(&prior)?;
        let floor = scope.checkpoint();
        if self.reservations.len() < floor.actions as usize {
            return Err(invalid("lost prior fee reservations during G14 transition"));
        }
        let mut entries = Vec::new();
        let mut i = 0;
        while i < floor.actions {
            let name = format!("autonomous-reservation-{}-{i}", self.id);
            let bytes =
                bounded_packet(&root.join(name), MAX_RESERVATION_BYTES)?.ok_or_else(|| invalid("missing G14 reservation prefix"))?;
            let records = group::decode(self.id, i as usize, &bytes)?;
            if records.is_empty() {
                return Err(invalid("empty G14 reservation group"));
            }
            entries.push((i, digest(&bytes)));
            i = i.checked_add(records.len() as u32).ok_or_else(|| invalid("G14 reservation index overflow"))?;
        }
        if i != floor.actions || g14_transition::Checkpoint::digest(&entries)? != floor.prefix {
            return Err(invalid("G14 transition reservation prefix changed"));
        }
        self.transition = Some(scope);
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn check_configured(
        &self,
        params: &kaspa_consensus_core::config::params::Params,
    ) -> io::Result<()> {
        match self.transition {
            Some(scope) if scope.permits(params, scope.duty(), self.id) => Ok(()),
            Some(_) => Err(invalid("G14 transition no longer matches the live profile")),
            None => self.terms.check_params(params),
        }
    }

    fn check_reservation(&self, record: &Reservation) -> io::Result<()> {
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
        self.check_new(record)
    }

    /// Validate the entire Final before writing its first journal entry.
    /// Existing actions must match exactly and are already in the policy totals.
    pub(super) fn preflight_final(&self, config: &Config, records: &[Reservation]) -> io::Result<()> {
        self.check_configured(&config.params)?;
        if records.len() != 3 {
            return Err(invalid("resident Final requires three funded carriers"));
        }
        self.preflight_members(records)
    }

    pub(super) fn preflight_original(&self, config: &Config, records: &[Reservation]) -> io::Result<()> {
        self.check_configured(&config.params)?;
        if records.len() != 4
            || records[0].source_class != SourceClass::NativeOriginalReservation
            || records[1..].iter().any(|r| r.source_class == SourceClass::NativeOriginalReservation)
        {
            return Err(invalid("Original requires its own locked fee and three independent carriers"));
        }
        self.preflight_members(records)
    }

    fn preflight_members(&self, records: &[Reservation]) -> io::Result<()> {
        let mut actions = HashSet::new();
        let mut sources = HashSet::new();
        for record in records {
            if !actions.insert(record.action) || record.sources.len() != 1 || !sources.insert(record.sources[0]) {
                return Err(invalid("resident group requires distinct actions and fee inputs"));
            }
            self.check_reservation(record)?;
            if borsh::object_length(record)? > MAX_RESERVATION_BYTES {
                return Err(invalid("autonomous reservation exceeds its storage budget"));
            }
        }
        self.check_budget(records.iter().filter(|r| !self.reservations.contains_key(&r.action)))
    }

    pub(in crate::palw_tb1_holder) fn reserve(&mut self, root: &Path, config: &Config, record: Reservation) -> io::Result<()> {
        self.check_configured(&config.params)?;
        self.check_continuation_action(record.action, record.admitted_daa)?;
        self.check_reservation(&record)?;
        if let Some(grant) = &self.continuation {
            if let Some(original) = self.reservations.get(&record.action) {
                grant.recheck(original)?;
            } else {
                grant.check_source(self.reservations.len(), &record)?;
            }
            grant.retain(record.action)?;
        }
        if self.reservations.contains_key(&record.action) {
            return Ok(());
        }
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
    priced_reservation(action, binding, coins, source_class, fee, input, unsigned, selected_tip, import_epoch, admitted_daa)
}

pub(super) fn priced_reservation(
    action: Hash64,
    binding: &[u8],
    coins: &[(TransactionOutpoint, kaspa_consensus_core::tx::UtxoEntry)],
    source_class: SourceClass,
    fee: u64,
    input: u64,
    unsigned: u64,
    selected_tip: Hash64,
    import_epoch: u64,
    admitted_daa: u64,
) -> io::Result<Reservation> {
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
    mod g14;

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

    #[cfg(feature = "private-integration-config")]
    #[test]
    fn continuation_is_scoped_latches_revocation_and_never_refills_a_parent() {
        use misaka_palw_remote::tb1_exposure::resident_authority::legacy::continuation::{
            ContinuationTermsV1, DOMAIN as SCOPE_DOMAIN, FILE,
        };
        let (_, key, mut parent) = fixture();
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        parent.genesis = Hash64::from_u64_word(23);
        parent.authorized_sources = (0..4).map(|i| TransactionOutpoint::new(point(1).transaction_id, i)).collect();
        parent.confirmed_change = Some(ConfirmedChangeAuthorityV1 { maximum_depth: 2, maximum_outputs: 2, maximum_total_sompi: 2000 });
        save(path, &key, &parent);
        let worker = Hash64::from_u64_word(76);
        let scope = ContinuationTermsV1 {
            version: 1,
            genesis: parent.genesis,
            payer: parent.payer,
            operation_policy: digest(&[DOMAIN, borsh::to_vec(&parent).unwrap().as_slice()].concat()),
            duty_policy: worker,
            not_before_daa: 10,
            expires_daa: 18,
            maximum_pending_actions: 3,
            maximum_pending_input_sompi: 4000,
            protected_input_sompi: 1000,
        };
        let install = |terms: &ContinuationTermsV1| {
            let signature = ml_dsa_87::sign(&key.signing_key, &borsh::to_vec(terms).unwrap(), SCOPE_DOMAIN, [0; 32]).unwrap();
            std::fs::write(path.join(FILE), serde_json::to_vec(&serde_json::json!({
                "terms": terms, "verification_key_hex": hex(key.verification_key.as_slice()), "signature_hex": hex(signature.as_ref())
            })).unwrap()).unwrap();
        };
        let load = || Policy::open(path, parent.genesis, parent.fee_plan, &key.verification_key);
        for wrong in [
            ContinuationTermsV1 { expires_daa: 21, ..scope.clone() },
            ContinuationTermsV1 { maximum_pending_actions: 4, ..scope.clone() },
            ContinuationTermsV1 { operation_policy: worker, ..scope.clone() },
        ] {
            install(&wrong);
            assert!(load().is_err());
        }
        install(&scope);
        let mut policy = load().unwrap().unwrap();
        let row = record(1);
        assert!(policy.bind_continuation(parent.payer, worker, row.action, 10).is_err());
        policy.bind_continuation(worker, worker, row.action, 10).unwrap();
        policy.check_continuation_action(row.action, 10).unwrap();
        assert!(policy.check_continuation_action(record(2).action, 10).is_err());
        // An oversized first root must not starve the other seat input.
        use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};
        struct SeatLedger(Hash64);
        impl ConsensusApi for SeatLedger {
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(88)
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn pruning_import_status(
                &self,
            ) -> Result<
                (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                kaspa_consensus_core::errors::pruning::PruningImportError,
            > {
                Ok((Default::default(), true))
            }
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&self.0.as_bytes());
                Some(UtxoEntry::new(if point.index == 0 { 3001 } else { 3000 }, script, 1, false))
            }
        }
        let lane = super::super::role::FeeUse::Seat;
        let available = policy.available_role_sources(path, &SeatLedger(parent.payer), row.action, lane).unwrap();
        assert_eq!(available, Some(HashSet::from([parent.authorized_sources[1]])));
        let source = path.join(format!("tb1-source-v1-{}-0", policy.id));
        let pinned = borsh::to_vec(&(row.action, row.sources[0], row.input_sompi)).unwrap();
        let grant = policy.continuation.as_ref().unwrap();
        assert!(grant.check_source(0, &row).is_err());
        std::fs::write(&source, &pinned).unwrap();
        grant.check_source(0, &row).unwrap();
        grant.retain(row.action).unwrap();
        // Interrupted after owner signature and child mandate. Keep only this
        // original action eligible. Do not charge it before the reservation.
        let interrupted = load().unwrap().unwrap();
        assert_eq!(interrupted.reserved_fees, 0);
        assert!(interrupted.available_role_sources(path, &SeatLedger(parent.payer), row.action, lane).is_err());
        assert_eq!(interrupted.role_sources(path, row.action, lane).unwrap(), Some(HashSet::from([row.sources[0]])));
        assert!(interrupted.role_sources(path, record(2).action, lane).is_err());
        // A payer intent here means a formerly committed reservation went
        // missing. Never treat the tail as a fresh source after restart.
        let orphan = path.join(format!("funded-action-{}.intent", row.action));
        std::fs::write(&orphan, row.binding.as_byte_slice()).unwrap();
        assert!(load().is_err());
        std::fs::remove_file(orphan).unwrap();
        policy.bind_continuation(worker, parent.payer, row.action, 10).unwrap();
        assert!(policy.continuation.as_ref().unwrap().retain(row.action).is_err());
        policy.check_new(&row).unwrap();
        super::super::super::retain_once(path, &format!("autonomous-reservation-{}-0", policy.id), &borsh::to_vec(&row).unwrap())
            .unwrap();
        let mut restored = load().unwrap().unwrap();
        assert_eq!(restored.reserved_fees, 100);
        for wrong in [
            (worker, row.sources[0], row.input_sompi),
            (row.action, parent.authorized_sources[1], row.input_sompi),
            (row.action, row.sources[0], row.input_sompi + 1),
        ] {
            std::fs::write(&source, borsh::to_vec(&wrong).unwrap()).unwrap();
            assert!(load().is_err());
            assert!(restored.role_sources(path, row.action, lane).is_err());
        }
        std::fs::remove_file(&source).unwrap();
        assert!(load().is_err());
        std::fs::write(&source, &pinned).unwrap();
        assert_eq!(load().unwrap().unwrap().reserved_fees, 100);
        let mut next = record(2);
        next.sources = vec![parent.authorized_sources[1]];
        restored.bind_continuation(worker, parent.payer, next.action, 12).unwrap();
        assert!(restored.check_new(&next).is_err());
        assert!(restored.check_continuation_send(18).is_err());
        restored.check_continuation_send(17).unwrap();
        let stop = path.join("tb1-continuation-stop-v1");
        std::fs::write(&stop, b"stop").unwrap();
        let standby = load().unwrap().unwrap();
        std::fs::remove_file(stop).unwrap();
        assert!(standby.check_continuation_send(17).is_err());
        assert!(restored.check_continuation_send(17).is_err());
        assert!(load().unwrap().unwrap().check_continuation_send(17).is_err());
        std::fs::remove_file(path.join(FILE)).unwrap();
        assert!(load().is_err());
    }

    #[test]
    fn v7_mixed_generation_reserve_sign_and_send_preserves_both_authorities_on_restart() {
        use super::super::{Fees, Plan, action_journal, check_role_source, uses_original_source};
        use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};
        use std::os::unix::fs::PermissionsExt;
        struct Ledger {
            coins: Vec<TransactionOutpoint>,
            entry: UtxoEntry,
            locked: Vec<TransactionOutpoint>,
        }
        impl ConsensusApi for Ledger {
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                self.coins.contains(&point).then(|| self.entry.clone())
            }
            fn palw_locked_bond_outpoints_checked_v3(
                &self,
            ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
                Ok(self.locked.clone())
            }
        }
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let (config, key, mut terms) = fixture();
        let id = Hash64::from_u64_word;
        let (worker, initial, authority) = (id(51), id(52), id(53));
        let genesis = terms.genesis;
        let original = point(1);
        let successor = point(2);
        let row = |id, name: &str, outpoint: String| serde_json::json!({"assignment":id,"packet":name,"outpoint":outpoint});
        let named = |p: TransactionOutpoint| format!("{}:{}", p.transaction_id, p.index);
        let base = serde_json::json!({"genesis":genesis, "maximum_fee_sompi":1_000_000,
            "entries":[row(initial, "epoch-start.packet", named(original))]});
        let mut next = base.clone();
        let rows = next["entries"].as_array_mut().unwrap();
        rows.push(row(
            worker,
            misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::DUTY_KEY_FEE_TOKEN,
            "ordinary-policy".into(),
        ));
        rows.push(row(worker, "v7-role-fee-1-0.packet", named(successor)));
        let write =
            |name: &str, value: &serde_json::Value| std::fs::write(root.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        write("common-fees.json", &base);
        write("common-fees-next.json", &next);
        terms.fee_plan = plan_id(&borsh::to_vec(&serde_json::from_value::<Plan>(next.clone()).unwrap()).unwrap());
        terms.maximum_fee_per_action_sompi = 1_000_000;
        terms.maximum_total_fees_sompi = 1_000_000;
        terms.maximum_reserved_input_sompi = 10_000_000;
        terms.maximum_signed_bytes = 100_000;
        terms.maximum_retry_bytes = 500_000;
        terms.maximum_actions = 1;
        terms.authorized_sources = vec![successor];
        let seed = root.join("ready-fee.seed");
        std::fs::write(&seed, [68; 32]).unwrap();
        std::fs::set_permissions(seed, std::fs::Permissions::from_mode(0o600)).unwrap();
        save(root, &key, &terms);
        let successor_journal = tempfile::tempdir().unwrap();
        let only = successor_journal.path();
        let mut empty_base = base.clone();
        empty_base["entries"] = serde_json::json!([]);
        let mut dedicated = next.clone();
        dedicated["entries"].as_array_mut().unwrap().remove(0);
        for (name, value) in [("common-fees.json", &empty_base), ("common-fees-next.json", &dedicated)] {
            std::fs::write(only.join(name), serde_json::to_vec(value).unwrap()).unwrap();
        }
        assert!(Fees::open_in(root, only, genesis, false, None).is_err());
        let mut dedicated_terms = terms.clone();
        dedicated_terms.fee_plan = plan_id(&borsh::to_vec(&serde_json::from_value::<Plan>(dedicated).unwrap()).unwrap());
        save(only, &key, &dedicated_terms);
        let later = Fees::open_in(root, only, genesis, false, Some((worker, initial, authority))).unwrap().unwrap();
        assert!(later.original_v7_inputs.is_empty());
        assert_eq!(later.v7_role_sources[&(worker, 1)], std::collections::HashSet::from([successor]));

        let open = || Fees::open(root, genesis, false, Some((worker, initial, authority)));
        let entry =
            UtxoEntry::new(10_000_000, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes()), 1, false);
        let mut ledger = Ledger { coins: vec![original, successor], entry: entry.clone(), locked: vec![] };
        for (point, assignment, packet, action) in
            [(original, initial, "epoch-start.packet", id(60)), (successor, id(54), "joint-ready.packet", id(61))]
        {
            let mut fees = open().unwrap().unwrap();
            let named_fee = uses_original_source(&fees.original_v7_inputs, point, assignment, packet).unwrap();
            assert_eq!(named_fee, point == original);
            let pool = &fees.v7_role_sources[&(worker, 1)];
            assert_eq!(pool.contains(&point), !named_fee);
            assert!(uses_original_source(&fees.original_v7_inputs, original, id(99), packet).is_err());
            assert!(uses_original_source(&fees.original_v7_inputs, original, initial, "joint-ready.packet").is_err());
            assert!(check_role_source(&ledger, point, &entry, &|_| true).is_err());
            ledger.locked.push(point);
            assert!(check_role_source(&ledger, point, &entry, &|_| false).is_err());
            ledger.locked.clear();
            ledger.coins.retain(|p| *p != point);
            assert!(check_role_source(&ledger, point, &entry, &|_| false).is_err());
            ledger.coins.push(point);
            let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
                &config,
                &fees.payer.verification_key,
                point,
                &entry,
                packet.as_bytes().to_vec(),
                fees.cap,
            )
            .unwrap();
            let binding = borsh::to_vec(&(assignment, packet, point, prepared.unsigned_transaction())).unwrap();
            let record =
                reservation(action, &binding, &[(point, entry.clone())], SourceClass::SpendableNative, &prepared, id(70), 0, 10)
                    .unwrap();
            let policy = fees.policy.as_mut().unwrap();
            if named_fee {
                assert!(policy.reserve(root, &config, record).is_err());
            } else {
                policy.reserve(root, &config, record).unwrap();
            }
            let file = format!("mixed-fee-{action}.borsh");
            let sign = || {
                action_journal::sign_once(root, action, &binding, &file, false, &prepared, &fees.payer, || {
                    check_role_source(&ledger, point, &entry, &|_| false)
                })
                .unwrap()
            };
            let tx = sign();
            if !named_fee {
                policy.note_signed_change(root, action, &tx).unwrap();
            }
            assert_eq!(tx.inputs[0].previous_outpoint, point);
            assert_eq!(action_journal::reserve_send(root, &tx, 1000).unwrap(), action_journal::SendPermit::Ready);
            let recovered = sign();
            assert_eq!(borsh::to_vec(&recovered).unwrap(), borsh::to_vec(&tx).unwrap());
            assert_eq!(action_journal::reserve_send(root, &recovered, 1001).unwrap(), action_journal::SendPermit::Backoff);
        }
        assert_eq!(open().unwrap().unwrap().policy.unwrap().reservations.len(), 1);
        next["entries"][2]["outpoint"] = named(original).into();
        write("common-fees-next.json", &next);
        assert!(open().is_err());
    }

    #[test]
    fn ordinary_role_publication_reopens_only_its_original_fee_reservation() {
        use super::super::{Entry, Fees, Plan, action_id, role::Lane};
        use misaka_palw_remote::tb1_exposure::resident_authority::duty_keys::DUTY_KEY_FEE_TOKEN;
        use std::os::unix::fs::PermissionsExt;

        let (config, key, mut terms) = fixture();
        let (worker, assignment) = (Hash64::from_u64_word(51), Hash64::from_u64_word(52));
        let genesis = terms.genesis;
        let packet = "joint-ready.packet";
        let row = |packet: &str, n| Entry { assignment, packet: packet.into(), outpoint: format!("{}:0", point(n).transaction_id) };
        let plan = Plan {
            genesis,
            maximum_fee_sompi: 100,
            entries: vec![
                row(packet, 1),
                row("role-freeze.packet", 3),
                Entry { assignment: worker, packet: DUTY_KEY_FEE_TOKEN.into(), outpoint: "ordinary-policy".into() },
            ],
        };
        plan.validate().unwrap();
        terms.fee_plan = plan_id(&borsh::to_vec(&plan).unwrap());
        terms.maximum_total_fees_sompi = 300;
        let named = action_id(genesis, assignment, packet).unwrap();
        let resident = action_id(genesis, worker, &format!("role-{assignment}-{packet}")).unwrap();
        assert_ne!(named, resident);
        for (first, expected) in [(named, Lane::Named), (resident, Lane::Resident)] {
            let root = tempfile::tempdir().unwrap();
            let root = root.path();
            std::fs::write(root.join("common-fees.json"), serde_json::to_vec(&plan).unwrap()).unwrap();
            let seed = root.join("ready-fee.seed");
            std::fs::write(&seed, [68; 32]).unwrap();
            std::fs::set_permissions(seed, std::fs::Permissions::from_mode(0o600)).unwrap();
            save(root, &key, &terms);
            let open = || Fees::open(root, genesis, false, None).unwrap().unwrap();
            std::fs::write(root.join("resident-duty-key-authority-v1"), worker.as_bytes()).unwrap();
            let lane = |fees: &Fees| fees.ordinary_role_lane(genesis, fees.retained_role_worker.unwrap(), assignment, packet).unwrap();
            let mut fees = open();
            assert_eq!(lane(&fees), Lane::Named);
            assert_eq!(fees.named_inputs, HashSet::from([point(1), point(3)]));
            assert_eq!(fees.ordinary_role_lane(genesis, worker, assignment, "epoch-start.packet").unwrap(), Lane::Resident);
            assert_eq!(fees.ordinary_role_lane(genesis, worker, worker, packet).unwrap(), Lane::Resident);
            let reservation = |action| Reservation { action, ..record(if action == named { 1 } else { 2 }) };
            fees.policy.as_mut().unwrap().reserve(root, &config, reservation(first)).unwrap();
            let mut restored = open();
            assert_eq!(lane(&restored), expected);
            assert_eq!(restored.ordinary_role_lane(genesis, worker, assignment, "role-freeze.packet").unwrap(), Lane::Named);
            let policy = restored.policy.as_mut().unwrap();
            let retry = Reservation { admitted_daa: 25, import_epoch: 2, selected_tip: worker, ..reservation(first) };
            policy.reserve(root, &config, retry).unwrap();
            assert_eq!(policy.reservations.len(), 1);
            assert_eq!(policy.reserved_fees, 100);
            // Simulate both historical IDs having been reserved by the old binary.
            let other = if first == resident { named } else { resident };
            policy.reserve(root, &config, reservation(other)).unwrap();
            let conflict = open();
            assert_eq!(lane(&conflict), Lane::Conflict);
            assert_eq!(conflict.policy.unwrap().reservations.len(), 2);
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
    fn ordinary_funding_prices_fresh_candidates_but_never_replaces_a_bound_input() {
        use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};
        struct Ledger(Vec<(TransactionOutpoint, UtxoEntry)>);
        impl ConsensusApi for Ledger {
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(88)
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn pruning_import_status(
                &self,
            ) -> Result<
                (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                kaspa_consensus_core::errors::pruning::PruningImportError,
            > {
                Ok((Default::default(), true))
            }
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                self.0.iter().find_map(|(p, entry)| (*p == point).then(|| entry.clone()))
            }
            fn palw_locked_bond_outpoints_checked_v3(
                &self,
            ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
                Ok(Vec::new())
            }
        }
        let (config, _, mut terms) = fixture();
        terms.maximum_fee_per_action_sompi = 1_000_000;
        terms.maximum_total_fees_sompi = 3_000_000;
        terms.maximum_reserved_input_sompi = 20_000_000;
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes());
        let coin = |n, amount| (point(n), UtxoEntry::new(amount, script.clone(), 1, false));
        let ledger = Ledger(vec![coin(1, 1), coin(2, 13_000_000), coin(3, 10_000_000)]);
        let root = tempfile::tempdir().unwrap();
        let mut policy = Policy {
            transition: None,
            continuation: None,
            terms,
            id: Hash64::from_u64_word(42),
            reservations: BTreeMap::new(),
            reserved_fees: 0,
            reserved_input: 0,
            signed_bytes: 0,
            income: Default::default(),
            change: Default::default(),
        };
        let cost = PacketCost::single(b"FOW1FN01", 1_000_000);
        let select = |policy: &mut Policy, cost, spent: Option<TransactionOutpoint>| {
            policy
                .select_ordinary(root.path(), &ledger, &config, ledger.get_sink(), 0, record(2).action, cost, &|p| Some(p) == spent)
                .unwrap()
                .map(|row| row.0)
        };
        assert_eq!(select(&mut policy, cost, None), Some(point(2)));
        let group = PacketCost { pending_input: 10_000_000, ..cost };
        assert_eq!(select(&mut policy, group, None), Some(point(3)));
        assert_eq!(select(&mut policy, group, Some(point(3))), None);
        assert_eq!(select(&mut policy, PacketCost { fee_cap: 1, ..cost }, None), None);
        assert_eq!(select(&mut policy, PacketCost { pending_storage: u64::MAX, ..cost }, None), None);
        assert!(policy.reservations.is_empty());
        let mut original = record(2);
        original.input_sompi = 13_000_000;
        policy.add(original).unwrap();
        // The remaining allowance cannot displace or charge the old spend twice.
        assert_eq!(select(&mut policy, cost, None), Some(point(2)));
        assert_eq!(select(&mut policy, cost, Some(point(2))), None);
        assert!(std::fs::read_dir(root.path()).unwrap().next().is_none());
    }

    #[test]
    fn split_role_reopens_change_on_its_original_side_after_restart() {
        use kaspa_consensus_core::{api::ConsensusApi, tx::UtxoEntry};
        struct Ledger(BTreeMap<u32, (TransactionOutpoint, UtxoEntry)>);
        impl ConsensusApi for Ledger {
            fn get_sink(&self) -> Hash64 {
                Hash64::from_u64_word(88)
            }
            fn is_consensus_in_transitional_ibd_state(&self) -> bool {
                false
            }
            fn pruning_import_status(
                &self,
            ) -> Result<
                (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                kaspa_consensus_core::errors::pruning::PruningImportError,
            > {
                Ok((Default::default(), true))
            }
            fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
                self.0.values().find_map(|(p, e)| (*p == point).then(|| e.clone()))
            }
            fn palw_locked_bond_outpoints_checked_v3(
                &self,
            ) -> Result<Vec<TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
                Ok(Vec::new())
            }
        }
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (config, key, mut terms) = fixture();
        terms.maximum_fee_per_action_sompi = 1_000_000;
        terms.maximum_total_fees_sompi = 3_000_000;
        terms.maximum_reserved_input_sompi = 30_000_000;
        terms.maximum_signed_bytes = 100_000;
        terms.maximum_retry_bytes = 500_000;
        terms.confirmed_change =
            Some(ConfirmedChangeAuthorityV1 { maximum_depth: 2, maximum_outputs: 2, maximum_total_sompi: 20_000_000 });
        let seat = point(1);
        let shared = TransactionOutpoint::new(seat.transaction_id, 1);
        terms.authorized_sources = vec![seat, shared];
        save(dir, &key, &terms);
        let reopen = || Policy::open(dir, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let entry =
            UtxoEntry::new(10_000_000, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes()), 1, false);
        let mut ledger = Ledger(BTreeMap::from([(0, (seat, entry.clone())), (1, (shared, entry.clone()))]));
        let select = |p: &mut Policy, ledger: &Ledger, individual, action| {
            let cost = PacketCost { seat_source: Some(individual), ..PacketCost::single(b"split-fixture", 1_000_000) };
            p.select_ordinary(dir, ledger, &config, ledger.get_sink(), 0, action, cost, &|_| false).unwrap().map(|v| v.0)
        };
        let mut policy = reopen();
        assert!(policy.has_split_sources());
        let action = record(7).action;
        let next = record(8).action;
        assert_eq!(select(&mut policy, &ledger, false, action), Some(shared));
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            &config,
            &key.verification_key,
            shared,
            &entry,
            b"split-fixture".to_vec(),
            1_000_000,
        )
        .unwrap();
        let row = reservation(action, b"joint", &[(shared, entry)], SourceClass::SpendableNative, &prepared, ledger.get_sink(), 0, 10)
            .unwrap();
        policy.reserve(dir, &config, row.clone()).unwrap();
        let reserved = (policy.reserved_fees, policy.reserved_input, policy.signed_bytes);
        let stale = super::super::action_journal::sign_reserved(dir, action, b"joint", "split-test.borsh", &prepared, &key, || {
            Err(io::ErrorKind::WouldBlock.into())
        })
        .unwrap_err();
        assert_eq!(stale.kind(), io::ErrorKind::WouldBlock);
        drop(policy);
        let mut policy = reopen();
        assert_eq!(select(&mut policy, &ledger, false, next), None);
        assert_eq!(select(&mut policy, &ledger, false, action), Some(shared));
        let mut retry = row;
        retry.admitted_daa = 11;
        let mut changed = retry.clone();
        changed.binding = digest(b"changed");
        assert!(policy.reserve(dir, &config, changed).is_err());
        policy.reserve(dir, &config, retry).unwrap();
        assert_eq!(reserved, (policy.reserved_fees, policy.reserved_input, policy.signed_bytes));
        let tx = super::super::action_journal::sign_reserved(dir, action, b"joint", "split-test.borsh", &prepared, &key, || Ok(()))
            .unwrap();
        drop(policy);
        let mut policy = reopen();
        // Unselected shared payment stays reserved. Its retry cannot consume the seat output.
        assert_eq!(select(&mut policy, &ledger, false, next), None);
        assert_eq!(select(&mut policy, &ledger, true, next), Some(seat));
        assert_eq!(select(&mut policy, &ledger, true, action), None);
        assert_eq!(select(&mut policy, &ledger, false, action), Some(shared));
        let change = TransactionOutpoint::new(tx.id(), 0);
        let coin = UtxoEntry::new(tx.outputs[0].value, tx.outputs[0].script_public_key.clone(), 11, false);
        ledger.0.insert(1, (change, coin));
        assert_eq!(policy.selected_payments(&ledger).unwrap(), HashSet::from([action]));
        let live = ledger.0.remove(&1).unwrap();
        assert!(policy.selected_payments(&ledger).unwrap().is_empty());
        ledger.0.insert(1, live);
        assert!(!policy.from_seat_source(change).unwrap());
        assert!(policy.from_seat_source(seat).unwrap());
        assert!(policy.from_seat_source(point(99)).is_err());
        ledger.0.remove(&0);
        assert_eq!(select(&mut policy, &ledger, true, next), None);
        policy.terms.authorized_sources.reverse();
        assert!(!policy.has_split_sources());
    }

    #[test]
    fn original_group_checks_all_four_before_reserving_and_reuses_only_the_same_prefix() {
        let (config, _, mut terms) = fixture();
        terms.authorized_sources.push(point(4));
        terms.maximum_actions = 4;
        let mut policy = Policy {
            transition: None,
            continuation: None,
            terms,
            id: Hash64::from_u64_word(42),
            reservations: BTreeMap::new(),
            reserved_fees: 0,
            reserved_input: 0,
            signed_bytes: 0,
            income: Default::default(),
            change: Default::default(),
        };
        let mut group = [record(1), record(2), record(3), record(4)];
        group[0].source_class = SourceClass::NativeOriginalReservation;
        for member in &mut group {
            member.fee_sompi = 38;
        }
        assert!(policy.preflight_original(&config, &group).is_err());
        assert!(policy.reservations.is_empty());
        group[3].fee_sompi = 36;
        policy.preflight_original(&config, &group).unwrap();
        policy.add(group[0].clone()).unwrap();
        policy.preflight_original(&config, &group).unwrap();
        assert!(policy.preflight_original(&config, &group[..3]).is_err());
        group[0].source_class = SourceClass::SpendableNative;
        assert!(policy.preflight_original(&config, &group).is_err());
        group[0].source_class = SourceClass::NativeOriginalReservation;
        group[3].sources = group[0].sources.clone();
        assert!(policy.preflight_original(&config, &group).is_err());
        assert_eq!(policy.reservations.len(), 1);
    }

    #[test]
    fn resident_group_restart_conflict_and_old_partial_reservation() {
        let (config, key, terms) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        save(root, &key, &terms);
        let open = || Policy::open(root, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let mut group = vec![record(1), record(2), record(3)];
        for row in &mut group {
            row.fee_sompi = 50;
        }
        let mut original = open();
        original.reserve(root, &config, group[0].clone()).unwrap();
        let mut stale = open();
        original.reserve_resident_group(root, &config, group.clone()).unwrap();
        let mut other = group.clone();
        other[2].binding = Hash64::from_u64_word(99);
        assert!(stale.reserve_resident_group(root, &config, other).is_err());
        assert_eq!(stale.reservations.len(), 1);
        let mut restored = open();
        restored.reserve_resident_group(root, &config, group.clone()).unwrap();
        assert_eq!((restored.reservations.len(), restored.reserved_fees, restored.reserved_input), (3, 150, 3000));
        let overlap = root.join(format!("autonomous-reservation-{}-2", restored.id));
        assert!(!overlap.exists());
        std::fs::write(overlap, borsh::to_vec(&group[2]).unwrap()).unwrap();
        assert!(Policy::open(root, terms.genesis, terms.fee_plan, &key.verification_key).is_err());
    }

    #[test]
    fn conflicting_final_groups_publish_only_one_complete_snapshot() {
        let (config, key, terms) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        save(root, &key, &terms);
        let open = || Policy::open(root, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let first = open();
        let second = open();
        let barrier = std::sync::Barrier::new(2);
        let submit = |mut policy: Policy, variant| {
            let mut group = vec![record(1), record(2), record(3)];
            for row in &mut group {
                row.fee_sompi = 50;
                row.binding = Hash64::from_u64_word(variant);
            }
            policy.preflight_final(&config, &group).unwrap();
            barrier.wait();
            let result = policy.reserve_resident_group(root, &config, group);
            if result.is_err() {
                assert!(policy.reservations.is_empty());
            }
            result.is_ok()
        };
        let (a, b) = std::thread::scope(|scope| {
            let task = scope.spawn(|| submit(first, 41));
            let b = submit(second, 42);
            (task.join().unwrap(), b)
        });
        assert_ne!(a, b);
        let restored = open();
        assert_eq!(restored.reservations.len(), 3);
        assert_eq!(restored.reserved_fees, 150);
        let winner = Hash64::from_u64_word(if a { 41 } else { 42 });
        assert!(restored.reservations.values().all(|r| r.binding == winner));
    }

    #[test]
    fn resident_final_preflight_checks_cumulative_limits_before_any_reservation() {
        let (config, _, terms) = fixture();
        let mut policy = Policy {
            transition: None,
            continuation: None,
            terms,
            id: Hash64::from_u64_word(42),
            reservations: BTreeMap::new(),
            reserved_fees: 0,
            reserved_input: 0,
            signed_bytes: 0,
            income: Default::default(),
            change: Default::default(),
        };
        let mut group = [record(1), record(2), record(3)];
        for member in &mut group {
            member.fee_sompi = 50;
        }
        assert!(policy.preflight_final(&config, &group).is_ok());
        policy.terms.maximum_actions = 2;
        assert!(policy.preflight_final(&config, &group).is_err());
        policy.terms.maximum_actions = 3;
        for axis in 0..4 {
            let mut wrong = group.clone();
            match axis {
                0 => wrong[2].fee_sompi = 51,
                1 => wrong[2].input_sompi = 3001,
                2 => wrong[2].signed_bytes = 301,
                _ => wrong[2].sources = vec![point(1)],
            }
            assert!(policy.preflight_final(&config, &wrong).is_err());
        }
        assert!(policy.reservations.is_empty());
        assert_eq!((policy.reserved_fees, policy.reserved_input, policy.signed_bytes), (0, 0, 0));

        // A recovered prefix consumes its original budget exactly once.
        for member in &group {
            policy.add(member.clone()).unwrap();
            assert!(policy.preflight_final(&config, &group).is_ok());
        }
        for member in &mut group {
            member.admitted_daa = policy.terms.drain_until_daa;
            member.import_epoch += 1;
        }
        assert!(policy.preflight_final(&config, &group).is_ok());
        group[0].binding = Hash64::from_u64_word(88);
        assert!(policy.preflight_final(&config, &group).is_err());
    }

    #[test]
    fn dag_final_retry_pins_deadline_and_requires_the_old_reservation() {
        let root = tempfile::tempdir().unwrap();
        let (config, key, terms) = fixture();
        save(root.path(), &key, &terms);
        let mut policy = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        let mut first = record(1);
        let action = first.action;
        let bytes = || b"group member".to_vec();
        assert!(policy.resident_binding(action, bytes(), Some(82), true).is_err());
        let original = policy.resident_binding(action, bytes(), Some(82), false).unwrap();
        first.binding = digest(&original);
        policy.reserve(root.path(), &config, first).unwrap();
        let mut old = record(2);
        // The two formats share the signed policy's original 150 sompi cap.
        old.fee_sompi = 50;
        let legacy = old.action;
        old.binding = digest(&bytes());
        policy.reserve(root.path(), &config, old).unwrap();
        drop(policy);
        let policy = Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
        assert_eq!(policy.resident_binding(action, bytes(), Some(82), true).unwrap(), original);
        for deadline in [81, 83] {
            assert!(policy.resident_binding(action, bytes(), Some(deadline), true).is_err());
        }
        assert_eq!(policy.resident_binding(legacy, bytes(), Some(82), true).unwrap(), bytes());
        assert!(policy.resident_binding(legacy, b"replaced".to_vec(), Some(82), true).is_err());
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
            ) -> Result<
                (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
                kaspa_consensus_core::errors::pruning::PruningImportError,
            > {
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
