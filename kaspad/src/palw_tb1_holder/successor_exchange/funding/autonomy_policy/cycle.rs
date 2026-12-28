//! The action, original packet and payment must survive a selected-prefix
//! change. Confirmation height belongs to the checked view of an ordinary
//! non-coinbase input, not to its transaction or its signed spending terms.
use super::super::{CandidateGuard, action_id, action_journal, check_role_source, handover_votes};
use super::{PacketCost, Policy, SourceClass, digest, reservation};
use crate::palw_tb1_holder::successor_exchange::fast_cycle::{JobPacket, LeasePacket, Pending, uses_intake_clock};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::Config,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use std::{io, path::Path};

/// Local identity only. No enum discriminant enters a journal or a signed
/// message. Each lane retains its original action and recovery file name.
#[derive(Clone, Copy)]
pub(in crate::palw_tb1_holder::successor_exchange::funding) enum ResidentPacket<'a> {
    Cycle(&'a Pending),
    Lease(&'a LeasePacket),
    Job(&'a JobPacket),
}

impl<'a> ResidentPacket<'a> {
    fn identity(self) -> (&'static str, &'static str, Hash64, &'a [u8]) {
        match self {
            Self::Cycle(row) => ("resident", "resident-funded", row.action, &row.payload),
            Self::Lease(row) => ("lease", "resident-cycle-lease-funded", row.action, &row.payload),
            Self::Job(row) => ("job", "resident-job-funded", row.action, &row.payload),
        }
    }

    fn permits_source(self, point: TransactionOutpoint) -> bool {
        match self {
            Self::Job(row) => point != row.offer.original_fee.input && row.offer.review.is_none_or(|r| r.fee_input != point),
            _ => true,
        }
    }

    fn domains(self) -> (&'static [u8], &'static [u8]) {
        match self {
            Self::Cycle(_) => (b"MISAKA/resident-funded-packet/v1", b"MISAKA/resident-funded-packet/v2"),
            Self::Lease(_) => (b"MISAKA/resident-funded-cycle-lease/v1", b"MISAKA/resident-funded-cycle-lease/v2"),
            Self::Job(_) => (b"MISAKA/resident-funded-job/v1", b"MISAKA/resident-funded-job/v2"),
        }
    }

    fn height_independent(self, candidate_clock: bool, class: SourceClass, entry: &UtxoEntry) -> bool {
        if entry.is_coinbase || class != SourceClass::SpendableNative {
            return false;
        }
        match self {
            Self::Cycle(_) => true,
            Self::Lease(row) => candidate_clock && row.lease.independent(),
            Self::Job(row) => candidate_clock && row.offer.version == 2,
        }
    }

    fn encode(
        self,
        config: &Config,
        worker: Hash64,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        cap: u64,
        unsigned: &Transaction,
        height_independent: bool,
    ) -> io::Result<Vec<u8>> {
        use borsh::BorshSerialize;
        let (v1, v2) = self.domains();
        let mut bytes = borsh::to_vec(&(
            if height_independent { v2 } else { v1 },
            config.params.genesis.hash,
            config.params.consensus_params_id(),
            config.params.consensus_schedule_id(),
            worker,
        ))?;
        match self {
            Self::Cycle(row) => (row.action, row).serialize(&mut bytes)?,
            Self::Lease(row) => row.serialize(&mut bytes)?,
            Self::Job(row) => row.serialize(&mut bytes)?,
        }
        if height_independent {
            (point, entry.amount, &entry.script_public_key, entry.is_coinbase, cap, unsigned).serialize(&mut bytes)?;
        } else {
            (point, entry, cap, unsigned).serialize(&mut bytes)?;
        }
        Ok(bytes)
    }
}

impl Policy {
    // A signed Job may already own a carrier reservation. The read-only
    // dispatcher must use exactly the same action key as fund_resident.
    pub(in super::super) fn retained_job_input(
        &self,
        network: Hash64,
        worker: Hash64,
        job: &JobPacket,
    ) -> io::Result<Option<TransactionOutpoint>> {
        let packet = ResidentPacket::Job(job);
        let (lane, _, id, _) = packet.identity();
        let action = action_id(network, worker, &format!("{lane}-{id}"))?;
        let paid = self.reservations.get(&action);
        let Some(row) = paid.or_else(|| self.journal.job_holds.get(&action)) else { return Ok(None) };
        let [point] = row.sources.as_slice() else {
            return Err(super::invalid("retained Job carrier requires exactly one reserved input"));
        };
        if row.action != action
            || !matches!(row.source_class, SourceClass::SpendableNative | SourceClass::EarnedServiceIncome)
            || (paid.is_some() && self.reserved_sources.get(point) != Some(&action))
            || self.reserved_sources.get(point).is_some_and(|owner| *owner != action)
            || !packet.permits_source(*point)
        {
            return Err(super::invalid("retained Job carrier reservation changed its input or authority"));
        }
        Ok(Some(*point))
    }

    pub(super) fn cycle_binding(
        &self,
        action: Hash64,
        config: &Config,
        worker: Hash64,
        packet: ResidentPacket<'_>,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        class: SourceClass,
        cap: u64,
        unsigned: &Transaction,
    ) -> io::Result<Vec<u8>> {
        let height_independent = packet.height_independent(uses_intake_clock(&config.params), class, entry);
        let encode = |v2| packet.encode(config, worker, point, entry, cap, unsigned, v2);
        let prior = self.reservations.get(&action);
        if !height_independent || prior.is_some() {
            let legacy = encode(false)?;
            if !height_independent || prior.is_some_and(|r| r.binding == digest(&legacy)) {
                return Ok(legacy);
            }
        }
        // A retry must still match the stored digest in reserve(). No V1
        // height is guessed and no previous reservation is rewritten.
        encode(true)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn fund_resident(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        worker: Hash64,
        packet: ResidentPacket<'_>,
        guard: CandidateGuard,
        quote: Option<&super::super::job_preflight::QuotedSource>,
        payer: &MLDSA87KeyPair,
        cap: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        check_packet: impl Fn() -> io::Result<()>,
    ) -> io::Result<Option<Transaction>> {
        let (lane, file, id, payload) = packet.identity();
        let action = action_id(config.params.genesis.hash, worker, &format!("{lane}-{id}"))?;
        guard.check(native)?;
        let generation = native.palw_producer_read_generation_v1();
        let fresh = !self.has_reservation(action);
        let selected_job = matches!(packet, ResidentPacket::Job(row) if row.offer.version == 2)
            && config.params.resident_service_v3_active_at(native.get_virtual_daa_score());
        let unavailable = |point| spent(point) || (fresh && !packet.permits_source(point));
        // A new Job was just priced under this same holder lock. Reuse that
        // exact checked input without a second discovery pass. Recovery of an
        // already signed packet always uses the ordinary journal selector.
        let (point, entry, class) = if let Some(source) = quote {
            if !fresh || !matches!(packet, ResidentPacket::Job(_)) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected resident Job quote"));
            }
            source.checked(native, action, &unavailable)?
        } else {
            let cost = if selected_job { PacketCost::selected_job(payload, cap) } else { PacketCost::single(payload, cap) };
            let Some(selected) =
                self.select_ordinary(root, native, config, tip, epoch, action, cost, &unavailable)?
            else { return Ok(None) };
            selected
        };
        guard.check(native)?;
        let guard = if self.reuses_source(point) {
            let pinned = CandidateGuard(Some(generation.ok_or(io::ErrorKind::WouldBlock)?));
            pinned.check(native)?;
            pinned
        } else { guard };
        if !packet.permits_source(point) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "carrier would spend a reserved Job fee source"));
        }
        let (prepared, price) = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
            config,
            &payer.verification_key,
            point,
            &entry,
            payload.to_vec(),
            cap,
        )
        .map_err(io::Error::other)?;
        let binding =
            self.cycle_binding(action, config, worker, packet, point, &entry, class, cap, prepared.unsigned_transaction())?;
        let daa = native.get_virtual_daa_score();
        let record = reservation(action, &binding, &[(point, entry.clone())], class, &prepared, tip, epoch, daa)?;
        if let ResidentPacket::Job(row) = packet {
            super::super::job_resources::check_carrier(
                root, &config.params, row.offer.id(), self.id, &record,
                [price.compute_mass, price.transient_mass, price.storage_mass],
            )?;
        }
        handover_votes::current(native, tip, epoch)?;
        if daa < self.terms.not_before_daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        guard.check(native)?;
        let check_live = || {
            handover_votes::current(native, tip, epoch)?;
            check_role_source(native, point, &entry, spent)?;
            if selected_job && native.get_checked_selected_utxo_entry_v1(point)?.as_ref() != Some(&entry) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            check_packet()?;
            handover_votes::current(native, tip, epoch)?;
            guard.check(native)
        };
        // Do not debit a packet already known to be stale. A change after
        // durable reservation still leaves its exact source pinned for retry.
        if fresh { check_live()?; }
        self.reserve(root, config, record)?;
        let tx = action_journal::sign_reserved(root, action, &binding, &format!("{file}-{action}.borsh"), &prepared, payer, || {
            self.verify_held(action)?;
            check_live()
        })?;
        handover_votes::current(native, tip, epoch)?;
        self.note_signed_change(root, action, &tx)?;
        guard.check(native)?;
        Ok(Some(tx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use borsh::BorshDeserialize;
    use kaspa_consensus_core::{
        palw_fast_final600::{
            cycle::CycleLeaseV1,
            offer::{JobOfferV1, OriginalFeeV1, StaticJobV1},
        },
        palw_minimal_review_v1::MinimalReviewJobTermsV1,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };

    // The scope is local journal encoding, not native Lease/Job admission.
    #[test]
    fn independent_fee_bindings_keep_exact_v1_and_only_drop_ordinary_confirmation_score() {
        let h = Hash64::from_u64_word;
        let point = |i| TransactionOutpoint::new(h(i), 1);
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let worker = h(20);
        let from = point(5);
        let coin = UtxoEntry::new(12345, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(7).as_bytes()), 19, false);
        let mut moved = coin.clone();
        moved.block_daa_score = 27;
        let mut zero = io::Cursor::new(vec![0u8; 65536]);
        let mut lease = CycleLeaseV1::deserialize_reader(&mut zero).unwrap();
        lease.version = CycleLeaseV1::INDEPENDENT;
        let mut lease_row = LeasePacket { action: h(11), policy: worker, lease, payload: vec![1, 2] };
        let mut original_fee = OriginalFeeV1::deserialize_reader(&mut zero).unwrap();
        original_fee.input = point(6);
        let mut review = MinimalReviewJobTermsV1::deserialize_reader(&mut zero).unwrap();
        review.fee_input = point(7);
        let offer = JobOfferV1 {
            version: 2,
            network: h(13),
            profile: h(14),
            lease: h(15),
            cycle_sequence: 5,
            source_anchor: h(16),
            original_fee,
            job: StaticJobV1::deserialize_reader(&mut zero).unwrap(),
            review: Some(review),
        };
        let mut job_row = JobPacket { action: h(12), template: h(17), ordinal: 5, offer, payload: vec![3, 4] };
        assert!(!ResidentPacket::Job(&job_row).permits_source(point(6)));
        assert!(!ResidentPacket::Job(&job_row).permits_source(point(7)));
        for packet in [ResidentPacket::Lease(&lease_row), ResidentPacket::Job(&job_row)] {
            let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, packet.identity().3.to_vec());
            let cap = 500u64;
            let encode = |entry: &UtxoEntry, version| packet.encode(&config, worker, from, entry, cap, &tx, version).unwrap();
            let genesis = config.params.genesis.hash;
            let params = config.params.consensus_params_id();
            let schedule = config.params.consensus_schedule_id();
            let old = match packet {
                ResidentPacket::Lease(row) => borsh::to_vec(&(
                    b"MISAKA/resident-funded-cycle-lease/v1".as_slice(),
                    genesis,
                    params,
                    schedule,
                    worker,
                    row,
                    from,
                    &coin,
                    cap,
                    &tx,
                ))
                .unwrap(),
                ResidentPacket::Job(row) => borsh::to_vec(&(
                    b"MISAKA/resident-funded-job/v1".as_slice(),
                    genesis,
                    params,
                    schedule,
                    worker,
                    row,
                    from,
                    &coin,
                    cap,
                    &tx,
                ))
                .unwrap(),
                _ => unreachable!(),
            };
            assert!(packet.permits_source(from));
            assert_eq!(encode(&coin, false), old);
            assert_ne!(encode(&moved, false), old);
            assert!(packet.height_independent(true, SourceClass::SpendableNative, &coin));
            assert!(!packet.height_independent(false, SourceClass::SpendableNative, &coin));
            assert!(!packet.height_independent(true, SourceClass::EarnedServiceIncome, &coin));
            let mut coinbase = coin.clone();
            coinbase.is_coinbase = true;
            assert!(!packet.height_independent(true, SourceClass::SpendableNative, &coinbase));
            let bound = encode(&coin, true);
            assert_eq!(bound, encode(&moved, true));
            assert_ne!(bound, old);
            let mut repriced = moved.clone();
            repriced.amount += 1;
            assert_ne!(bound, encode(&repriced, true));
            repriced = moved.clone();
            repriced.script_public_key = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&h(8).as_bytes());
            assert_ne!(bound, encode(&repriced, true));
            assert_ne!(bound, packet.encode(&config, worker, point(8), &moved, cap, &tx, true).unwrap());
            assert_ne!(bound, packet.encode(&config, worker, from, &moved, cap + 1, &tx, true).unwrap());
            assert_ne!(bound, packet.encode(&config, h(21), from, &moved, cap, &tx, true).unwrap());
        }
        // The V3 lease keeps a V2 Job. Only ordinary, non-coinbase
        // carriers can move confirmation score on the replacement branch.
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        params.palw_resident_service_v3 = Some(u64::MAX);
        assert!(!uses_intake_clock(&params));
        params.palw_resident_service_v3 = Some(100);
        let candidate_clock = uses_intake_clock(&params);
        lease_row.lease.version = CycleLeaseV1::RESIDENT;
        for packet in [ResidentPacket::Lease(&lease_row), ResidentPacket::Job(&job_row)] {
            assert!(packet.height_independent(candidate_clock, SourceClass::SpendableNative, &coin));
            assert!(!packet.height_independent(candidate_clock, SourceClass::EarnedServiceIncome, &coin));
        }
        lease_row.lease.version = 1;
        job_row.offer.version = 1;
        job_row.offer.review = None;
        for packet in [ResidentPacket::Lease(&lease_row), ResidentPacket::Job(&job_row)] {
            assert!(!packet.height_independent(true, SourceClass::SpendableNative, &coin));
        }
    }
}
