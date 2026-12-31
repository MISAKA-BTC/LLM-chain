//! Operator-local, selected-parent-pinned input for MAD2 enrollment, proposals, quorum decisions, funded EXEC closes, winning Originals, G14 and Final.
//! Opt in on a public heartbeat miner by setting MISAKA_HEARTBEAT_MAD2_PACKET
//! to a path in an operator-owned directory. Atomically install the reviewed heartbeat packet at that .json path. This is permission to mine those exact signed carriers
//! at the named parent. Remove it to withdraw the request. Replacing a stale request
//! requires a fresh, authorized packet. The adjacent .submitted-child file tracks the
//! mined child across restarts; its acceptance is checked against the native store.
//! A first committee submission additionally reserves the one-time intent in
//! testnet12-mad2-first-submit.json in the same operator directory.
mod first_submission;
use borsh::BorshDeserialize;
use first_submission::Enrollment;
use kaspa_consensus_core::{
    BlockHash, Hash64,
    block::BlockTemplate,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    config::{Config, params::Params},
    hashing::tx::hash,
    palw_tb1::mad2_admission::{
        AdmissionProposal, PROPOSAL_TAG,
        registration::{self, CANDIDATE_TAG, HEX64_TAG},
    },
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::Transaction,
};
use serde::Deserialize;
use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packet {
    selected_parent: BlockHash,
    // An RPC carriage proves its parent's state using the selected child's header.
    // Legacy offline packets already name the intended mining parent.
    template_parent: Option<BlockHash>,
    proposal_id: Hash64,
    descriptor: Hash64,
    generation: u64,
    deadline_exclusive: u64,
    commitment: Hash64,
    transaction_ids: Option<[Hash64; 2]>,
    transactions: [kaspa_rpc_core::RpcTransaction; 2],
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum SingleStage {
    Enrollment,
    Vote,
    Stop,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SinglePacket {
    stage: SingleStage,
    selected_parent: BlockHash,
    template_parent: BlockHash,
    marker: Hash64,
    deadline_exclusive: Option<u64>,
    transaction_id: Hash64,
    transaction: kaspa_rpc_core::RpcTransaction,
}

/// A signed CLI stage pinned to its reviewed source and mining parent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PaidPacket {
    genesis: Hash64,
    pinned_block: Hash64,
    source_parent: Hash64,
    g14_approval: Option<kaspa_consensus_core::palw_tb1::panel_reply_carrier::G14PacketTerms>,
    public_final: Option<kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms>,
    #[serde(default)]
    model_admission: Option<kaspa_consensus_core::palw_canonical_ccu_v1::admission::ModelAdmissionPacketTermsV1>,
    fresh_commitment: Option<Hash64>,
    transactions: Vec<kaspa_rpc_core::RpcTransaction>,
}

impl PaidPacket {
    fn into_local(self, params: &Params, daa: u64) -> io::Result<LocalMad2> {
        use kaspa_consensus_core::palw_tb1::{
            exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
            moe2_exec_close::BALLOT_PROGRAM_TAG,
            panel_payee,
            panel_policy::{MAX_ORIGINALS, public_panel_policy},
        };
        if self.genesis != params.genesis.hash
            || self.source_parent == self.pinned_block
            || !(2..=1 + MAX_ORIGINALS + 3).contains(&self.transactions.len())
        {
            return Err(io::Error::other("invalid public mining packet genesis, parent or carrier count"));
        }
        let transactions = self
            .transactions
            .into_iter()
            .map(Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| io::Error::other(e.to_string()))?;
        if transactions.len() > 5
            && (!transactions[0].payload.starts_with(EXEC_CLOSE_CARRIER_TAG)
                || self.public_final.is_some()
                || self.g14_approval.is_some())
        {
            return Err(io::Error::other("invalid carrier count for the signed mining stage"));
        }
        let mut inputs = std::collections::HashSet::new();
        for tx in &transactions {
            if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || tx.inputs.len() != 1
                || !inputs.insert(tx.inputs[0].previous_outpoint)
            {
                return Err(io::Error::other("mining packet requires distinct funded lifecycle carriers"));
            }
        }
        use kaspa_consensus_core::palw_tb1::qf1_original_carrier;
        if self.public_final.is_some() && self.g14_approval.is_some() {
            return Err(io::Error::other("conflicting mining stages"));
        }
        let has_canonical =
            transactions.iter().any(|tx| tx.payload.starts_with(kaspa_consensus_core::palw_canonical_ccu_v1::admission::TAG));
        if has_canonical != self.model_admission.is_some() {
            return Err(io::Error::other("canonical model mining packet requires its typed reviewed admission terms"));
        }
        let has_fresh = transactions.iter().any(|tx| tx.payload.starts_with(CANDIDATE_TAG));
        if has_fresh != self.fresh_commitment.is_some() {
            return Err(io::Error::other("fresh TIR disclosure requires its reviewed commitment"));
        }
        let (commitment, deadline) = if let Some(marker) = self.fresh_commitment {
            if self.model_admission.is_some()
                || self.public_final.is_some()
                || self.g14_approval.is_some()
                || self.source_parent == Hash64::default()
                || self.pinned_block == Hash64::default()
                || marker == Hash64::default()
            {
                return Err(io::Error::other("fresh TIR proposal conflicts with another stage or lacks reviewed scope"));
            }
            (marker, fresh_proposal(&transactions, params, daa)?.deadline_exclusive)
        } else if let Some(terms) = self.model_admission {
            if self.public_final.is_some() || self.g14_approval.is_some() {
                return Err(io::Error::other("canonical model mining packet conflicts with another stage"));
            }
            let proposal = terms.check_group(params, &transactions, daa)?;
            // The checked native template must reproduce this exact BFT opening
            // marker, authenticate the decoder and derive the model CCU itself.
            (terms.commitment, proposal.deadline_exclusive)
        } else if transactions[0].payload.starts_with(kaspa_consensus_core::palw_tb1::mad2_authority::TAG) {
            use kaspa_consensus_core::{
                palw_attempt_v2::palw_network_domain_v2_for,
                palw_tb1::{mad2_authority, mad2_first},
            };
            if self.public_final.is_some()
                || self.g14_approval.is_some()
                || transactions.len() != 2
                || mad2_authority::consent_outpoints(&transactions[1].payload).is_none()
            {
                return Err(io::Error::other("expected the committee enrollment and its funded bond consents"));
            }
            if params.palw_t12_model_authority.is_some_and(|f| daa >= f.activation_daa) {
                return Err(io::Error::other("first enrollment closed at the T12 authority boundary"));
            }
            let profile = mad2_first::carrier_profile(params, daa)
                .ok_or_else(|| io::Error::other("funded MAD2 profile is inactive or enrollment is closed"))?;
            let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(self.genesis));
            let (marker, policy, _) = mad2_authority::assigned_enrollment(&transactions, profile.admission_plan, domain.as_bytes())
                .ok_or_else(|| io::Error::other("enrollment differs from the public committee plan"))?;
            if policy != profile.policy_id || daa >= profile.service_until_exclusive {
                return Err(io::Error::other("funded MAD2 policy differs or service term expired"));
            }
            // The native template resolves the enrollment contract against its
            // selected parent and verifies UTXOs, reservations and owner signatures.
            (Hash64::from_bytes(marker), profile.service_until_exclusive)
        } else if let Some(terms) = self.public_final {
            terms.check_group(&transactions).map_err(io::Error::other)?;
            (terms.marker, terms.deadline_exclusive)
        } else if let Some(terms) = self.g14_approval {
            terms.check_group(&transactions)?;
            (terms.marker, terms.deadline_exclusive)
        } else if transactions[0].payload.starts_with(qf1_original_carrier::TAG) {
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(),
                Some(self.genesis),
            );
            qf1_original_carrier::winner_packet_terms(&chain.as_bytes(), &transactions).map_err(io::Error::other)?
        } else {
            let limit = if params.palw_tb1_panel_policy_at(daa).is_some() {
                usize::from(public_panel_policy(params, daa)?.max_originals)
            } else {
                1
            };
            let payload = &transactions[0].payload;
            let close = ExecCloseCarrier::decode(payload, limit, params.max_block_mass as usize)
                .map_err(|why| io::Error::other(format!("invalid funded EXEC close: {why:?}")))?;
            let (programs, payees) =
                transactions[1..].split_at(transactions[1..].partition_point(|tx| tx.payload.starts_with(BALLOT_PROGRAM_TAG)));
            if programs.is_empty()
                || programs.len() > close.registration_count().max(1)
                || payees.len() > 3
                || payees.iter().any(|tx| !tx.payload.starts_with(panel_payee::TAG))
            {
                return Err(io::Error::other("invalid EXEC program or Panel payment carrier"));
            }
            let commitment = Hash64::from_bytes(close.closure.commitment(self.pinned_block));
            let deadline = close.closure.round.release_from_daa;
            (commitment, deadline)
        };
        Ok(LocalMad2 {
            parent: self.pinned_block,
            reviewed_parent: self.source_parent,
            deadline,
            commitment,
            native_marker: false,
            resident_final: false,
            transactions,
        })
    }
}

/// PaidPacket already requires separate, single-input lifecycle carriers.
fn fresh_proposal(transactions: &[Transaction], params: &Params, daa: u64) -> io::Result<AdmissionProposal> {
    use kaspa_consensus_core::{mldsa87_primitives::MLDSA87_SIGNATURE_LEN, palw_state_v2::PalwConsensusObjectV2};
    let [first, second] = transactions else { return Err(io::Error::other("expected exactly two TIR proposal carriers")) };
    let body = first.payload.strip_prefix(PROPOSAL_TAG).ok_or_else(|| io::Error::other("missing paid MAD2 proposal"))?;
    let proposal = AdmissionProposal::try_from_slice(body)?;
    let bytes = second.payload.strip_prefix(CANDIDATE_TAG).ok_or_else(|| io::Error::other("missing TIR disclosure"))?;
    if transactions.iter().any(|tx| !tx.id_is_current() || tx.inputs.first().is_none_or(|i| i.signature_script.is_empty()))
        || !params.palw_common_admission_active_at(daa)
        || params.public_model_profile_at(daa).is_some_and(|profile| profile.policy_id != proposal.policy)
        || daa >= proposal.deadline_exclusive
        || proposal.deadline_exclusive == u64::MAX
    {
        return Err(io::Error::other("invalid TIR proposal funding, policy or deadline"));
    }
    let kernel = registration::active_kernel(params, daa).ok_or_else(|| io::Error::other("inactive TIR kernel"))?;
    let object =
        registration::decode_candidate(bytes, params).ok_or_else(|| io::Error::other("invalid MAD2 TIR registration disclosure"))?;
    // The selected-state native marker also requires the active registrant bond,
    // its valid signature, the current committee term and technical preflight.
    if !matches!(&object, PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. }
        if admission.signature.len() == MLDSA87_SIGNATURE_LEN)
        || !proposal.matches_registration(&object, kernel)
    {
        return Err(io::Error::other("TIR disclosure differs from the signed MAD2 proposal"));
    }
    Ok(proposal)
}

/// Versioned resident groups are selected through the existing explicitly
/// configured local packet path. Every candidate still passes native template validation.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResidentPacketV2 {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    payer_policy: Hash64,
    group_id: Hash64,
    selected_parent: Hash64,
    deadline_exclusive: u64,
    stage: ResidentStageV2,
    transactions: Vec<kaspa_rpc_core::RpcTransaction>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ResidentStageV2 {
    Exec { cycle: Hash64 },
    Final { terms: kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms },
    Supply { claim: Hash64 },
    Original { offer: Hash64 },
    WorkFault { claim: Hash64 },
    MaterialRequest { claim: Hash64 },
}
impl ResidentPacketV2 {
    fn into_local(self, params: &Params, daa: u64) -> io::Result<LocalMad2> {
        let profile = params
            .palw_fast_final600_at(daa)
            .filter(|p| p.id() == self.profile)
            .ok_or_else(|| io::Error::other("resident mining group differs from adopted profile"))?;
        if self.version != 2
            || self.genesis != params.genesis.hash
            || self.payer_policy == Hash64::default()
            || self.group_id == Hash64::default()
            || self.selected_parent == Hash64::default()
            || self.deadline_exclusive <= daa
            || self.deadline_exclusive == u64::MAX
            || self.transactions.is_empty()
            || self.transactions.len() as u64 > profile.max_jobs_per_cycle.saturating_add(3)
        {
            return Err(io::Error::other("resident group has invalid finite native scope"));
        }
        let transactions = self
            .transactions
            .into_iter()
            .map(Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut inputs = std::collections::HashSet::new();
        if transactions.iter().any(|tx| {
            tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || tx.inputs.len() != 1
                || !inputs.insert(tx.inputs[0].previous_outpoint)
                || !tx.id_is_current()
        }) {
            return Err(io::Error::other("resident group changes exact funded lifecycle members"));
        }
        let resident_final = matches!(&self.stage, ResidentStageV2::Final { .. });
        let (commitment, native_marker) = match self.stage {
            ResidentStageV2::Exec { cycle } => {
                use kaspa_consensus_core::palw_state_v2::fast_jobs::execution::ExecCloseV2;
                let close = ExecCloseV2::decode(&transactions[0].payload, profile.max_jobs_per_cycle, profile.max_payload_bytes)?;
                if close.cycle != cycle
                    || close.parent != self.selected_parent
                    || transactions.len() < 2
                    || transactions[1..]
                        .iter()
                        .any(|tx| !tx.payload.starts_with(kaspa_consensus_core::palw_tb1::moe2_exec_close::BALLOT_PROGRAM_TAG))
                {
                    return Err(io::Error::other("resident EXEC group changes its original freeze or programs"));
                }
                (Hash64::default(), true)
            }
            ResidentStageV2::Final { terms } => {
                terms.check_group(&transactions).map_err(io::Error::other)?;
                if terms.deadline_exclusive != self.deadline_exclusive {
                    return Err(io::Error::other("resident Final deadline changed"));
                }
                (terms.marker, false)
            }
            ResidentStageV2::Supply { claim } => {
                use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
                use kaspa_consensus_core::palw_tb1::panel_material::PUBLIC_END_REQUEST_TAG;
                if transactions.len() != 2
                    || !transactions[0].payload.starts_with(PUBLIC_END_REQUEST_TAG)
                    || transactions[0].payload.get(PUBLIC_END_REQUEST_TAG.len()..PUBLIC_END_REQUEST_TAG.len() + 64)
                        != Some(claim.as_byte_slice())
                    || transactions[0].payload.get(PUBLIC_END_REQUEST_TAG.len() + 64) != Some(&0x83)
                    || Moe2AwardReference::decode(&transactions[1].payload).map_err(|e| io::Error::other(e.reason()))?.claim != claim
                {
                    return Err(io::Error::other("resident supply group lacks the exact provided opening and reference"));
                }
                (Hash64::default(), true)
            }
            ResidentStageV2::WorkFault { claim } => {
                if transactions.len() != 1
                    || kaspa_consensus_core::palw_minimal_review_v1::court::WorkFactsCaseV1::decode(&transactions[0].payload)?.claim
                        != claim
                {
                    return Err(io::Error::other("resident objective fault changes its exact Claim or evidence"));
                }
                (Hash64::default(), true)
            }
            ResidentStageV2::MaterialRequest { claim } => {
                use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
                if transactions.len() != 2
                    || Moe2AwardReference::decode(&transactions[1].payload).map_err(|e| io::Error::other(e.reason()))?.claim != claim
                {
                    return Err(io::Error::other("resident objective acquisition changes its Original reference"));
                }
                misaka_palw_remote::opening_request::requested_coordinate(&transactions[0].payload, claim)?;
                (Hash64::default(), true)
            }
            ResidentStageV2::Original { offer } => {
                if offer == Hash64::default() {
                    return Err(io::Error::other("resident Original has no exact offer"));
                }
                let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    params.net.to_string().as_bytes(),
                    Some(self.genesis),
                );
                let (marker, deadline) =
                    kaspa_consensus_core::palw_tb1::qf1_original_carrier::winner_packet_terms(&chain.as_bytes(), &transactions)
                        .map_err(io::Error::other)?;
                if deadline != self.deadline_exclusive {
                    return Err(io::Error::other("resident Original deadline changed"));
                }
                (marker, false)
            }
        };
        Ok(LocalMad2 {
            parent: self.selected_parent,
            reviewed_parent: self.selected_parent,
            deadline: self.deadline_exclusive,
            commitment,
            native_marker,
            resident_final,
            transactions,
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AdmissionPacket {
    Resident(ResidentPacketV2),
    Paid(PaidPacket),
    Single(SinglePacket),
    Proposal(Packet),
}

pub(super) struct LocalMad2 {
    pub parent: BlockHash,
    reviewed_parent: BlockHash,
    pub deadline: u64,
    commitment: Hash64,
    native_marker: bool,
    resident_final: bool,
    pub transactions: Vec<Transaction>,
}

// This is the local selector only. The checked template validates the
// scoped witnesses and must reproduce the exact native coinbase marker.
fn check_stop(payload: &[u8], parent: Hash64, deadline: u64) -> io::Result<()> {
    use kaspa_consensus_core::palw_tb1::mad2_admission::control::{Action, Control, SCOPED_TAG};
    let mut bytes = payload.strip_prefix(SCOPED_TAG).ok_or_else(|| io::Error::other("expected scoped MODEL_STOP"))?;
    let control = <Control as BorshDeserialize>::deserialize(&mut bytes)?;
    let _scope = <(Hash64, Hash64) as BorshDeserialize>::deserialize(&mut bytes)?;
    if control.deadline != deadline
        || control.parent != parent
        || bytes.is_empty()
        || !matches!(control.action, Action::Stop { cause } if cause != Hash64::default())
    {
        return Err(io::Error::other("MODEL_STOP differs from reviewed parent, purpose or deadline"));
    }
    Ok(())
}

// Keep the full authorization identity through PoW. Transaction matching alone
// does not bind packet-only fields such as payerPolicy or deadlineExclusive.
pub(super) struct Publication {
    pub(super) path: std::path::PathBuf,
    first: Option<Enrollment>,
    digest: blake2b_simd::Hash,
    epoch: u64,
}

pub(super) async fn stable_epoch(session: &kaspa_consensusmanager::ConsensusProxy) -> Option<u64> {
    session
        .clone()
        .spawn_blocking(|native| {
            let (status, stable) = native.pruning_import_status().ok()?;
            (stable && status.active.is_none() && !status.utxos_started && !status.utxos_imported).then_some(status.epoch)
        })
        .await
}

impl Publication {
    pub(super) fn import_epoch(&self) -> u64 {
        self.epoch
    }

    fn matches(&self, digest: Option<blake2b_simd::Hash>, epoch: Option<u64>, parents_current: bool) -> bool {
        parents_current && epoch == Some(self.epoch) && digest.as_ref() == Some(&self.digest)
    }

    pub(super) async fn current(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        path: &Path,
        reader: &PacketReader,
        parent: BlockHash,
        block: &kaspa_consensus_core::block::Block,
    ) -> io::Result<bool> {
        let digest = reader.inspect_packet(path, block.header.daa_score, |bytes, _, _| Ok(Some(blake2b_simd::blake2b(bytes)))).await?;
        let epoch = stable_epoch(session).await;
        let parents_current = crate::palw_producer::local_template_current(session, parent, block.header.direct_parents()).await;
        Ok(self.matches(digest, epoch, parents_current))
    }
}

pub(super) struct PacketReader {
    config: Arc<Config>,
    slot: Arc<tokio::sync::Semaphore>,
}

impl PacketReader {
    pub(super) fn new(config: Arc<Config>) -> Self {
        Self { config, slot: Arc::new(tokio::sync::Semaphore::new(1)) }
    }

    // Never run a large packet read, JSON decode or digest on the
    // asynchronous heartbeat executor. The entire owned buffer stays with
    // one blocking operation. Its output carries no publication authority.
    async fn inspect_packet<T: Send + 'static>(
        &self,
        path: &Path,
        daa: u64,
        inspect: impl FnOnce(&[u8], &Params, u64) -> io::Result<Option<T>> + Send + 'static,
    ) -> io::Result<Option<T>> {
        let path = path.to_owned();
        let config = Arc::clone(&self.config);
        // An interrupted mailbox watch can cancel its future but cannot
        // cancel a blocking filesystem operation. The permit follows the
        // operation, preventing overlapping reads of the same local slot.
        let permit = self.slot.clone().acquire_owned().await.map_err(io::Error::other)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let Some(bytes) = LocalMad2::read_bytes(&path, &config.params, daa)? else { return Ok(None) };
            inspect(&bytes, &config.params, daa)
        })
        .await
        .map_err(io::Error::other)?
    }

    pub(super) async fn reread(&self, path: &Path, daa: u64) -> io::Result<Option<LocalMad2>> {
        self.inspect_packet(path, daa, LocalMad2::decode).await
    }
}

impl LocalMad2 {
    #[cfg(test)]
    pub fn read(path: &Path, params: &Params, daa: u64) -> io::Result<Option<Self>> {
        let Some(bytes) = Self::read_bytes(path, params, daa)? else { return Ok(None) };
        Self::decode(&bytes, params, daa)
    }

    fn read_bytes(path: &Path, params: &Params, daa: u64) -> io::Result<Option<Vec<u8>>> {
        if params.net.network_type() == kaspa_consensus_core::network::NetworkType::Mainnet
            && params.public_model_profile_at(daa).is_none()
        {
            return Ok(None);
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            return Err(io::Error::other("MAD2 packet must use a .json path"));
        }
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let max_bytes =
            params.palw_fast_final600.map_or(1 << 20, |p| p.max_payload_bytes.saturating_mul(4).saturating_add(1 << 20).min(64 << 20));
        if !metadata.is_file() || metadata.len() > max_bytes {
            return Err(io::Error::other("invalid local MAD2 packet file"));
        }
        let mut bytes = Vec::new();
        {
            let file = crate::open_regular_input(path)?;
            file.take(max_bytes + 1).read_to_end(&mut bytes)?;
        }
        if bytes.len() as u64 > max_bytes {
            return Err(io::Error::other("oversized local MAD2 packet"));
        }
        Ok(Some(bytes))
    }

    fn decode(bytes: &[u8], params: &Params, daa: u64) -> io::Result<Option<Self>> {
        Self::decode_for(bytes, params, daa, None)
    }

    fn decode_for(bytes: &[u8], params: &Params, daa: u64, resident: Option<bool>) -> io::Result<Option<Self>> {
        let decoded = serde_json::from_slice::<AdmissionPacket>(bytes)?;
        if resident.is_some_and(|expected| expected != matches!(&decoded, AdmissionPacket::Resident(_))) {
            return Err(io::Error::other("packet belongs to another local publication authority"));
        }
        let packet = match decoded {
            AdmissionPacket::Resident(packet) => return packet.into_local(params, daa).map(Some),
            AdmissionPacket::Paid(packet) => return packet.into_local(params, daa).map(Some),
            AdmissionPacket::Proposal(packet) => packet,
            AdmissionPacket::Single(packet) => {
                use kaspa_consensus_core::palw_tb1::{mad2_admission::QUORUM_TAG, mad2_authority};
                let tx = Transaction::try_from(packet.transaction).map_err(|e| io::Error::other(e.to_string()))?;
                let (tag, deadline) = match (packet.stage, packet.deadline_exclusive) {
                    (SingleStage::Enrollment, None) if params.palw_t12_model_authority.is_none_or(|f| daa < f.activation_daa) => {
                        (mad2_authority::TAG, u64::MAX)
                    }
                    (SingleStage::Vote, Some(end)) if end > 0 => (QUORUM_TAG, end),
                    (SingleStage::Stop, Some(end)) if daa < end && params.public_model_profile_at(daa).is_some() => {
                        use kaspa_consensus_core::palw_tb1::mad2_admission::control::SCOPED_TAG;
                        check_stop(&tx.payload, packet.template_parent, end)?;
                        (SCOPED_TAG, end)
                    }
                    _ => return Err(io::Error::other("invalid MAD2 stage deadline")),
                };
                if packet.template_parent == packet.selected_parent
                    || tx.id() != packet.transaction_id
                    || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                    || tx.inputs.len() != 1
                    || !tx.payload.starts_with(tag)
                    || packet.marker == Hash64::default()
                {
                    return Err(io::Error::other("signed MAD2 carrier differs from its submission"));
                }
                return Ok(Some(Self {
                    parent: packet.template_parent,
                    reviewed_parent: packet.selected_parent,
                    deadline,
                    commitment: packet.marker,
                    native_marker: false,
                    resident_final: false,
                    transactions: vec![tx],
                }));
            }
        };
        let [first, second] = packet.transactions;
        let first = Transaction::try_from(first).map_err(|e| io::Error::other(e.to_string()))?;
        let second = Transaction::try_from(second).map_err(|e| io::Error::other(e.to_string()))?;
        let body = first.payload.strip_prefix(PROPOSAL_TAG).ok_or_else(|| io::Error::other("missing paid MAD2 proposal"))?;
        let proposal = AdmissionProposal::try_from_slice(body)?;
        if packet.transaction_ids.is_some_and(|ids| ids != [first.id(), second.id()])
            || first.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || second.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !second.payload.starts_with(HEX64_TAG)
            || first.inputs.len() != 1
            || second.inputs.len() != 1
            || first.inputs[0].previous_outpoint == second.inputs[0].previous_outpoint
            || proposal.proposal_id != packet.proposal_id
            || proposal.descriptor != packet.descriptor
            || proposal.generation != packet.generation
            || proposal.deadline_exclusive != packet.deadline_exclusive
        {
            return Err(io::Error::other("paid MAD2 packet differs from signed proposal or disclosure"));
        }
        Ok(Some(Self {
            parent: packet.template_parent.unwrap_or(packet.selected_parent),
            reviewed_parent: packet.selected_parent,
            deadline: packet.deadline_exclusive,
            commitment: packet.commitment,
            native_marker: false,
            resident_final: false,
            transactions: vec![first, second],
        }))
    }

    fn ordinary_without_reserved(&self, body: &[Transaction]) -> Option<Vec<Transaction>> {
        use std::collections::{HashMap, HashSet};
        let reserved = self.transactions.iter().map(Transaction::id).collect::<Vec<_>>();
        // Once a carrier is already confirmed, its change is ordinary funding.
        // Remove descendants only of a carrier actually removed from this body.
        let mut pending: Vec<_> = body.iter().map(Transaction::id).filter(|id| reserved.contains(id)).collect();
        if pending.is_empty() {
            return None;
        }
        // The selected body need not be topologically ordered. Traverse the
        // actual input graph, then emit survivors in their original order.
        let mut children = HashMap::<_, Vec<_>>::new();
        for tx in body {
            for input in &tx.inputs {
                children.entry(input.previous_outpoint.transaction_id).or_default().push(tx.id());
            }
        }
        let mut removed = HashSet::new();
        while let Some(id) = pending.pop() {
            if removed.insert(id)
                && let Some(descendants) = children.remove(&id)
            {
                pending.extend(descendants);
            }
        }
        Some(body.iter().filter(|tx| !removed.contains(&tx.id())).cloned().collect())
    }

    fn is_fresh_proposal(&self) -> bool {
        self.transactions.get(1).is_some_and(|tx| tx.payload.starts_with(CANDIDATE_TAG))
    }

    fn exact_carriers(&self, body: &[Transaction]) -> bool {
        // Recheck the adapted template, including the final reread before submission.
        if self.is_fresh_proposal() && body.iter().filter(|tx| tx.subnetwork_id != SUBNETWORK_ID_NATIVE).count() != 2 {
            return false;
        }
        self.transactions.iter().all(|expected| {
            let mut copies = body.iter().filter(|tx| tx.id() == expected.id());
            copies.next().is_some_and(|tx| hash(tx) == hash(expected)) && copies.next().is_none()
        })
    }

    fn combined_selection(&self, ordinary: &[Transaction]) -> Option<Vec<Transaction>> {
        let mut selected = Vec::with_capacity(ordinary.len() + self.transactions.len());
        for tx in ordinary {
            if let Some(local) = self.transactions.iter().find(|local| local.id() == tx.id()) {
                if hash(tx) != hash(local) {
                    return None;
                }
                continue;
            }
            // A specialized lane (including Court) may own the coinbase marker or
            // have its own carriage priority. Leave that template to its normal miner.
            if tx.subnetwork_id != SUBNETWORK_ID_NATIVE
                || tx.inputs.iter().any(|input| {
                    self.transactions
                        .iter()
                        .flat_map(|local| &local.inputs)
                        .any(|funding| input.previous_outpoint == funding.previous_outpoint)
                })
            {
                return None;
            }
            selected.push(tx.clone());
        }
        selected.extend(self.transactions.iter().cloned());
        Some(selected)
    }

    // combined_selection has already checked *every* row for competing lanes,
    // witness changes and input conflicts. Never resolve a conflict by trimming it.
    fn fit_resident_final(
        &self,
        selected: &mut Vec<Transaction>,
        coinbase: &Transaction,
        limit: u64,
        packet_limit: [u64; 3],
        mass: impl Fn(&Transaction) -> [u64; 3],
    ) -> Option<()> {
        if !self.resident_final || self.transactions.len() != 3 {
            return None;
        }
        let split = selected.len().checked_sub(3)?;
        let (ordinary, carriers) = selected.split_at(split);
        if !carriers.iter().map(hash).eq(self.transactions.iter().map(hash))
            || ordinary.iter().any(|tx| tx.subnetwork_id != SUBNETWORK_ID_NATIVE || !tx.payload.is_empty())
        {
            return None;
        }
        // Only independent transfers can be deferred, including when children
        // precede their parents. Keep signed funding and all pool entries intact.
        let ids: std::collections::HashSet<_> = selected.iter().map(Transaction::id).collect();
        if ids.len() != selected.len()
            || selected.iter().flat_map(|tx| &tx.inputs).any(|input| ids.contains(&input.previous_outpoint.transaction_id))
        {
            return None;
        }
        let packet = carriers.iter().map(&mass).try_fold([0; 3], add_mass)?;
        if packet.into_iter().zip(packet_limit).any(|(used, cap)| used > cap) {
            return None;
        }
        let mut used = add_mass(packet, mass(coinbase))?;
        if used.iter().any(|&axis| axis > limit) {
            return None;
        }
        selected.truncate(split);
        selected.retain(|tx| {
            let Some(next) = add_mass(used, mass(tx)) else { return false };
            if next.iter().any(|&axis| axis > limit) {
                return false;
            }
            used = next;
            true
        });
        selected.extend(self.transactions.iter().cloned());
        Some(())
    }

    pub fn matches(&self, template: &BlockTemplate) -> bool {
        let Some((coinbase, body)) = template.block.transactions.split_first() else { return false };
        coinbase.is_coinbase()
            && self.matches_admission(
                template.selected_parent_hash,
                template.block.header.daa_score,
                coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker),
                body,
            )
    }

    fn matches_admission(&self, parent: BlockHash, daa: u64, marker: Option<[u8; 64]>, body: &[Transaction]) -> bool {
        self.parent == parent
            && daa < self.deadline
            && (self.native_marker || marker == Some(self.commitment.as_bytes()))
            && self.exact_carriers(body)
    }
}

impl super::PalwHeartbeatMinerService {
    pub(super) async fn local_mad2_heartbeat(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
    ) -> Result<Option<(BlockTemplate, u64, Option<Publication>)>, String> {
        if let Some(path) = self.local_resident_path.as_deref()
            && let Some(candidate) = self.local_packet_at(session, ordinary, miner_data.clone(), path, Some(true)).await?
        {
            return Ok(Some(candidate));
        }
        let Some(path) = self.local_mad2_path.as_deref() else { return Ok(None) };
        self.local_packet_at(session, ordinary, miner_data, path, self.local_resident_path.as_ref().map(|_| false)).await
    }

    async fn local_packet_at(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
        path: &Path,
        resident: Option<bool>,
    ) -> Result<Option<(BlockTemplate, u64, Option<Publication>)>, String> {
        let params = &self.flow_context.config.params;
        let daa = ordinary.block.header.daa_score;
        let loaded = self
            .packet_reader
            .inspect_packet(path, daa, move |bytes, params, daa| {
                Ok(LocalMad2::decode_for(bytes, params, daa, resident)?.map(|packet| (packet, blake2b_simd::blake2b(bytes))))
            })
            .await;
        let (packet, digest) = match loaded {
            Ok(Some(pair)) => pair,
            Ok(None) => return Ok(None),
            Err(error) => {
                kaspa_core::warn!("[{}] invalid local MAD2 packet: {error}", super::PALW_HEARTBEAT);
                return Ok(None);
            }
        };
        let epoch = stable_epoch(session).await;
        let attempt = async {
            if packet.parent != ordinary.selected_parent_hash || daa >= packet.deadline {
                return Ok(None);
            }
            let first = Enrollment::for_packet(params, daa, &packet).map_err(|e| e.to_string())?;
            if let Some(info) = &first {
                info.available(path).map_err(|e| e.to_string())?;
            }
            let candidate = self.local_mad2_candidate(session, ordinary, miner_data.clone(), path, &packet).await?;
            Ok::<_, String>(candidate.map(|(block, earliest)| (block, earliest, first)))
        };
        match attempt.await {
            Ok(Some((candidate, earliest, first))) => {
                let epoch = epoch.ok_or("local packet import view is unstable")?;
                return Ok(Some((candidate, earliest, Some(Publication { path: path.to_owned(), digest, epoch, first }))));
            }
            Ok(None) => {}
            Err(reason) => kaspa_core::warn!("[{}] local MAD2 packet deferred: {reason}", super::PALW_HEARTBEAT),
        }
        let Some(selected) = packet.ordinary_without_reserved(&ordinary.block.transactions[1..]) else { return Ok(None) };
        let Some((template, earliest)) = self.checked_local_template(session, ordinary, miner_data, selected, None).await? else {
            return Err("ordinary heartbeat selection changed during reserved carrier filtering".into());
        };
        Ok(Some((template, earliest, None)))
    }

    async fn local_mad2_candidate(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
        path: &Path,
        packet: &LocalMad2,
    ) -> Result<Option<(BlockTemplate, u64)>, String> {
        if packet.reviewed_parent != packet.parent {
            // The reviewed carriage commits the semantic SecurityParent under
            // GC2, which can differ from the raw GHOSTDAG selected parent.
            let parent = packet.parent;
            let selected = session
                .clone()
                .spawn_blocking(move |native| native.get_selected_parent_hash(parent))
                .await
                .map_err(|e| e.to_string())?;
            if selected != packet.reviewed_parent {
                return Err("template parent does not select the reviewed carriage parent".into());
            }
        }
        if let Some(child) = super::submitted_child::read(path, packet.parent.as_bytes()).map_err(|e| e.to_string())?
            && session
                .async_get_block_status(BlockHash::from_bytes(child))
                .await
                .is_some_and(|status| status.is_utxo_valid_or_pending())
        {
            return Ok(None);
        }
        let Some(selected) = packet.combined_selection(&ordinary.block.transactions[1..]) else { return Ok(None) };
        if packet.is_fresh_proposal() {
            // The template builder assumes the manager already checked transaction
            // isolation. This local pair bypasses insertion into the mempool.
            let carriers = packet.transactions.clone();
            session
                .clone()
                .spawn_blocking(move |native| {
                    for tx in carriers {
                        let mut checked = kaspa_consensus_core::tx::MutableTransaction::from_tx(tx);
                        native.validate_mempool_transaction(&mut checked, &Default::default()).map_err(|e| e.to_string())?;
                    }
                    Ok::<_, String>(())
                })
                .await?;
        }
        let Some((candidate, earliest)) = self.checked_local_template(session, ordinary, miner_data, selected, Some(packet)).await?
        else {
            return Ok(None);
        };
        if !packet.matches(&candidate) {
            return Err("signed carriers, parent, deadline or native coinbase admission marker mismatch".into());
        }
        #[cfg(unix)]
        let _ = misaka_palw_remote::tb1_exposure::runtime_events::original_carriage(
            None,
            packet.parent,
            packet.deadline,
            &packet.transactions,
        );
        Ok(Some((candidate, earliest)))
    }

    pub(super) async fn checked_local_template(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
        mut selected: Vec<Transaction>,
        packet: Option<&LocalMad2>,
    ) -> Result<Option<(BlockTemplate, u64)>, String> {
        let limit = self.flow_context.config.params.max_block_mass;
        let resource_mass = |tx: &Transaction| {
            let mass = session.calculate_transaction_non_contextual_masses(tx);
            [mass.compute_mass, mass.transient_mass, tx.mass()]
        };
        let Some(coinbase) = ordinary.block.transactions.first() else { return Ok(None) };
        if !fits_mass(selected.iter().chain([coinbase]).map(resource_mass), limit) {
            let Some(packet) = packet.filter(|p| p.resident_final) else { return Ok(None) };
            let evm = &ordinary.block.evm_payload;
            let params = &self.flow_context.config.params;
            let daa = ordinary.block.header.daa_score;
            use kaspa_consensus_core::palw_gc2::shared_court_schedule;
            if !evm.transactions.is_empty() || !evm.system_ops.is_empty() || !shared_court_schedule::selected(params, daa) {
                return Ok(None);
            }
            let supply = shared_court_schedule::supply_for_params_at(params, daa);
            let Some(cap) = final_mass_limit(limit, supply.total, supply.ordinary) else { return Ok(None) };
            if packet.fit_resident_final(&mut selected, coinbase, limit, cap, resource_mass).is_none() {
                return Ok(None);
            }
        }
        let expected: Vec<_> = selected.iter().map(hash).collect();
        let candidate =
            self.mining_manager.clone().build_local_mad2_template(session, miner_data, selected).await.map_err(|e| e.to_string())?;
        let (candidate, earliest) = session.heartbeat_adapt_block_template(candidate).map_err(|e| e.to_string())?;
        // Adaptation can restamp the heartbeat, recommit EVM and rewrite coinbase.
        // Check the exact body and payload on the template that will enter PoW.
        if candidate.selected_parent_hash != ordinary.selected_parent_hash
            || candidate.block.header.direct_parents() != ordinary.block.header.direct_parents()
            || candidate.block.evm_payload != ordinary.block.evm_payload
            || !fits_mass(candidate.block.transactions.iter().map(resource_mass), limit)
            || !candidate.block.transactions.iter().skip(1).map(hash).eq(expected)
        {
            return Ok(None);
        }
        Ok(Some((candidate, earliest)))
    }
}

// The calendar uses marker, bytes, compute, transient, storage and verification.
// Only Mass is scheduled here. All semantic admission and reservation checks
// still run on the full packet in the native builder.
fn final_mass_limit(limit: u64, total: [u64; 6], ordinary: [u64; 6]) -> Option<[u64; 3]> {
    use kaspa_consensus_core::constants::TRANSIENT_BYTE_TO_MASS_FACTOR;
    if total[0] <= ordinary[0] || total[5] <= ordinary[5] {
        return None;
    }
    let bytes = total[1].checked_sub(ordinary[1])?.checked_mul(TRANSIENT_BYTE_TO_MASS_FACTOR)?;
    let available = |i: usize| total[i].min(limit).checked_sub(ordinary[i]);
    Some([available(2)?, available(3)?.min(bytes), available(4)?])
}

fn add_mass(a: [u64; 3], b: [u64; 3]) -> Option<[u64; 3]> {
    Some([a[0].checked_add(b[0])?, a[1].checked_add(b[1])?, a[2].checked_add(b[2])?])
}

fn fits_mass(mut rows: impl Iterator<Item = [u64; 3]>, limit: u64) -> bool {
    rows.try_fold([0; 3], add_mass).is_some_and(|totals| totals.into_iter().all(|n| n <= limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::params::palw_t12_shipped_params;
    use kaspa_consensus_core::{constants::TX_VERSION, tx::TransactionInput};

    fn carrier(tag: &[u8]) -> Transaction {
        Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec())
    }

    #[test]
    fn dag_local_publication_requires_exact_authority_epoch_and_parents() {
        let digest = blake2b_simd::blake2b;
        let bytes = br#"{"payerPolicy":1,"deadlineExclusive":42,"transactions":[1]}"#;
        let publication = Publication { path: Default::default(), digest: digest(bytes), epoch: 7, first: None };
        assert!(publication.matches(Some(digest(bytes)), Some(7), true));
        assert!(!publication.matches(None, Some(7), true));
        let changed_policy = br#"{"payerPolicy":2,"deadlineExclusive":42,"transactions":[1]}"#;
        let changed_deadline = br#"{"payerPolicy":1,"deadlineExclusive":43,"transactions":[1]}"#;
        assert!(!publication.matches(Some(digest(changed_policy)), Some(7), true));
        assert!(!publication.matches(Some(digest(changed_deadline)), Some(7), true));
        assert!(!publication.matches(Some(digest(bytes)), None, true));
        assert!(!publication.matches(Some(digest(bytes)), Some(8), true));
        assert!(!publication.matches(Some(digest(bytes)), Some(7), false));
    }

    #[test]
    fn stop_packet_cannot_retarget_or_relabel_release() {
        use kaspa_consensus_core::palw_tb1::mad2_admission::control::{Action, Control, SCOPED_TAG};
        let h = Hash64::from_u64_word;
        let encode = |action| {
            let terms = Control {
                model: h(1),
                artifact: h(2),
                policy: h(3),
                version: 1,
                parent: h(4),
                predecessor: None,
                sequence: 1,
                deadline: 42,
                action,
            };
            let mut bytes = SCOPED_TAG.to_vec();
            borsh::to_writer(&mut bytes, &terms).unwrap();
            borsh::to_writer(&mut bytes, &(h(6), h(7))).unwrap();
            bytes.push(1);
            bytes
        };
        let stop = encode(Action::Stop { cause: h(5) });
        assert!(check_stop(&stop, h(4), 42).is_ok());
        assert!(check_stop(&stop, h(3), 42).is_err());
        assert!(check_stop(&stop, h(4), 43).is_err());
        assert!(check_stop(&encode(Action::Release { stop: h(5) }), h(4), 42).is_err());
        assert!(check_stop(&stop[..stop.len() - 1], h(4), 42).is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn canceled_packet_watch_does_not_detach_its_io_budget() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet.json");
        fs::write(&path, b"only the blocking callback reads this").unwrap();
        let reader = Arc::new(PacketReader::new(Arc::new(Config::new(palw_t12_shipped_params()))));
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, hold) = std::sync::mpsc::channel();
        let other = reader.clone();
        let watcher = tokio::spawn(async move {
            other
                .inspect_packet(&path, 8, move |_, _, _| {
                    started.send(()).unwrap();
                    hold.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
                    Ok(Some(()))
                })
                .await
        });
        ready.await.unwrap();
        watcher.abort();
        assert!(watcher.await.unwrap_err().is_cancelled());
        assert_eq!(reader.slot.available_permits(), 0);
        release.send(()).unwrap();
        let _permit = tokio::time::timeout(std::time::Duration::from_secs(5), reader.slot.acquire()).await.unwrap().unwrap();
    }

    #[test]
    fn local_worker_and_model_journals_require_separate_paths() {
        use crate::palw_heartbeat_miner::same_mailbox;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let packet = root.join("worker.json");
        fs::create_dir(root.join("sub")).unwrap();
        assert!(same_mailbox(&packet, &root.join("sub/../worker.json")));
        assert!(same_mailbox(&packet, &root.join("worker.submitted-child")));
        assert!(!same_mailbox(&packet, &root.join("model.json")));
    }

    #[test]
    fn local_packets_must_be_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packet.json");
        fs::write(&path, b"packet").unwrap();
        assert!(crate::open_regular_input(&path).is_ok());
        assert!(crate::open_regular_input(dir.path()).is_err());
        #[cfg(unix)]
        {
            let link = dir.path().join("link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(crate::open_regular_input(&link).is_err());
        }
    }

    #[tokio::test]
    async fn single_vote_packet_requires_exact_signed_carrier_and_open_deadline() {
        use kaspa_consensus_core::palw_tb1::mad2_admission::QUORUM_TAG;
        let mut vote = carrier(QUORUM_TAG);
        vote.inputs.push(TransactionInput::new(Default::default(), vec![1], 0, 0));
        vote.finalize();
        let parent = Hash64::from_u64_word(2);
        let marker = Hash64::from_u64_word(3);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vote.json");
        let mut json = serde_json::json!({
            "stage":"vote", "selectedParent":Hash64::from_u64_word(1), "templateParent":parent,
            "marker":marker, "deadlineExclusive":9, "transactionId":vote.id(),
            "transaction":kaspa_rpc_core::RpcTransaction::from(&vote)
        });
        let bytes = serde_json::to_vec(&json).unwrap();
        let params = palw_t12_shipped_params();
        assert!(LocalMad2::decode_for(&bytes, &params, 8, Some(true)).is_err());
        assert!(LocalMad2::decode_for(&bytes, &params, 8, Some(false)).unwrap().is_some());
        fs::write(&path, bytes).unwrap();
        let reader = PacketReader::new(Arc::new(Config::new(palw_t12_shipped_params())));
        let packet = reader.reread(&path, 8).await.unwrap().unwrap();
        assert!(packet.matches_admission(parent, 8, Some(marker.as_bytes()), std::slice::from_ref(&vote)));
        assert!(!packet.matches_admission(parent, 9, Some(marker.as_bytes()), std::slice::from_ref(&vote)));
        assert!(!packet.matches_admission(parent, 8, None, std::slice::from_ref(&vote)));
        json["stage"] = serde_json::json!("enrollment");
        json.as_object_mut().unwrap().remove("deadlineExclusive");
        fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        assert!(reader.reread(&path, 8).await.is_err());
        fs::remove_file(&path).unwrap();
        assert!(reader.reread(&path, 8).await.unwrap().is_none());
    }

    #[test]
    fn funded_enrollment_and_consent_travel_in_the_same_native_template() {
        use kaspa_consensus_core::{
            palw_gc2::capacity_v1::CapacityAnchorV1,
            palw_tb1::{mad2_authority, mad2_first::FirstEnrollmentV1},
        };
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../../docs/evidence/palw/testnet12-mad2-enrollment-public.json")).unwrap();
        let hex = manifest["mad2EnrollmentPayloadHex"].as_str().unwrap().as_bytes();
        let mut payload = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex, &mut payload).unwrap();
        let parent = Hash64::from_u64_word(2);
        let stage = |consent: Vec<u8>| {
            let mut transactions = vec![];
            for (i, bytes) in [payload.as_slice(), consent.as_slice()].iter().enumerate() {
                let mut tx = carrier(bytes);
                tx.inputs.push(TransactionInput::new(
                    kaspa_consensus_core::tx::TransactionOutpoint::new(parent, i as u32),
                    vec![1],
                    0,
                    0,
                ));
                tx.finalize();
                transactions.push(kaspa_rpc_core::RpcTransaction::from(&tx));
            }
            PaidPacket {
                genesis: kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash,
                pinned_block: parent,
                source_parent: Hash64::from_u64_word(1),
                g14_approval: None,
                public_final: None,
                model_admission: None,
                fresh_commitment: None,
                transactions,
            }
        };
        // Envelope framing only. The native validator verifies every member consent.
        let mut body = mad2_authority::BOND_CONSENT_TAG.to_vec();
        for i in 0..4 {
            borsh::to_writer(&mut body, &kaspa_consensus_core::tx::TransactionOutpoint::new(parent, i + 2)).unwrap();
            body.resize(body.len() + 2 * 2592 + 4627, 0);
        }
        let mut params = palw_t12_shipped_params();
        let full = params.palw_full_protocol_v1_fence().unwrap().daa_score();
        let daa = full + 10;
        assert!(stage(body.clone()).into_local(&params, daa).is_err());
        assert!(stage(body.clone()).into_local(&kaspa_consensus_core::config::params::MAINNET_PARAMS, daa).is_err());
        let policy_id = manifest["mad2TermsHex"].as_str().unwrap()[..128].parse().unwrap();
        let profile = kaspa_consensus_core::palw_tb1::mad2_profile::ModelGovernanceProfile {
            activation_daa: daa,
            full_protocol_daa: full,
            admission_plan: Params::palw_t12_public_tb1_plan_id_v1(),
            policy_id,
            safety_assignment: Hash64::from_u64_word(3),
            resume_assignment: Hash64::from_u64_word(4),
            pause_sompi: 0,
            resume_sompi: 0,
            service_until_exclusive: daa + 4096,
            evidence_window_daa: 64,
            service_bond_sompi: 20_165_333_013,
            max_retirement_review_daa: 64,
            registered_hex64: true,
            service_grant: false,
            retirement_review_grant: true,
            retirement_grant: true,
        };
        params.palw_current_protocol_v1 = Some(kaspa_consensus_core::config::params::ForkActivation::new(daa));
        params.palw_t12_model_governance = Some(profile);
        assert!(stage(body.clone()).into_local(&params, daa - 1).is_err());
        assert!(stage(body.clone()).into_local(&params, profile.service_until_exclusive).is_err());
        params.palw_t12_model_governance.as_mut().unwrap().policy_id = Hash64::from_u64_word(5);
        assert!(stage(body.clone()).into_local(&params, daa).is_err());
        params.palw_t12_model_governance = Some(profile);
        let packet = stage(body.clone()).into_local(&params, daa).unwrap();
        assert_eq!(packet.deadline, profile.service_until_exclusive);
        assert_eq!(packet.transactions.len(), 2);
        assert!(!packet.exact_carriers(&packet.transactions[..1]));

        // Install against a complete predecessor, including its original common-duty settings.
        let overrides =
            serde_json::from_slice(include_bytes!("../../../misaka/apps/cli/tests/fixtures/testnet12-paid-review-only.json")).unwrap();
        let mut params = palw_t12_shipped_params().override_params(overrides).unwrap();
        let daa = 100_000;
        let profile = params.public_model_profile_at(daa).unwrap();
        let activation_daa = profile.service_until_exclusive + 10;
        let anchor = CapacityAnchorV1 {
            block: parent,
            daa_score: activation_daa - 1,
            blue_score: activation_daa - 2,
            palw_state: Hash64::from_u64_word(6),
        };
        let first = FirstEnrollmentV1::new(&params, activation_daa, anchor).unwrap();
        params.install_mad2_first_activation(first).unwrap();
        assert_eq!(stage(body.clone()).into_local(&params, daa).unwrap().deadline, profile.service_until_exclusive);
        assert!(stage(body.clone()).into_local(&params, activation_daa - 1).is_err());
        let packet = stage(body.clone()).into_local(&params, activation_daa).unwrap();
        assert_eq!(packet.deadline, activation_daa + 4_096);
        let mut migrated = params.clone();
        let at = activation_daa + 100;
        migrated.palw_t12_model_authority = Some(kaspa_consensus_core::palw_tb1::mad2_profile::t12::Fence {
            genesis: params.genesis.hash,
            activation_daa: at,
            prior_params: params.consensus_params_id(),
            prior_schedule: params.consensus_schedule_id(),
        });
        assert!(stage(body.clone()).into_local(&migrated, at - 1).is_ok());
        assert!(stage(body.clone()).into_local(&migrated, at).is_err());
        assert!(Enrollment::for_packet(&migrated, at, &packet).is_err());
        // Closing the committee enrollment lane cannot consume or block
        // an independent G14 publication at this same boundary.
        let (terms, group) = g14_group(at + 1);
        let transactions = group
            .into_iter()
            .enumerate()
            .map(|(i, mut tx)| {
                let source = kaspa_consensus_core::tx::TransactionOutpoint::new(terms.claim, i as u32);
                tx.inputs.push(TransactionInput::new(source, vec![1], 0, 0));
                tx.finalize();
                kaspa_rpc_core::RpcTransaction::from(&tx)
            })
            .collect();
        let approval = PaidPacket {
            genesis: migrated.genesis.hash,
            pinned_block: parent,
            source_parent: Hash64::from_u64_word(1),
            g14_approval: Some(terms),
            public_final: None,
            model_admission: None,
            fresh_commitment: None,
            transactions,
        }
        .into_local(&migrated, at)
        .unwrap();
        assert!(Enrollment::for_packet(&migrated, at, &approval).unwrap().is_none());
        assert!(approval.matches_admission(parent, at, Some(terms.marker.as_bytes()), &approval.transactions));
        assert!(!approval.matches_admission(parent, at + 1, Some(terms.marker.as_bytes()), &approval.transactions));
        // The same Claim's Final still travels via the operator path with
        // both mailboxes configured after the original service term ends.
        check_final_after_service(&migrated, packet.deadline, terms.claim, &approval.transactions[1]);
        let intent = Enrollment::for_packet(&params, activation_daa, &packet).unwrap().unwrap();
        assert!(Enrollment::for_packet(&params, packet.deadline, &packet).is_err());
        assert!(Enrollment::for_packet(&params, activation_daa - 1, &packet).unwrap().is_none());
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("packet.json");
        let sent = Publication { path: Default::default(), first: Some(intent), digest: blake2b_simd::blake2b(b"reviewed"), epoch: 5 };
        sent.reserve_first(&path, parent, Hash64::from_u64_word(99)).unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(tmp.path().join("testnet12-mad2-first-submit.json")).unwrap()).unwrap();
        assert_eq!(record["enrollment"]["stageId"], serde_json::json!(first.id().unwrap()));
        for (i, tx) in packet.transactions.iter().enumerate() {
            assert_eq!(record["enrollment"]["transactionIds"][i], serde_json::json!(tx.id()));
            assert_eq!(record["enrollment"]["transactionHashes"][i], serde_json::json!(hash(tx)));
            assert_eq!(record["enrollment"]["feeInputs"][i], serde_json::json!(tx.inputs[0].previous_outpoint));
        }
        let mut partial = stage(body.clone()).into_local(&params, activation_daa).unwrap();
        partial.transactions.pop();
        assert!(Enrollment::for_packet(&params, activation_daa, &partial).is_err());
        assert_eq!(packet.transactions.len(), 2);
        assert!(!packet.exact_carriers(&packet.transactions[..1]));
        assert!(stage(body.clone()).into_local(&params, activation_daa + 4_096).is_err());
        body.pop();
        assert!(stage(body).into_local(&params, activation_daa).is_err());
    }

    #[test]
    fn exec_stage_preserves_parent_freeze_and_requires_independent_funding() {
        use kaspa_consensus_core::palw_tb1::{
            exec_close_carrier::EXEC_CLOSE_CARRIER_TAG,
            freeze::{Tb1MiningClosure, Tb1MiningPurpose, Tb1MiningRound},
            moe2_exec_close::BALLOT_PROGRAM_TAG,
        };
        let round = Tb1MiningRound {
            chain_id: [1; 64],
            roster_root: [2; 64],
            role_epoch: 1,
            logical_round: 2,
            purpose: Tb1MiningPurpose::Exec,
            schedule_id: [3; 64],
            close_blue_score: 19,
            release_from_daa: 20,
            deadline_exclusive_daa: 40,
        };
        let closure = Tb1MiningClosure { round, qual_root: [4; 64], consumer_set_root: [5; 64], policy_root: [6; 64] };
        // Only the local packet envelope is exercised here. Native template admission verifies the signatures.
        let mut wire = EXEC_CLOSE_CARRIER_TAG.to_vec();
        wire.extend(borsh::to_vec(&closure).unwrap());
        wire.extend([0; 128]);
        wire.extend(1u16.to_be_bytes());
        wire.extend([0; 72]);
        wire.extend(1u16.to_be_bytes());
        wire.extend([0; 1 + 4627 + 1]);
        let parent = Hash64::from_u64_word(2);
        let packet = |second_index| {
            let mut txs = Vec::new();
            for (payload, index) in [(wire.as_slice(), 0), (BALLOT_PROGRAM_TAG.as_slice(), second_index)] {
                let mut tx = carrier(payload);
                tx.inputs.push(TransactionInput::new(
                    kaspa_consensus_core::tx::TransactionOutpoint::new(parent, index),
                    vec![1],
                    0,
                    0,
                ));
                tx.finalize();
                txs.push(kaspa_rpc_core::RpcTransaction::from(&tx));
            }
            PaidPacket {
                genesis: kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash,
                pinned_block: parent,
                g14_approval: None,
                public_final: None,
                source_parent: Hash64::from_u64_word(1),
                model_admission: None,
                fresh_commitment: None,
                transactions: txs,
            }
        };
        let local = packet(1).into_local(&palw_t12_shipped_params(), 8).unwrap();
        assert!(local.matches_admission(parent, 19, Some(closure.commitment(parent)), &local.transactions));
        assert!(!local.matches_admission(parent, 20, Some(closure.commitment(parent)), &local.transactions));
        assert!(!local.matches_admission(parent, 19, Some(closure.commitment(parent)), &local.transactions[..1]));
        assert!(packet(0).into_local(&palw_t12_shipped_params(), 8).is_err());
    }

    fn g14_group(deadline_exclusive: u64) -> (kaspa_consensus_core::palw_tb1::panel_reply_carrier::G14PacketTerms, [Transaction; 2]) {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_tb1::panel_reply_carrier::{G14PacketTerms, PANEL_REPLY_KEY_BYTES, PANEL_REPLY_SIGNATURE_BYTES, TAG},
        };
        let job = Moe2AwardReference {
            claim: Hash64::from_u64_word(5),
            attempt: [7; 32],
            close: Hash64::from_u64_word(8),
            slot: 0,
            reservation: Hash64::from_u64_word(9),
        };
        let terms = G14PacketTerms { claim: job.claim, marker: Hash64::from_u64_word(11), deadline_exclusive };
        let mut reply = TAG.to_vec();
        reply.resize(TAG.len() + PANEL_REPLY_KEY_BYTES + PANEL_REPLY_SIGNATURE_BYTES, 0);
        // Envelope checks only. The selected duty verifies the signature before producing its native marker.
        (terms, [carrier(&reply), carrier(&job.encode())])
    }

    fn check_final_after_service(params: &Params, daa: u64, claim: Hash64, reference: &Transaction) {
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{FINAL_TAG, FinalPacketTerms, TAG};
        let parent = Hash64::from_u64_word(112);
        let terms = FinalPacketTerms { claim, marker: Hash64::from_u64_word(113), deadline_exclusive: daa + 1 };
        let group = [carrier(FINAL_TAG), carrier(&reference.payload), carrier(&[TAG.as_slice(), &[1]].concat())];
        let transactions: Vec<_> = group
            .into_iter()
            .enumerate()
            .map(|(index, mut tx)| {
                let source = kaspa_consensus_core::tx::TransactionOutpoint::new(parent, index as u32);
                tx.inputs.push(TransactionInput::new(source, vec![1], 0, 0));
                tx.finalize();
                kaspa_rpc_core::RpcTransaction::from(&tx)
            })
            .collect();
        let bytes = serde_json::to_vec(&serde_json::json!({
            "genesis": params.genesis.hash, "pinned_block": parent, "source_parent": Hash64::from_u64_word(111),
            "public_final": terms, "transactions": transactions,
        }))
        .unwrap();
        assert!(LocalMad2::decode_for(&bytes, params, daa, Some(true)).is_err());
        let packet = LocalMad2::decode_for(&bytes, params, daa, Some(false)).unwrap().unwrap();
        assert!(Enrollment::for_packet(params, daa, &packet).unwrap().is_none());
        let matches = |at, marker| packet.matches_admission(parent, at, marker, &packet.transactions);
        assert!(matches(daa, Some(terms.marker.as_bytes())));
        assert!(!matches(daa, None));
        assert!(!matches(terms.deadline_exclusive, Some(terms.marker.as_bytes())));
    }

    #[test]
    fn g14_packet_binds_the_one_seat_reply_to_its_claim() {
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::{G14PacketTerms, TAG};
        let (terms, group) = g14_group(20);
        assert!(terms.check_group(&group).is_ok());
        assert!(terms.check_group(&group[..1]).is_err());
        assert!(G14PacketTerms { claim: Hash64::default(), ..terms }.check_group(&group).is_err());
        assert!(terms.check_group(&[carrier(TAG), group[1].clone()]).is_err());
    }

    #[test]
    fn final_packet_requires_its_exact_claim_and_work_disclosure() {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_tb1::qf1_work_carrier::{FINAL_TAG, FinalPacketTerms, TAG},
        };
        let job = Moe2AwardReference {
            claim: Hash64::from_u64_word(3),
            attempt: [4; 32],
            close: Hash64::from_u64_word(5),
            slot: 1,
            reservation: Hash64::from_u64_word(6),
        };
        let terms = FinalPacketTerms { claim: job.claim, marker: Hash64::from_u64_word(7), deadline_exclusive: 20 };
        let group = [carrier(FINAL_TAG), carrier(&job.encode()), carrier(&[TAG.as_slice(), &[1]].concat())];
        assert!(terms.check_group(&group).is_ok());
        assert!(terms.check_group(&group[..2]).is_err());
        assert!(FinalPacketTerms { claim: Hash64::default(), ..terms }.check_group(&group).is_err());
        assert!(terms.check_group(&[carrier(FINAL_TAG), carrier(&job.encode()), carrier(TAG)]).is_err());

        // A fragment already selected from the pool is carried exactly once,
        // in the original order, under the newly reviewed parent and marker.
        let mut signed = group.to_vec();
        for (i, tx) in signed.iter_mut().enumerate() {
            let point = kaspa_consensus_core::tx::TransactionOutpoint::new(job.claim, i as u32);
            tx.inputs.push(TransactionInput::new(point, vec![1], 0, 0));
            tx.finalize();
        }
        let parent = Hash64::from_u64_word(101);
        let packet = LocalMad2 {
            parent,
            reviewed_parent: parent,
            deadline: terms.deadline_exclusive,
            commitment: terms.marker,
            native_marker: false,
            resident_final: true,
            transactions: signed.clone(),
        };
        let selected = packet.combined_selection(&[signed[2].clone(), signed[0].clone()]).unwrap();
        assert_eq!(selected, signed);
        let marker = Some(terms.marker.as_bytes());
        assert!(packet.matches_admission(parent, 19, marker, &selected));
        assert!(!packet.matches_admission(parent, 20, marker, &selected));
        assert!(!packet.matches_admission(job.close, 19, marker, &selected));
        assert!(!packet.matches_admission(parent, 19, None, &selected));
        let mut changed = signed[1].clone();
        changed.inputs[0].signature_script[0] ^= 1;
        changed.finalize();
        assert_eq!(changed.id(), signed[1].id());
        assert!(packet.combined_selection(&[changed]).is_none());
    }

    #[test]
    fn dag_final_under_pressure_keeps_the_signed_group_and_only_independent_transfers() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        let parent = Hash64::from_u64_word(111);
        let mut packet = LocalMad2 {
            parent,
            reviewed_parent: parent,
            deadline: 20,
            commitment: parent,
            native_marker: false,
            resident_final: true,
            transactions: vec![carrier(b"request"), carrier(b"reference"), carrier(b"work")],
        };
        let transfer = |source, index| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(source, index), vec![], 0, 0)],
                vec![],
                0,
                SUBNETWORK_ID_NATIVE,
                0,
                vec![],
            )
        };
        let first = transfer(parent, 1);
        let large = transfer(parent, 2);
        let last = transfer(parent, 3);
        let coinbase = carrier(b"coinbase");
        let original = [first.clone(), packet.transactions[2].clone(), large.clone(), last.clone()];
        let combined = packet.combined_selection(&original).unwrap();
        for axis in 0..3 {
            let mass = |tx: &Transaction| {
                let mut row = [0; 3];
                row[axis] = if tx.id() == coinbase.id() {
                    0
                } else if tx.id() == large.id() {
                    5
                } else {
                    2
                };
                row
            };
            assert!(!fits_mass(combined.iter().map(mass), 10));
            let mut selected = combined.clone();
            let mut cap = [6; 3];
            cap[axis] = 5;
            assert!(packet.fit_resident_final(&mut selected, &coinbase, 10, cap, mass).is_none());
            assert_eq!(selected, combined);
            assert!(packet.fit_resident_final(&mut selected, &coinbase, 5, [6; 3], mass).is_none());
            packet.fit_resident_final(&mut selected, &coinbase, 10, [6; 3], mass).unwrap();
            assert_eq!(&selected[..2], &[first.clone(), last.clone()]);
            assert_eq!(selected[2..], packet.transactions);
            assert!(fits_mass(selected.iter().map(mass), 10));
        }
        let mut tagged = large.clone();
        tagged.payload.push(1);
        tagged.finalize();
        for tail in [tagged, transfer(first.id(), 1), transfer(packet.transactions[0].id(), 1), first.clone()] {
            let mut selected = packet.combined_selection(&[tail, first.clone()]).unwrap();
            assert!(packet.fit_resident_final(&mut selected, &coinbase, 10, [6; 3], |_| [2; 3]).is_none());
        }
        assert!(packet.combined_selection(&[first, large, carrier(b"Court")]).is_none());
        packet.resident_final = false;
        assert!(packet.fit_resident_final(&mut combined.clone(), &coinbase, 10, [6; 3], |_| [2; 3]).is_none());
    }

    #[test]
    fn dag_final_mass_limit_preserves_calendar_floor_and_detects_overflow() {
        let total = [1, 25, 100, 100, 100, 20];
        let ordinary = [0, 6, 20, 10, 30, 10];
        assert_eq!(final_mass_limit(100, total, ordinary), Some([80, 76, 70]));
        assert_eq!(final_mass_limit(75, total, ordinary), Some([55, 65, 45]));
        for axis in 0..6 {
            let mut invalid = ordinary;
            invalid[axis] = total[axis] + 1;
            assert_eq!(final_mass_limit(100, total, invalid), None);
        }
        assert!(!fits_mass([[u64::MAX; 3], [1; 3]].into_iter(), u64::MAX));
    }

    #[test]
    fn fallback_excludes_both_reserved_lineages_and_preserves_unrelated_court_in_order() {
        use kaspa_consensus_core::tx::TransactionOutpoint;
        let proposal = carrier(PROPOSAL_TAG);
        let disclosure = carrier(HEX64_TAG);
        let packet = LocalMad2 {
            reviewed_parent: Hash64::default(),
            parent: Hash64::default(),
            deadline: 7,
            commitment: Hash64::default(),
            native_marker: false,
            resident_final: false,
            transactions: vec![proposal.clone(), disclosure.clone()],
        };
        let spend = |parent: &Transaction, tag: u8| {
            Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(TransactionOutpoint::new(parent.id(), 0), vec![], 0, 0)],
                vec![],
                0,
                SUBNETWORK_ID_NATIVE,
                0,
                vec![tag],
            )
        };
        let court = carrier(b"COURT");
        let independent = spend(&court, 1);
        let child = spend(&proposal, 2);
        let grandchild = spend(&child, 3);
        let disclosure_child = spend(&disclosure, 4);
        let originals = [grandchild, court.clone(), child, independent.clone(), proposal, disclosure_child.clone()];
        assert!(packet.combined_selection(&originals).is_none());
        let filtered = packet.ordinary_without_reserved(&originals).unwrap();
        assert_eq!(filtered.iter().map(hash).collect::<Vec<_>>(), [hash(&court), hash(&independent), hash(&disclosure_child)]);
        assert!(packet.ordinary_without_reserved(&filtered).is_none());
        assert!(packet.ordinary_without_reserved(&[disclosure_child, disclosure]).unwrap().is_empty());
    }

    #[test]
    fn partial_duplicate_and_changed_signed_bytes_cannot_match() {
        let mut proposal = carrier(PROPOSAL_TAG);
        proposal.inputs.push(TransactionInput::new(Default::default(), vec![1], 0, 0));
        proposal.finalize();
        let disclosure = carrier(HEX64_TAG);
        let packet = LocalMad2 {
            reviewed_parent: Hash64::default(),
            parent: Hash64::default(),
            deadline: 7,
            commitment: Hash64::default(),
            native_marker: false,
            resident_final: false,
            transactions: vec![proposal.clone(), disclosure.clone()],
        };
        let normal = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![5]);
        let combined = packet.combined_selection(std::slice::from_ref(&normal)).unwrap();
        assert_eq!(combined.iter().map(hash).collect::<Vec<_>>(), [hash(&normal), hash(&proposal), hash(&disclosure)]);
        assert!(packet.exact_carriers(&combined));
        assert!(packet.combined_selection(&[carrier(b"Court")]).is_none());
        let mut conflicting = normal;
        conflicting.inputs.push(proposal.inputs[0].clone());
        conflicting.finalize();
        assert!(packet.combined_selection(&[conflicting]).is_none());
        assert!(fits_mass([[4, 6, 0], [6, 1, 10]].into_iter(), 10));
        for over in [[7, 0, 0], [0, 5, 0], [0, 0, 11]] {
            assert!(!fits_mass([[4, 6, 0], over].into_iter(), 10));
        }
        let ordered = [disclosure.clone(), proposal.clone()];
        let marker = Some(packet.commitment.as_bytes());
        assert!(packet.matches_admission(packet.parent, 6, marker, &ordered));
        assert!(!packet.matches_admission(Hash64::from_bytes([1; 64]), 6, marker, &ordered));
        assert!(!packet.matches_admission(packet.parent, 7, marker, &ordered));
        assert!(!packet.matches_admission(packet.parent, 6, None, &ordered));
        assert!(!packet.matches_admission(packet.parent, 6, Some([1; 64]), &ordered));
        assert!(packet.ordinary_without_reserved(std::slice::from_ref(&proposal)).unwrap().is_empty());
        assert!(!packet.exact_carriers(std::slice::from_ref(&proposal)));
        assert!(!packet.exact_carriers(&[proposal.clone(), proposal.clone()]));
        proposal.inputs[0].signature_script[0] = 2;
        proposal.finalize();
        assert_eq!(proposal.id(), packet.transactions[0].id());
        assert!(!packet.exact_carriers(&[proposal, disclosure]));
    }
}

#[cfg(test)]
mod candidate_tests;
