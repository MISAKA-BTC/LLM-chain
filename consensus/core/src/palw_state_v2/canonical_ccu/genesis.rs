//! Authenticated work terms for classes already installed by genesis.
//! These are not MAD2 ballots. In particular they never populate a proposal,
//! a YES index, a voter reward, or a registered creator.
use super::*;
use crate::{
    palw_canonical_ccu_v1::{ModelWorkProfileV1, digest},
    palw_tb1::mad2_admission::registration::{active_kernel, hex64_registration_ref},
    palw_tir_container_v1::palw_tir_bound_container_v1,
};

const GENESIS: &[u8] = b"CanonicalCCU/v1/genesis-work/";
fn genesis_key(model: Hash64) -> Vec<u8> {
    [GENESIS, model.as_byte_slice()].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct GenesisWorkV1 {
    pub activation_daa: u64,
    pub profile: Hash64,
    pub model: ModelWorkProfileV1,
    pub meter: CanonicalMeterPolicyV1,
    pub container_root: Hash64,
    pub registration: Hash64,
    pub program_disclosure: Vec<u8>,
}

impl GenesisWorkV1 {
    /// Domain-separated reference occupying the accepted-model field of a
    /// signed Job. Never interpreted as a block containing an approval.
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/CanonicalCCU/genesis-work/v1", self)
    }

    fn check_shape(&self) -> io::Result<()> {
        if matches!(self.activation_daa, 0 | u64::MAX)
            || [self.profile, self.container_root, self.registration].contains(&Hash64::default())
            || self.program_disclosure.is_empty()
            || self.program_disclosure.len() > crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES
        {
            return Err(invalid("invalid genesis work domain or disclosure length"));
        }
        if self.registration
            != hex64_registration_ref(self.model.model, self.model.artifact, self.container_root, &self.program_disclosure)
        {
            return Err(invalid("genesis work registration differs from its disclosure"));
        }
        self.model.validate(&self.meter)
    }

    pub(super) fn check_profile(&self, profile: &FastFinalProfileV1) -> io::Result<()> {
        self.check_shape()?;
        if self.profile != profile.id()
            || self.model.network != profile.network
            || !profile.permits_job_class(self.model.model)
            || Some(self.meter) != profile.meter
            || !profile.active_at(self.activation_daa)
        {
            return Err(invalid("genesis work differs from the original profile"));
        }
        Ok(())
    }

    fn check_registered(&self, state: &PalwChainStateV2) -> io::Result<RegisteredDecoder> {
        self.check_shape()?;
        let m = &self.model;
        let record = state.tir_class_v1(&m.model).ok_or_else(|| invalid("missing genesis TIR"))?;
        if state.class(&m.model).is_none_or(|r| r.artifact_root != m.artifact || r.registrant_bond.is_some())
            || record.prim_set_id != self.meter.primitive_set
            || record.tokenizer_id != m.tokenizer
            || state.common_admission_decision(self.id()).is_some()
        {
            return Err(invalid("genesis work does not open its registered class and container"));
        }
        let decoder = registered_decoder(state, m, &self.program_disclosure)?;
        if m.maximum.positions()? > decoder.max_positions || m.maximum.generated_tokens > decoder.spec.max_new_tokens {
            return Err(invalid("genesis work exceeds registered decoder limits"));
        }
        m.check_program(&self.meter, record.program.as_ref())?;
        Ok(decoder)
    }

    // Market migration and authenticated container publication can finish after the
    // fence. Neither one can make an earlier Job eligible retroactively.
    pub(in crate::palw_state_v2) fn bound_at(&self, state: &PalwChainStateV2, daa: u64) -> bool {
        let m = &self.model;
        let genesis: Option<Hash64> = state
            .kernel_route
            .as_ref()
            .and_then(|r| r.aux_row(TABLE, &super::super::qf1_terminal_court::key(b'z', m.model.as_byte_slice())));
        self.activation_daa <= daa
            && genesis == Some(m.artifact)
            && palw_tir_bound_container_v1(state, m.model)
                .is_some_and(|c| c.bound_daa <= daa && c.container_root == self.container_root)
    }

    fn matches_container(&self, root: Hash64, leaves: u64, expected_leaves: u32) -> bool {
        root == self.container_root && leaves == u64::from(expected_leaves)
    }

    pub(super) fn check_selected(&self, state: &PalwChainStateV2) -> io::Result<RegisteredDecoder> {
        let decoder = self.check_registered(state)?;
        if state.last_point().is_none_or(|p| !self.bound_at(state, p.daa_score))
            || palw_tir_bound_container_v1(state, self.model.model)
                .is_none_or(|c| c.inner_leaf_count != u64::from(decoder.spec.inventory_leaves))
        {
            return Err(invalid("genesis work lacks its selected market or matching container"));
        }
        Ok(decoder)
    }
}

impl Params {
    /// No runtime or CLI override. Network presets must supply the exact
    /// ordered subset of their authenticated genesis TIR classes.
    pub fn check_genesis_work_schedule(&self) -> io::Result<()> {
        let Some(rows) = &self.palw_genesis_work_v1 else { return Ok(()) };
        let at = self.palw_resident_service_v3.ok_or_else(|| invalid("missing genesis work fence"))?;
        let profile = self.palw_fast_final600_at(at).ok_or_else(|| invalid("missing genesis work profile"))?;
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.palw_consensus_mode else {
            return Err(invalid("genesis work requires native consensus"));
        };
        if !self.autonomous_model_governance_at(at)
            || !self.resident_service_v3_active_at(at)
            || !self.palw_current_protocol_active_at(at)
            || !self.palw_common_admission_active_at(at)
            || self.palw_tir_container_identity_v1_fence().is_none_or(|f| !f.is_active(at))
            || rows.is_empty()
            || rows.len() > bundle.genesis_objects.len()
            || rows.windows(2).any(|pair| pair[0].model.model >= pair[1].model.model)
        {
            return Err(invalid("invalid genesis work list or activation"));
        }
        let fence = self
            .palw_tir_v1_fence()
            .filter(|f| f.activation.is_active(at))
            .ok_or_else(|| invalid("genesis work has no active TIR rules"))?;
        let mut bytes = 0u64;
        for row in rows.iter() {
            row.check_profile(&profile)?;
            let m = &row.model;
            if row.activation_daa != at
                || Some(m.kernel_contract) != active_kernel(self, at)
                || fence.prim_set_id != row.meter.primitive_set
            {
                return Err(invalid("genesis work differs from the adopted TIR rules"));
            }
            let mut candidates = bundle.genesis_objects.iter().filter_map(|object| match object {
                PalwConsensusObjectV2::ClassRegisteredTirV1 { class_id, artifact_root, admission, .. } if *class_id == m.model => {
                    Some((artifact_root, admission))
                }
                _ => None,
            });
            let (artifact, admission) = candidates.next().ok_or_else(|| invalid("paid model is not a genesis TIR class"))?;
            if candidates.next().is_some()
                || m.artifact != *artifact
                || m.tokenizer != admission.class.tokenizer_id
                || admission.class.class_id(artifact) != m.model
                || admission.registrant_bond != palw_genesis_registrant_bond_v1()
                || !admission.signature.is_empty()
            {
                return Err(invalid("ambiguous or mismatched genesis class"));
            }
            bytes = bytes.checked_add(borsh::object_length(row)? as u64).ok_or_else(|| invalid("genesis work size overflow"))?;
            if bytes > profile.max_payload_bytes {
                return Err(invalid("genesis work disclosure exceeds bootstrap envelope"));
            }
            m.check_program(&row.meter, &admission.class.program)?;
            let (layout, base, frame) = crate::palw_tb1::mad2_admission::registration::split_hex64_program(&row.program_disclosure)
                .ok_or_else(|| invalid("genesis decoder disclosure is not framed"))?;
            let mut reader = NativeWireReaderV1::new(layout, layout.len() as u64);
            let shape = crate::palw_tir_class_v1::PalwTirLayoutV1::scan_native_wire_v1(&mut reader)?;
            if reader.remaining() != 0 || shape.heap > self.max_block_mass || layout != borsh::to_vec(&admission.class.layout)? {
                return Err(invalid("genesis layout differs from the registered class"));
            }
            let decoder = DecoderSpec::open_registered(&m.descriptor.as_bytes(), base, frame, m.model, m.artifact, &admission.class)
                .map_err(io::Error::other)?;
            if m.maximum.positions()? > decoder.max_positions || m.maximum.generated_tokens > decoder.spec.max_new_tokens {
                return Err(invalid("genesis decoder has insufficient capacity"));
            }
        }
        Ok(())
    }
}

pub(in crate::palw_state_v2) fn activate(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let Some(rows) = builder.extras.genesis_work_v1.clone() else { return Ok(()) };
    let cut = rows.first().ok_or(INVALID)?.activation_daa;
    if point.daa_score < cut || parent.last_point().is_some_and(|p| p.daa_score >= cut) {
        return Ok(());
    }
    let models = builder.extras.autonomous_genesis_models.clone().ok_or(INVALID)?;
    for row in rows.iter() {
        let id = row.model.model;
        if row.activation_daa != cut
            || !models.contains(&(id, row.model.artifact))
            || builder.state.genesis_work(id).map_err(|_| INVALID)?.is_some()
        {
            return Err(INVALID);
        }
        row.check_registered(&builder.state).map_err(|_| INVALID)?;
        builder.write_kernel_row_encoded_v1(TABLE, &genesis_key(id), Some(row))?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Called after ordinary tag-175 opening and signature verification.
    /// Before the adopted cut, the historic binding rules remain unchanged.
    pub(in crate::palw_state_v2) fn check_genesis_binding(
        &self,
        model: Hash64,
        root: Hash64,
        leaves: u64,
        daa: u64,
        scheduled: Option<&[GenesisWorkV1]>,
    ) -> Result<(), PalwStateV2Error> {
        let Some(rows) = scheduled else { return Ok(()) };
        let Ok(i) = rows.binary_search_by_key(&model, |r| r.model.model) else { return Ok(()) };
        let row = &rows[i];
        if daa < row.activation_daa {
            return Ok(());
        }
        let decoder = row.check_registered(self).map_err(|_| INVALID)?;
        if !row.matches_container(root, leaves, decoder.spec.inventory_leaves) {
            return Err(PalwStateV2Error::ImmutableModelUpdate("container differs from the pinned genesis work"));
        }
        Ok(())
    }

    pub fn genesis_work(&self, model: Hash64) -> io::Result<Option<GenesisWorkV1>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, genesis_key(model)))) else {
            return Ok(None);
        };
        let row: GenesisWorkV1 = borsh::from_slice(raw)?;
        row.check_shape()?;
        if row.model.model != model {
            return Err(invalid("genesis model key mismatch"));
        }
        Ok(Some(row))
    }

    /// Compare the entire retained subset with the network configuration.
    /// A post-cut import cannot omit an entry or append an unsigned one.
    pub fn check_genesis_work_history(&self, params: &Params) -> io::Result<()> {
        self.check_market_fee_history(params)?;
        if let Some(catalog) = params.initial_paid_catalog() {
            self.check_initial_paid_history(&catalog)?;
            if params.prebound_paid_fleet() {
                for (model, root) in catalog {
                    let expected = params.isolated_genesis_model(model).ok_or_else(|| invalid("missing initial model"))?;
                    if expected.artifact != root || palw_tir_bound_container_v1(self, model).is_none_or(|row| {
                        row.bound_daa != 0 || row.container_root != expected.container || row.inner_leaf_count != expected.leaves
                    }) {
                        return Err(invalid("missing or changed initial model binding"));
                    }
                }
            }
        }
        if let Some(models) = params.autonomous_genesis_models() {
            let point = self.last_point().ok_or_else(|| invalid("missing Genesis registry checkpoint"))?;
            let active = params.autonomous_model_governance_at(point.daa_score);
            self.check_genesis_market_history(&models, active)?;
            let exec = params.first_exec_schedule().ok_or_else(|| invalid("missing original first EXEC schedule"))?;
            if !exec.exec_state_matches(point.daa_score, self) {
                return Err(invalid("checkpoint differs from original first EXEC schedule"));
            }
        }
        let expected = params
            .palw_genesis_work_v1
            .as_deref()
            .filter(|_| self.last_point().is_some_and(|p| params.resident_service_v3_active_at(p.daa_score)));
        let mut rows = expected.into_iter().flatten();
        if let Some(route) = &self.kernel_route {
            for ((table, k), raw) in route.aux.range((TABLE, GENESIS.to_vec())..) {
                if *table != TABLE || !k.starts_with(GENESIS) {
                    break;
                }
                let approved = rows.next().ok_or_else(|| invalid("unexpected genesis work row"))?;
                if *k != genesis_key(approved.model.model) || *raw != borsh::to_vec(approved)? {
                    return Err(invalid("restored work differs from the adopted genesis inventory"));
                }
                let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                    return Err(invalid("restored genesis work without a native catalog"));
                };
                let model = approved.model.model;
                if !bundle.is_genesis_model_registration(self, &params.genesis, model, approved.model.artifact).map_err(invalid)? {
                    return Err(invalid("genesis work is not backed by the original class"));
                }
                let decoder = approved.check_registered(self)?;
                if let Some(c) = palw_tir_bound_container_v1(self, model)
                    && (self.last_point().is_none_or(|p| c.bound_daa > p.daa_score)
                        || (c.bound_daa >= approved.activation_daa
                            && !approved.matches_container(c.container_root, c.inner_leaf_count, decoder.spec.inventory_leaves)))
                {
                    return Err(invalid("restored genesis work contradicts the selected binding"));
                }
            }
        }
        if rows.next().is_some() {
            return Err(invalid("missing genesis work row"));
        }
        Ok(())
    }

    /// Resolve unsigned arithmetic inputs through the same eligibility and
    /// selected disclosure as a new Job. No ballot or reward is synthesized.
    pub fn genesis_meter_source(
        &self,
        params: &Params,
        model: Hash64,
        disclosure: &[u8],
    ) -> io::Result<Option<(GenesisWorkV1, RegisteredDecoder)>> {
        let Some(row) = self.genesis_work(model)? else { return Ok(None) };
        let daa = self.last_point().ok_or_else(|| invalid("missing selected meter point"))?.daa_score;
        if row.program_disclosure != disclosure || self.verified_model_work(params, model, row.id(), daa)?.is_none() {
            return Err(invalid("inactive genesis meter or mismatched decoder disclosure"));
        }
        let decoder = registered_decoder(self, &row.model, disclosure)?;
        Ok(Some((row, decoder)))
    }

    pub(crate) fn effective_paid_model_is(
        &self,
        model: Hash64,
        accepted: Hash64,
        descriptor: Hash64,
        daa: u64,
        cut: Option<u64>,
    ) -> bool {
        match self.genesis_work_for_intake(model, accepted, descriptor, daa) {
            Err(_) => false,
            Ok(Some(_)) => self.model_mining_authorized_at_cut(model, daa, cut),
            Ok(None) => self
                .effective_admission_receipt_at_cut(model, daa, cut)
                .is_some_and(|(block, vote)| block == accepted && vote.yes && vote.proposal.descriptor == descriptor),
        }
    }

    pub(crate) fn genesis_work_for_intake(
        &self,
        model: Hash64,
        accepted: Hash64,
        descriptor: Hash64,
        daa: u64,
    ) -> io::Result<Option<GenesisWorkV1>> {
        let Some(row) = self.genesis_work(model)? else { return Ok(None) };
        if !row.bound_at(self, daa)
            || row.id() != accepted
            || row.model.descriptor != descriptor
            || self.common_admission_decision(accepted).is_some()
        {
            return Err(invalid("Job changes its genesis work reference"));
        }
        Ok(Some(row))
    }
}

pub(super) fn is_row(k: &[u8]) -> bool {
    k.starts_with(GENESIS)
}
pub(super) fn decode(k: &[u8], raw: &[u8]) -> io::Result<GenesisWorkV1> {
    let row: GenesisWorkV1 = borsh::from_slice(raw)?;
    row.check_shape()?;
    if k != genesis_key(row.model.model) {
        return Err(invalid("genesis work model mismatch"));
    }
    Ok(row)
}
pub(super) fn scan<R: io::Read>(k: &[u8], reader: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.len() != GENESIS.len() + 64 {
        return Err(invalid("malformed genesis work key"));
    }
    GenesisWorkV1::scan_native_wire_v1(reader)
}
crate::palw_native_resource_v1::native_struct!(GenesisWorkV1;activation_daa,profile,model,meter,container_root,registration,program_disclosure);
crate::palw_native_resource_v1::wire::wire_struct!(GenesisWorkV1;u64,Hash64,ModelWorkProfileV1,CanonicalMeterPolicyV1,Hash64,Hash64,Vec<u8>);

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture() -> (GenesisWorkV1, FastFinalProfileV1, Vec<u8>) {
        let (model, meter, program) = crate::palw_canonical_ccu_v1::genesis_work_fixture();
        let mut p = crate::palw_fast_final600::test_native_profile();
        p.network = model.network;
        p.job_class = model.model;
        p.meter = Some(meter);
        let economics = p.economics.as_mut().unwrap();
        economics.meter = meter.id();
        economics.reference_job = meter.reference_job_id();
        economics.work_unit = meter.work_unit;
        let root = Hash64::from_u64_word(702);
        let registration = hex64_registration_ref(model.model, model.artifact, root, &program);
        (
            GenesisWorkV1 {
                activation_daa: 100,
                profile: p.id(),
                model,
                meter,
                container_root: root,
                registration,
                program_disclosure: program.clone(),
            },
            p,
            program,
        )
    }

    #[test]
    fn genesis_commitment_covers_meter_container_disclosure_and_fence() {
        let (r, p, program) = fixture();
        r.check_profile(&p).unwrap();
        r.model.check_program(&r.meter, &program).unwrap();
        let mut changed = r.clone();
        changed.model.w_max += 1;
        assert_ne!(r.id(), changed.id());
        assert!(changed.model.check_program(&r.meter, &program).is_err());
        changed = r.clone();
        changed.activation_daa += 1;
        assert_ne!(r.id(), changed.id());
        changed.container_root = Hash64::from_u64_word(703);
        assert!(changed.check_shape().is_err());
        changed = r.clone();
        changed.program_disclosure.push(0);
        assert!(changed.check_shape().is_err());
        let mut foreign = p;
        foreign.network = Hash64::from_u64_word(704);
        assert!(r.check_profile(&foreign).is_err());
    }

    #[test]
    fn native_row_roundtrips_without_granting_a_vote_or_eligibility() {
        let (r, p, _) = fixture();
        let model = r.model.model;
        let key = genesis_key(model);
        let mut bytes = borsh::to_vec(&r).unwrap();
        assert_eq!(decode(&key, &bytes).unwrap(), r);
        assert!(decode(&genesis_key(r.model.artifact), &bytes).is_err());
        let mut reader = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        super::super::scan_row(&key, &mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        bytes.push(0);
        assert!(decode(&key, &bytes).is_err());
        bytes.pop();
        let (_, mut state, _, _) = crate::palw_state_v2::fast_cycle::tests::fixture();
        let mut params = crate::config::params::MAINNET_PARAMS;
        assert!(state.check_genesis_work_history(&params).is_ok());
        params.palw_genesis_work_v1 = Some(std::sync::Arc::new(vec![r.clone()]));
        assert!(params.check_genesis_work_schedule().is_err());
        params.palw_fast_final600 = Some(p);
        params.palw_resident_service_v3 = Some(100);
        assert!(params.resident_service_v3_active_at(120));
        assert!(state.check_genesis_work_history(&params).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), bytes);
        assert_eq!(state.genesis_work(model).unwrap(), Some(r.clone()));
        assert!(state.common_admission_decision(r.id()).is_none());
        assert!(state.check_genesis_work_history(&params).is_err());
        assert!(state.check_genesis_work_history(&crate::config::params::MAINNET_PARAMS).is_err());
        for daa in [99, 100, 120] {
            assert!(!state.effective_paid_model_is(model, r.id(), r.model.descriptor, daa, Some(100)));
            assert!(state.verified_model_work(&params, model, r.id(), daa).unwrap().is_none());
        }
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;
    #[test]
    fn genesis_delta_requires_first_crossing_even_on_a_daa_jump() {
        let (r, _, _) = super::tests::fixture();
        let p = |daa| PalwBlockContextV2 { block: Hash64::from_u64_word(daa), daa_score: daa, blue_score: daa, subsidy: 0 };
        let make = |before, after| PalwStateDeltaV2 {
            point: p(after),
            entries: vec![
                PalwDeltaEntryV2::KernelRouteRow {
                    table: TABLE,
                    key: genesis_key(r.model.model),
                    old: None,
                    new: Some(borsh::to_vec(&r).unwrap()),
                },
                PalwDeltaEntryV2::LastPoint { old: Some(p(before)), new: Some(p(after)) },
            ],
        };
        super::super::check_delta(&make(99, 103)).unwrap();
        for (a, b) in [(98, 99), (100, 101), (103, 104)] {
            assert!(super::super::check_delta(&make(a, b)).is_err());
        }
        let mut d = make(99, 103);
        d.entries.pop();
        assert!(super::super::check_delta(&d).is_err());
        assert!(r.matches_container(r.container_root, 17, 17));
        assert!(!r.matches_container(Hash64::from_u64_word(97), 17, 17));
        assert!(!r.matches_container(r.container_root, 16, 17));
    }
}
