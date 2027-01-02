//! The common carrier profile projects one authenticated native block and its
//! selected-prefix state. Each factory instance owns its own reader.
use super::Consensus;
use crate::model::services::reachability::ReachabilityService;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    errors::consensus::ConsensusError,
    palw_exec_v2::{PalwExecSubtypeV2, PalwExecV2Envelope},
    palw_execution_lane_v1::palw_execution_round_v1,
    palw_native_resource_v1::{NativeChainStateV1, NativeDecodeErrorV1},
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as Fault,
    palw_state_v2::{
        PalwBondStatusV2,
        exec_carrier::{CarrierHistory, InclusionWindow, LookupError, NativeCarrierAuthority, ReservationChange, control},
    },
    palw_unified_carrier_and_eligibility_v1::{UnifiedCarrierKindV1 as Kind, UnifiedCarrierV1, schedule::*},
    pow_layer0::*,
    pq_accounts::auth_limits::recheck_exec_signature,
};
use kaspa_consensus_core::palw_tb1::carriage_block;
use sha3::{Digest, Sha3_256};
use std::{
    io,
    sync::{Arc, Weak},
};

pub(super) struct NativeHistory<'a>(pub Weak<Consensus>, pub Option<(Hash64, &'a Block)>);

fn missing<T>(_: T) -> LookupError {
    LookupError::Local(Fault::HistoryUnavailable)
}

fn packet_error(e: io::Error) -> LookupError {
    match e.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => LookupError::Invalid("invalid SCHEDULE control input"),
        _ => missing(e),
    }
}

fn header_id(block: Hash64) -> [u8; 32] {
    Sha3_256::new().chain_update(b"MISAKA/PALW/common-carrier/header/v1").chain_update(block.as_byte_slice()).finalize().into()
}

fn check_tb1_commitment(projected: bool, bytes: &[u8]) -> Result<(), LookupError> {
    if projected && bytes.is_empty() {
        return Ok(());
    }
    carriage_block::decode(bytes).map(|_| ()).map_err(packet_error)
}

fn common_lane(algo: u8, check_control: impl FnOnce() -> Result<(), LookupError>) -> Result<Kind, LookupError> {
    Ok(match algo {
        POW_ALGO_ID_HEARTBEAT_V1 => Kind::Heartbeat,
        POW_ALGO_ID_PALW_COMMITTED_V2 | POW_ALGO_ID_PALW_EXEC_V3 => Kind::RealAttempt,
        POW_ALGO_ID_KHEAVYHASH | POW_ALGO_ID_ARGON2ID | POW_ALGO_ID_BLAKE2B_SHA3 => Kind::BaseBlock,
        POW_ALGO_ID_PALW_ROUND_V1 => Kind::ExecCarrier,
        POW_ALGO_ID_TB1_CONTROL_V1 => {
            check_control()?;
            Kind::Tb1Control
        }
        _ => return Err(LookupError::Invalid("unsupported common carrier native lane")),
    })
}

impl NativeHistory<'_> {
    fn native(&self) -> Result<Arc<Consensus>, LookupError> {
        self.0.upgrade().ok_or_else(|| missing(()))
    }

    fn calendar<'a>(c:&Consensus,parent:Hash64,policy:&'a SchedulePolicy)
        -> Result<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::reserved::Effective<'a>,LookupError> {
        if !c.config.params.palw_tb1_carriage.is_some_and(|r|r.reserved_control()) {
            return Ok(policy.base_calendar());
        }
        let state=Self::state(c,parent)?;
        state.check_control_checkpoint(&c.config.params).map_err(packet_error)?;
        state.tb1_effective_schedule(policy).map_err(packet_error)
    }

    fn state(c: &Consensus, parent: Hash64) -> Result<NativeChainStateV1, LookupError> {
        use crate::pipeline::virtual_processor::PalwWeighFaultV2;
        let state = c.virtual_processor.palw_candidate_state_v2_checked(parent).map_err(|e| {
            LookupError::Local(match e {
                PalwWeighFaultV2::NoOpinion => Fault::HistoryUnavailable,
                PalwWeighFaultV2::NativeCapacityUnavailable => Fault::CapacityUnavailable,
                PalwWeighFaultV2::StoreUnreadable => Fault::StoreUnreadable,
            })
        })?;
        if state.last_point().is_none_or(|p| p.block != parent) {
            return Err(missing(()));
        }
        Ok(state)
    }

    fn body(&self, c: &Consensus, hash: Hash64) -> Result<Block, LookupError> {
        let body = if let Some((_, body)) = self.1.filter(|(_, b)| b.hash() == hash) {
            body.clone()
        } else {
            match c.get_block(hash) {
                Ok(b) => b,
                Err(ConsensusError::BlockNotFound(_)) => return Err(missing(hash)),
                Err(_) => return Err(LookupError::Local(Fault::StoreUnreadable)),
            }
        };
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&body, hash).map_err(|e| match e {
            NativeDecodeErrorV1::Decode(_) => LookupError::Local(Fault::StoreUnreadable),
            NativeDecodeErrorV1::Resource(_) => LookupError::Local(Fault::CapacityUnavailable),
        })?;
        if body.transactions.iter().any(|tx| !tx.id_is_current()) {
            return Err(LookupError::Local(Fault::StoreUnreadable));
        }
        // Also verify bytes omitted from the native transaction Merkle root.
        let h = &body.header;
        if if h.version >= kaspa_consensus_core::constants::EVM_HEADER_VERSION
            && (!c.config.params.isolated_gc2_profile_at(h.daa_score).is_some_and(|p| p.exec_annex_at(h.daa_score))
                || h.daa_score >= c.config.params.evm_activation_daa_score)
        {
            h.evm_payload_hash != kaspa_consensus_core::evm::payload_hash_of_bytes(&body.evm_payload.payload_bytes())
        } else {
            !body.evm_payload.is_empty() || h.evm_payload_hash != Hash64::default() || h.evm_commitment_root != Hash64::default()
        } {
            return Err(LookupError::Local(Fault::StoreUnreadable));
        }
        Ok(body)
    }

    fn signed(c: &Consensus, body: &Block, physical_parent: Hash64) -> Result<(PalwExecV2Envelope, u64, u16), LookupError> {
        let h = &body.header;
        let e = PalwExecV2Envelope::decode(&h.palw_commitment).map_err(|_| LookupError::Invalid("expected signed PXE2 carrier"))?;
        let params = &c.config.params;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        e.validate_stateless(
            network,
            kaspa_consensus_core::hashing::header::pre_pow_hash_64(h),
            h.hash_merkle_root,
            h.timestamp,
            h.nonce,
            params.genesis.timestamp,
            |k, m, s, ctx| recheck_exec_signature(|| kaspa_txscript::verify_mldsa87_with_context(k, m, s, ctx).unwrap_or(false)),
        )
        .map_err(|_| LookupError::Invalid("invalid signed PXE2 carrier"))?;
        let state = Self::state(c, physical_parent)?;
        if e.anchor != physical_parent
            || state.bond(&e.executor_bond).is_none_or(|b| b.status != PalwBondStatusV2::Active || b.pubkey != e.pubkey)
        {
            return Err(LookupError::Invalid("PXE2 signer differs from selected bond"));
        }
        let (round, index) = match e.subtype {
            PalwExecSubtypeV2::Tx => {
                let p = e.tx_permit.ok_or(LookupError::Invalid("missing signed EXEC permit"))?;
                (p.round, p.permit_index)
            }
            PalwExecSubtypeV2::Slice => (palw_execution_round_v1(h.timestamp, params.genesis.timestamp), 0),
        };
        Ok((e, round, index))
    }

    fn coords(c: &Consensus, round: u64, policy: &SchedulePolicy) -> Result<(u64, u16), LookupError> {
        let slot = policy
            .exec_round_slot(c.config.params.genesis.timestamp, round)
            .ok_or(LookupError::Invalid("signed round outside native clock"))?;
        Ok((slot, 0))
    }
}

impl NativeCarrierAuthority for NativeHistory<'_> {
    type Error = LookupError;
    fn template_window(&self, parent: Hash64, _: u64, policy: &SchedulePolicy) -> Result<InclusionWindow, Fault> {
        let c = self.0.upgrade().ok_or(Fault::HistoryUnavailable)?;
        let elapsed = c.virtual_processor.exec_rate_clock_ms(parent, policy).map_err(|e| match e {
            LookupError::Local(f) => f,
            _ => Fault::HistoryUnavailable,
        })?;
        let calendar=Self::calendar(&c,parent,policy).map_err(|_|Fault::HistoryUnavailable)?;
        Ok(InclusionWindow { accepting_slot: calendar.control_slot(elapsed).ok_or(Fault::HistoryUnavailable)?, rate_clock_ms: elapsed })
    }

    fn additional_control(&self,parent:Hash64,elapsed:u64,policy:&SchedulePolicy)->Result<Option<u64>,LookupError>{
        let c=self.native()?;
        let calendar=Self::calendar(&c,parent,policy)?;
        Ok(calendar.control_slot(elapsed).filter(|&k|calendar.owner(k).is_some()))
    }

    fn eligible_schedule_slots(
        &self,
        parent: Hash64,
        freeze: &ScheduleFreeze,
        policy: &SchedulePolicy,
    ) -> Result<Vec<u64>, LookupError> {
        let c = self.native()?;
        let state = Self::state(&c, parent)?;
        c.virtual_processor
            .with_carrier_history(&state, |view| control::eligible_slots(view, parent, &state, freeze, policy))
            .map_err(packet_error)
    }

    fn verify_carrier(
        &self,
        accepting_parent: Hash64,
        hash: Hash64,
        policy: &SchedulePolicy,
    ) -> Result<(UnifiedCarrierV1, Vec<ReservationChange>), LookupError> {
        let c = self.native()?;
        let body = self.body(&c, hash)?;
        let parent = self.selected_parent(hash)?;
        let elapsed = c.virtual_processor.exec_rate_clock_ms(parent, policy)?;
        let kind = common_lane(body.header.pow_algo_id, || {
            // Templates are projected before the time votes are available.
            // Stored blocks always require the native proof. Signature,
            // funding and actual fold checks stay with the GC2 reader.
            let params = &c.config.params;
            let h = &body.header;
            if !params.palw_tb1_carriage.is_some_and(|r| r.per_edge())
                || params.palw_active_exec_schedule_at(h.daa_score).as_ref() != Some(policy)
                || parent != accepting_parent || h.gc2_extension.security_parent != parent
                || !body.evm_payload.is_empty()
            {
                return Err(LookupError::Invalid("wrong TB1 carrier scope or schedule"));
            }
            let projected = self.1.is_some_and(|(anchor, block)| anchor == parent && block.hash() == hash);
            check_tb1_commitment(projected, &h.palw_commitment)?;
            let state = Self::state(&c, parent)?;
            carriage_block::projected_control(params, &state, h, &body.transactions).map_err(packet_error)?;
            Ok(())
        })?;
        if matches!(kind, Kind::Heartbeat | Kind::BaseBlock) {
            let floor = c.virtual_processor.tx_recovery_earliest(parent, body.header.daa_score, policy, elapsed)?;
            if body.header.timestamp < floor {
                return Err(LookupError::Invalid("recovery carrier before authenticated idle or cooldown boundary"));
            }
        }
        let calendar=Self::calendar(&c,accepting_parent,policy)?;
        let slot = if kind == Kind::ExecCarrier {
            let (_, round, index) = Self::signed(&c, &body, parent)?;
            let (slot, expected) = Self::coords(&c, round, policy)?;
            if !calendar.exec_slot(slot) || index != expected {
                return Err(LookupError::Invalid("PXE2 permit outside reserved EXEC slots"));
            }
            slot
        } else {
            if parent != accepting_parent {
                return Err(LookupError::Invalid("control carrier outside its selected prefix"));
            }
            let slot = calendar.control_slot(elapsed).ok_or(LookupError::Invalid("no admissible control slot"))?;
            if calendar.owner(slot).is_some() && kind!=Kind::Tb1Control {
                return Err(LookupError::Invalid("control opportunity already reserved for TB1"));
            }
            if calendar.next_control_timestamp(slot).is_none_or(|t| body.header.timestamp < t) {
                return Err(LookupError::Invalid("control timestamp does not open a successor slot"));
            }
            slot
        };
        let (bytes, flow) = policy
            .carrier_meter
            .measure(&body, &c.services.mass_calculator)
            .ok_or(LookupError::Invalid("common carrier charge overflow"))?;
        if kind == Kind::ExecCarrier && body.transactions.iter().any(control::is_control) {
            return Err(LookupError::Invalid("control change in EXEC carrier"));
        }
        Ok((
            UnifiedCarrierV1 {
                version: 1,
                network_id: policy.carrier_network,
                policy_generation: policy.generation,
                global_slot: slot,
                carrier_kind: kind,
                header_id: header_id(hash),
                rate_clock_ms: elapsed,
                payload_wire_bytes: bytes,
                payload_flow: flow,
            },
            Vec::new(),
        ))
    }
}

impl ScheduleSlotAuthority for NativeHistory<'_> {
    fn permit_coordinates(&self, parent: Hash64, anchor: Hash64, round: u64) -> Result<(u64, u16), LookupError> {
        let c = self.native()?;
        let daa = c.get_header(parent).map_err(missing)?.daa_score;
        let ancestor = if c.config.params.isolated_gc2_profile_at(daa).is_some_and(|p| p.exec_annex_at(daa)) {
            c.virtual_processor.gc2_is_chain_ancestor_checked_v1(anchor, parent).map_err(missing)?
        } else {
            c.services.reachability_service.try_is_chain_ancestor_of(anchor, parent).map_err(missing)?
        };
        if !ancestor {
            return Err(LookupError::Invalid("signed anchor outside selected prefix"));
        }
        let policy = c.config.params.palw_winner_schedule_policy().ok_or(LookupError::Invalid("absent common carrier policy"))?;
        Self::coords(&c, round, &policy)
    }
}

impl CarrierHistory for NativeHistory<'_> {
    fn candidate(
        &self,
        parent: Hash64,
        anchor: Hash64,
        block: &Block,
        policy: &SchedulePolicy,
    ) -> Result<kaspa_consensus_core::palw_state_v2::exec_carrier::AcceptedCarrier, LookupError> {
        use kaspa_consensus_core::palw_state_v2::exec_carrier::{CarrierSource, ChainCarrierReader};
        let scoped = ChainCarrierReader(NativeHistory(self.0.clone(), Some((anchor, block))));
        if block.header.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1 {
            scoped.merged(parent, block.hash(), policy)
        } else {
            if parent != anchor {
                return Err(LookupError::Invalid("control carrier differs from accepting prefix"));
            }
            scoped.control_candidate(parent, block.hash(), policy)
        }
    }
    fn selected_parent(&self, hash: Hash64) -> Result<Hash64, LookupError> {
        use crate::model::stores::ghostdag::GhostdagStoreReader;
        if let Some((parent, _)) = self.1.filter(|(_, body)| body.hash() == hash) {
            return Ok(parent);
        }
        let c = self.native()?;
        let h = c.get_header(hash).map_err(missing)?;
        if c.config.params.isolated_gc2_profile_at(h.daa_score).is_some_and(|p| p.exec_annex_at(h.daa_score)) {
            return Ok(h.gc2_extension.security_parent);
        }
        c.storage.ghostdag_store.get_selected_parent(hash).map_err(missing)
    }

    fn assignment_publication(
        &self,
        parent: Hash64,
        anchor: Hash64,
        round: u64,
        policy: &SchedulePolicy,
    ) -> Result<Option<(Hash64, PublishedSchedule)>, LookupError> {
        let c = self.native()?;
        let (slot, _) = self.permit_coordinates(parent, anchor, round)?;
        if !Self::calendar(&c,parent,policy)?.exec_slot(slot) {
            return Ok(None);
        }
        let state = Self::state(&c, anchor)?;
        if !state.has_schedule_anchor(policy.plan_anchor) {
            return Ok(None);
        }
        let plans = c
            .virtual_processor
            .with_carrier_history(&state, |view| SchedulePlan::read_all(view, policy, anchor))
            .map_err(packet_error)?;
        for plan in plans {
            let r = plan.round();
            let Some(v) = state.retained_schedule_slot(r.generation, r.round, slot, policy).map_err(packet_error)? else { continue };
            if !v.eligible {
                continue;
            }
            let Some(at) = state.schedule_certificate_block(r.generation, r.round).map_err(packet_error)? else { continue };
            let p = c.palw_schedule_publication(parent, anchor, v.freeze_block, at, r.generation, r.round).map_err(packet_error)?;
            return Ok(p.assignment_at(slot).map(|_| (at, p)));
        }
        Ok(None)
    }

    fn published_spend(
        &self,
        parent: Hash64,
        hash: Hash64,
        policy: &SchedulePolicy,
    ) -> Result<(PublishedSchedule, Hash64, ScheduledSpend), LookupError> {
        let c = self.native()?;
        let body = self.body(&c, hash)?;
        let anchor = self.selected_parent(hash)?;
        let (e, round, index) = Self::signed(&c, &body, anchor)?;
        let (certificate, p) =
            self.assignment_publication(parent, anchor, round, policy)?.ok_or(LookupError::Invalid("no signed EXEC assignment"))?;
        let (slot, expected) = Self::coords(&c, round, policy)?;
        let (work, purpose, producer) = p.assignment_at(slot).ok_or(LookupError::Invalid("unassigned EXEC slot"))?;
        let signed_purpose = match e.subtype {
            PalwExecSubtypeV2::Tx => ExecPurpose::Transactions,
            PalwExecSubtypeV2::Slice => ExecPurpose::Slice,
        };
        if producer != e.executor_bond || purpose != signed_purpose || index != expected {
            return Err(LookupError::Invalid("signed EXEC use differs from frozen assignment"));
        }
        let spend = ScheduledSpend {
            work,
            producer,
            slot,
            schedule_id: p.schedule_id(),
            signed_anchor: anchor,
            signed_round: round,
            permit_index: index,
            header: header_id(hash),
            purpose,
        };
        let expected = match purpose {
            ExecPurpose::Transactions => spend.tx_binding().map(|b| b.marker()),
            ExecPurpose::Slice => spend.slice_marker(),
        };
        let marker = body.transactions.first().ok_or(LookupError::Invalid("missing EXEC coinbase"))?;
        if expected.is_none()
            || c.services
                .coinbase_manager
                .palw_coinbase_commitment(&marker.payload)
                .map_err(|_| LookupError::Invalid("invalid EXEC coinbase"))?
                != expected
        {
            return Err(LookupError::Invalid("coinbase differs from signed EXEC assignment"));
        }
        Ok((p, certificate, spend))
    }
}

#[cfg(test)]
mod tb1_control_tests {
    use super::*;

    #[test]
    fn w12_common_lane_requires_the_selected_control_check() {
        let id = POW_ALGO_ID_TB1_CONTROL_V1;
        assert_eq!(common_lane(id, || Ok(())), Ok(Kind::Tb1Control));
        for fault in [LookupError::Invalid("scope"), LookupError::Local(Fault::HistoryUnavailable)] {
            assert_eq!(common_lane(id, || Err(fault.clone())), Err(fault));
        }
        for (id, kind) in [
            (POW_ALGO_ID_HEARTBEAT_V1, Kind::Heartbeat),
            (POW_ALGO_ID_PALW_COMMITTED_V2, Kind::RealAttempt),
            (POW_ALGO_ID_PALW_EXEC_V3, Kind::RealAttempt),
            (POW_ALGO_ID_KHEAVYHASH, Kind::BaseBlock),
            (POW_ALGO_ID_PALW_ROUND_V1, Kind::ExecCarrier),
        ] {
            assert_eq!(common_lane(id, || panic!("unrelated lane")), Ok(kind));
        }
        assert!(common_lane(u8::MAX, || Ok(())).is_err());
    }

    #[test]
    fn w12_unsigned_control_only_in_the_current_projection() {
        assert!(check_tb1_commitment(true, &[]).is_ok());
        assert!(check_tb1_commitment(false, &[]).is_err());
        let mut malformed = vec![0; carriage_block::BYTES];
        malformed[..8].copy_from_slice(carriage_block::MAGIC);
        for projected in [false, true] {
            assert!(check_tb1_commitment(projected, &malformed).is_err());
            assert!(check_tb1_commitment(projected, &malformed[..malformed.len()-1]).is_err());
        }
    }
}
