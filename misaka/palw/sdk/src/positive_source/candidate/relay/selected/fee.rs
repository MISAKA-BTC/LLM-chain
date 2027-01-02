//! Fee sponsorship is separate from the Case payer's two R2 consents.
//! A key names a P2PKH owner. Only native Full validation can establish
//! possession, spend permission and continued availability at inclusion.
use super::*;
use crate::positive_source::selected_fee_coin;
use kaspa_consensus_core::{
    constants::MAX_SOMPI,
    dns_finality::coinbase_spend_settled,
    mass::{
        MLDSA87_P2PKH_UNLOCK_BYTES as UNLOCK, MassCalculator, PQ_PRODUCTION_MINIMUM_RELAY_TRANSACTION_FEE as RATE, UtxoCell,
        below_native_dust_threshold, calc_storage_mass, minimum_relay_fee_for_mass,
    },
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
};
use kaspa_hashes::blake2b_512_address_payload;

// Local discovery limits. An incomplete scan cannot establish insolvency.
// Manual selection by outpoint does not require the address index.
const PAGE: usize = 128;
const PAGES: usize = 8;
const QUOTES: usize = 32;

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected Case fee coin missing, reserved, changed, immature or insufficient for relay")
}

pub(super) enum FeeSource<'a> {
    Pinned((TransactionOutpoint, &'a UtxoEntry, u64)),
    Discover(Hash64, u64),
    CasePayer(Option<TransactionOutpoint>, u64),
    Reopen(Hash64, TransactionOutpoint, u64),
}

pub(super) struct Coin {
    pub(super) point: TransactionOutpoint,
    pub(super) entry: UtxoEntry,
    pub(super) fee: u64,
    spend_id: Hash64,
    storage: u64,
}

impl Coin {
    fn check(&self, spend: &Transaction) -> io::Result<()> {
        if spend.id() != self.spend_id
            || !spend.id_is_current()
            || spend.inputs.get(1).map(|i| i.previous_outpoint) != Some(self.point)
        {
            return Err(unavailable());
        }
        Ok(())
    }

    pub(super) async fn confirm(&self, client: &(impl RpcApi + ?Sized), report: &Observation, spend: &Transaction) -> io::Result<()> {
        self.check(spend)?;
        same_coin(&self.entry, selected_fee_coin(client, report, self.point).await?)?;
        // Storage mass is committed in the transaction, outside its ID.
        spend.set_mass(self.storage);
        Ok(())
    }
}

fn same_coin(expected: &UtxoEntry, selected: Option<UtxoEntry>) -> io::Result<()> {
    (selected.as_ref() == Some(expected)).then_some(()).ok_or_else(unavailable)
}

struct Policy<'a> {
    params: &'a Params,
    candidate: &'a PaymentCandidate,
    current: &'a Transaction,
    original: TransactionOutpoint,
    now: u64,
    fee: u64,
}

pub(in crate::positive_source::candidate::relay) fn ordinary(
    params: &Params,
    now: u64,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    owner: Hash64,
) -> bool {
    point.transaction_id != Hash64::default()
        && entry.amount > 0
        && entry.amount <= MAX_SOMPI
        && entry.block_daa_score <= now
        && (!entry.is_coinbase || coinbase_spend_settled(entry.block_daa_score, now, params.coinbase_spend_maturity(), None))
        && p2pkh_mldsa87_payload(&entry.script_public_key) == Some(owner)
}

impl Policy<'_> {
    fn eligible(&self, point: TransactionOutpoint, coin: &UtxoEntry, owner: Hash64) -> bool {
        ordinary(self.params, self.now, point, coin, owner)
            && point != self.candidate.debit
            && point != self.original
            && self.fee != 0
            && coin.amount >= self.fee
            && coin.amount.checked_add(self.candidate.input_amount).is_some_and(|sum| sum <= MAX_SOMPI)
    }

    fn quote(&self, point: TransactionOutpoint, entry: UtxoEntry, owner: Hash64) -> Option<Coin> {
        if !self.eligible(point, &entry, owner) {
            return None;
        }
        let c = self.candidate;
        let locked = self.current.outputs.get(c.debit.index as usize)?;
        let mut tx = c.unsigned(self.current, point, &entry, self.fee).ok()?;
        let spend_id = tx.id();
        let storage = partial_storage(self.params, &mut tx, [UtxoCell::from(locked), UtxoCell::from(&entry)], self.fee)?;
        Some(Coin { point, entry, fee: self.fee, spend_id, storage })
    }
}

// The candidate remains unsigned. Model the two standard input sizes
// for the same relay and storage checks on A and C.
pub(in crate::positive_source::candidate::relay) fn partial_storage(
    params: &Params,
    tx: &mut Transaction,
    inputs: [UtxoCell; 2],
    fee: u64,
) -> Option<u64> {
    if !partial_shape(params, tx) {
        return None;
    }
    // The standard ML-DSA-87 ALL shape has two PUSHDATA2 prefixes and
    // one sighash byte. Only lengths are used, never a signature.
    for i in &mut tx.inputs {
        i.signature_script.resize(UNLOCK, 0);
    }
    let mass = MassCalculator::new_with_consensus_params(params).calc_non_contextual_masses(tx);
    for i in &mut tx.inputs {
        i.signature_script.clear();
    }
    let storage = checked_storage(params, tx, inputs, mass.max())?;
    relayable(mass.compute_mass, fee, &tx.outputs).then_some(storage)
}

// A historical receipt already carries the signed op12. The two ALL
// unlocks and exact transaction are verified by payment_at. Never turn
// this result into a fresh quote or apply today's relay fee to a receipt.
pub(in crate::positive_source::candidate::relay) fn paid_partial_storage(
    params: &Params,
    tx: &Transaction,
    inputs: [UtxoCell; 2],
    signed: &Transaction,
) -> Option<u64> {
    if !partial_shape(params, tx)
        || signed.inputs.len() != 2
        || signed.inputs.iter().any(|input| input.signature_script.len() != UNLOCK)
        || !signed.id_is_current()
        || signed.id() != tx.id()
    {
        return None;
    }
    let mass = MassCalculator::new_with_consensus_params(params).calc_non_contextual_masses(signed);
    checked_storage(params, tx, inputs, mass.max()).filter(|&storage| signed.mass() == storage)
}

fn partial_shape(params: &Params, tx: &Transaction) -> bool {
    tx.inputs.len() == 2
        && tx.inputs.iter().all(|input| input.signature_script.is_empty())
        && tx.inputs.len() <= params.max_tx_inputs
        && tx.outputs.len() <= params.max_tx_outputs
        && UNLOCK <= params.max_signature_script_len
        && tx.outputs.iter().all(|o| o.script_public_key.script().len() <= params.max_script_public_key_len)
}

fn checked_storage(params: &Params, tx: &Transaction, inputs: [UtxoCell; 2], mass: u64) -> Option<u64> {
    let storage = calc_storage_mass(false, inputs.into_iter(), tx.outputs.iter().map(Into::into), params.storage_mass_parameter)?;
    (mass.max(storage) <= params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS)).then_some(storage)
}

// Use the same economic test as the production relay for ordinary
// P2PKH outputs. No margin and no conversion of dust change into fees.
fn relayable(compute: u64, fee: u64, outputs: &[TransactionOutput]) -> bool {
    fee >= minimum_relay_fee_for_mass(compute, RATE) && outputs.iter().all(|o| !below_native_dust_threshold(o, RATE))
}

impl FeeSource<'_> {
    pub(super) fn possible(&self, candidate: &PaymentCandidate, original: TransactionOutpoint) -> bool {
        let distinct = |p: TransactionOutpoint| p.transaction_id != Hash64::default() && p != original && p != candidate.debit;
        self.amount() > 0
            && match self {
                Self::Pinned((p, entry, n)) => {
                    distinct(*p) && *n <= entry.amount && p2pkh_mldsa87_payload(&entry.script_public_key).is_some()
                }
                Self::Reopen(_, p, _) | Self::CasePayer(Some(p), _) => distinct(*p),
                Self::Discover(_, _) | Self::CasePayer(None, _) => true,
            }
    }

    fn amount(&self) -> u64 {
        match self {
            Self::Pinned((_, _, n)) | Self::Discover(_, n) | Self::Reopen(_, _, n) | Self::CasePayer(_, n) => *n,
        }
    }

    pub(super) async fn resolve(
        self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        candidate: &PaymentCandidate,
        current: &Transaction,
        payer: &[u8; PUBKEY_BYTES],
    ) -> io::Result<Coin> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let policy = Policy { params, candidate, current, original: s.original, now: s.close.now_daa, fee: self.amount() };
        let (owner, point) = match self {
            Self::Pinned((point, entry, _)) => {
                let owner = p2pkh_mldsa87_payload(&entry.script_public_key).ok_or_else(unavailable)?;
                same_coin(entry, selected_fee_coin(client, report, point).await?)?;
                return policy.quote(point, entry.clone(), owner).ok_or_else(unavailable);
            }
            Self::CasePayer(point, _) => (blake2b_512_address_payload(payer), point),
            Self::Reopen(owner, point, _) => (owner, Some(point)),
            Self::Discover(owner, _) => (owner, None),
        };
        let Some(point) = point else {
            return discover(
                client,
                report,
                params,
                owner,
                |p, e| policy.eligible(p, e, owner),
                |p, e| policy.quote(p, e.clone(), owner),
            )
            .await;
        };
        let entry = selected_fee_coin(client, report, point).await?.ok_or_else(unavailable)?;
        policy.quote(point, entry, owner).ok_or_else(unavailable)
    }
}

pub(in crate::positive_source::candidate::relay) async fn discover<T>(
    client: &(impl RpcApi + ?Sized),
    report: &Observation,
    params: &Params,
    owner: Hash64,
    eligible: impl Fn(TransactionOutpoint, &UtxoEntry) -> bool,
    quote: impl Fn(TransactionOutpoint, &UtxoEntry) -> Option<T>,
) -> io::Result<T> {
    let address = kaspa_txscript::extract_script_pub_key_address(&p2pkh_mldsa87_spk(&owner.as_bytes()), params.prefix())
        .map_err(|_| unavailable())?;
    let mut cursor = String::new();
    let mut remaining = QUOTES;
    for _ in 0..PAGES {
        let page = client
            .get_utxos_by_address_page(address.clone(), cursor.clone(), PAGE as u64)
            .await
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, format!("Case fee index unavailable: {e}")))?;
        if page.entries.len() > PAGE || (!page.next_cursor.is_empty() && (page.next_cursor == cursor || page.entries.is_empty())) {
            return Err(unavailable());
        }
        let mut rows = Vec::new();
        for row in page.entries {
            if row.address.is_some_and(|a| a != address) {
                return Err(unavailable());
            }
            let point = TransactionOutpoint::from(row.outpoint);
            let coin = UtxoEntry::from(row.utxo_entry);
            if eligible(point, &coin) {
                rows.push((point, coin));
            }
        }
        // The RPC converts an unordered index map. Prefer exact fees, then
        // the smallest viable change in the first page with a usable coin.
        rows.sort_unstable_by_key(|(point, coin)| (coin.amount, point.transaction_id.as_bytes(), point.index));
        for (point, entry) in rows {
            remaining = remaining.checked_sub(1).ok_or_else(discovery_limit)?;
            let Some(coin) = quote(point, &entry) else { continue };
            let Some(live) = selected_fee_coin(client, report, point).await? else { continue };
            same_coin(&entry, Some(live))?;
            return Ok(coin);
        }
        if page.next_cursor.is_empty() {
            return Err(unavailable());
        }
        cursor = page.next_cursor;
    }
    Err(discovery_limit())
}

fn discovery_limit() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "Case fee search limit reached, supply an exact fee coin")
}

impl PaymentCandidate {
    /// Choose one unencumbered external coin for a caller-specified exact
    /// op12 fee. The address index is only a hint. Retain spend input #1
    /// and this fee to reopen the same pending registration after restart.
    pub async fn prepare_selected_case_relay_with_fee_key(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        window: CaseRelayWindow,
        fee_key: &[u8; PUBKEY_BYTES],
        fee: u64,
    ) -> io::Result<CaseRelayPlan> {
        let source = FeeSource::Discover(blake2b_512_address_payload(fee_key), fee);
        self.selected_relay(client, params, report, Request::Prepare(window), source).await
    }

    /// Never search for a replacement after registration. Only the original
    /// fee outpoint and its signer can recreate this exact planned op12.
    pub async fn reopen_selected_case_relay_with_fee_key(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        fee_key: &[u8; PUBKEY_BYTES],
        point: TransactionOutpoint,
        fee: u64,
    ) -> io::Result<CaseRelayPlan> {
        let source = FeeSource::Reopen(blake2b_512_address_payload(fee_key), point, fee);
        self.selected_relay(client, params, report, Request::Reopen(None), source).await
    }
}

impl CaseRelayPlan {
    /// Check the fee input against the proposed signer's verification key.
    /// This does not refresh the selected view or prove key possession.
    pub fn fee_coin_for_signer(&self, fee_key: &[u8; PUBKEY_BYTES]) -> io::Result<(TransactionOutpoint, &UtxoEntry, u64)> {
        if p2pkh_mldsa87_payload(&self.fee_entry.script_public_key) != Some(blake2b_512_address_payload(fee_key)) {
            return Err(unavailable());
        }
        let point = self.spend.inputs.get(1).ok_or_else(held)?.previous_outpoint;
        Ok((point, &self.fee_entry, self.external_fee))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::params::SIMNET_PARAMS;

    fn fixture() -> (Transaction, PaymentCandidate, TransactionOutpoint, UtxoEntry) {
        let h = Hash64::from_u64_word;
        let current = Transaction::new(
            TX_VERSION,
            vec![],
            vec![TransactionOutput::new(90_000_000, p2pkh_mldsa87_spk(&h(11).as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1],
        );
        let candidate = PaymentCandidate {
            lines: Vec::new(),
            carrier: h(3),
            ordered_carrier_index: None,
            debit: TransactionOutpoint::new(current.id(), 0),
            input_amount: 90_000_000,
            recipient: h(4),
            amount: 20_000_000,
            continuation: 70_000_000,
            payload: vec![1, 0, 176],
        };
        let owner = blake2b_512_address_payload(&[7; PUBKEY_BYTES]);
        let coin = UtxoEntry::new(20_000_000, p2pkh_mldsa87_spk(&owner.as_bytes()), 30, false);
        (current, candidate, TransactionOutpoint::new(h(5), 1), coin)
    }

    #[test]
    fn case_fee_selection_binds_the_sponsor_and_excludes_both_case_points_and_immature_coins() {
        let (current, candidate, point, mut entry) = fixture();
        let owner = blake2b_512_address_payload(&[7; PUBKEY_BYTES]);
        let mut p = Policy {
            params: &SIMNET_PARAMS,
            candidate: &candidate,
            current: &current,
            original: TransactionOutpoint::new(Hash64::from_u64_word(9), 0),
            now: 30,
            fee: 1_000_000,
        };
        assert!(p.eligible(point, &entry, owner));
        assert!(FeeSource::Pinned((point, &entry, p.fee)).possible(&candidate, p.original));
        assert!(!FeeSource::Reopen(owner, candidate.debit, p.fee).possible(&candidate, p.original));
        assert!(!FeeSource::Discover(owner, 0).possible(&candidate, p.original));
        assert!(!p.eligible(point, &entry, blake2b_512_address_payload(&[8; PUBKEY_BYTES])));
        assert!(!p.eligible(point, &entry, candidate.recipient));
        assert!(!p.eligible(p.original, &entry, owner));
        assert!(!p.eligible(candidate.debit, &entry, owner));
        p.now -= 1;
        assert!(!p.eligible(point, &entry, owner));
        entry.is_coinbase = true;
        p.now = entry.block_daa_score + p.params.coinbase_spend_maturity();
        assert!(p.eligible(point, &entry, owner));
        p.now -= 1;
        assert!(!p.eligible(point, &entry, owner));
        p.now += 1;
        entry.amount = MAX_SOMPI - candidate.input_amount;
        assert!(p.eligible(point, &entry, owner));
        entry.amount += 1;
        assert!(!p.eligible(point, &entry, owner));
    }

    #[test]
    fn case_fee_recheck_requires_the_whole_selected_entry_and_literal_spend() {
        let (current, candidate, point, entry) = fixture();
        same_coin(&entry, Some(entry.clone())).unwrap();
        assert!(same_coin(&entry, None).is_err());
        let mut stale = entry.clone();
        stale.block_daa_score -= 1;
        assert!(same_coin(&entry, Some(stale)).is_err());
        let p = Policy {
            params: &SIMNET_PARAMS,
            candidate: &candidate,
            current: &current,
            original: candidate.debit,
            now: 30,
            fee: 1_000_000,
        };
        let owner = blake2b_512_address_payload(&[7; PUBKEY_BYTES]);
        let coin = p.quote(point, entry.clone(), owner).unwrap();
        let spend = candidate.unsigned(&current, point, &entry, p.fee).unwrap();
        spend.set_mass(coin.storage);
        coin.check(&spend).unwrap();
        assert!(spend.inputs.iter().all(|i| i.signature_script.is_empty()));
        let other = TransactionOutpoint::new(point.transaction_id, point.index + 1);
        assert!(coin.check(&candidate.unsigned(&current, other, &entry, p.fee).unwrap()).is_err());
        assert!(coin.check(&candidate.unsigned(&current, point, &entry, p.fee + 1).unwrap()).is_err());
    }

    #[test]
    fn case_fee_quote_rejects_dust_change_or_unsigned_only_pricing_without_raising_the_fee() {
        let (current, candidate, point, mut entry) = fixture();
        let owner = blake2b_512_address_payload(&[7; PUBKEY_BYTES]);
        let mut p = Policy {
            params: &SIMNET_PARAMS,
            candidate: &candidate,
            current: &current,
            original: candidate.debit,
            now: 30,
            fee: 1_000_000,
        };
        entry.amount = p.fee;
        assert!(p.quote(point, entry.clone(), owner).is_some());
        entry.amount += 1;
        assert!(p.quote(point, entry.clone(), owner).is_none());
        entry.amount = 10_000_000;
        let unsigned = candidate.unsigned(&current, point, &entry, p.fee).unwrap();
        let mass = MassCalculator::new_with_consensus_params(p.params).calc_non_contextual_masses(&unsigned);
        p.fee = mass.compute_mass * 10;
        assert!(p.quote(point, entry, owner).is_none());
        let mut change = TransactionOutput::new(221_910, p2pkh_mldsa87_spk(&owner.as_bytes()));
        assert!(relayable(10, 100, std::slice::from_ref(&change)));
        assert!(!relayable(10, 99, std::slice::from_ref(&change)));
        change.value -= 1;
        assert!(!relayable(10, 100, &[change]));
    }
}
