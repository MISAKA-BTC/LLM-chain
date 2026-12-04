//! Produce or independently replay a registered HEX64 Original at a pinned public chain point.
use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
use std::io::Read;
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_model_market_v1::moe2::{
        award_reference::{Moe2AwardReference, Moe2AwardSource},
        settlement::Moe2ExecSlot,
    },
    palw_prompt_ids_v1::prompt_token_ids_root_v1,
    palw_qf1::{attempt, decoder_spec::DecoderSpec},
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::{exec_close_carrier::ExecCloseCarrier, exec_registration::*, panel_reply_carrier::*, qf1_original_carrier::*},
    palw_tokenizer_rendering_v1::palw_tokenizer_raw_commitment_v1,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::exec_input::material_request::{LOCAL_ORIGINAL_DOMAIN, LocalOriginalBody};
use misaka_palw_tir_exec::{
    TirExecutor,
    node::{TirArtifactV1, decoder_trace::DecoderPositionTrace, decoder_work::DecoderWork},
    readout::DecoderReadout,
};
use serde::Deserialize;
use std::{fs::File, io::{BufWriter, Write}, path::{Path, PathBuf}};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    close_block: SourceBody,
    slot: u64,
    artifact: Option<PathBuf>,
    tokenizer: Option<PathBuf>,
    job: Option<PathBuf>,
    /// Optional local copies to compare with the disclosure in the certified EXEC close.
    base: Option<PathBuf>,
    frame: Option<PathBuf>,
    operation: Operation,
}

/// Existing requests name a JSON block file. A hash selects authenticated
/// retained Court material, or the node's verified block body when online.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum SourceBody {
    File(PathBuf),
    Selected { block_hash: Hash64 },
    #[serde(skip)]
    Loaded(Box<kaspa_consensus_core::block::Block>),
}

impl SourceBody {
    async fn resolve_online(
        &mut self, client: &kaspa_wrpc_client::KaspaRpcClient, state: &PalwChainStateV2,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if let Self::Selected { block_hash } = self {
            let block = match state.qf1_retained_source_body(*block_hash)? {
                Some(block) => block,
                None => fetch_authenticated_body(client, *block_hash).await?,
            };
            *self = Self::Loaded(Box::new(block));
        }
        Ok(())
    }

    fn open(self, state: &PalwChainStateV2) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
        match self {
            Self::File(path) => accepted_body(&path, 64 << 20),
            Self::Loaded(block) => Ok(*block),
            Self::Selected { block_hash } => state.qf1_retained_source_body(block_hash)?
                .ok_or_else(|| format!("missing retained body {block_hash}; supply a block file for offline use").into()),
        }
    }
}

impl Request {
    fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(&read(path, 64 << 10)?)?)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelResponsibilityFunding {
    bond: TransactionOutpoint,
    owner_seed: PathBuf,
    fee: Funding,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplierOffer {
    signer_seed: PathBuf,
    bond: kaspa_consensus_core::tx::TransactionOutpoint,
    lot: u64,
    principal: u64,
    maximum_total_fee: u64,
    max_until_exclusive: u64,
    response_inputs: [kaspa_consensus_core::tx::TransactionOutpoint; 2],
    /// Offline preview in signed input order. Online preparation reads both
    /// values from the pinned node, regardless of these optional previews.
    response_utxos: Option<[UtxoEntry; 2]>,
    response_fees: [u64; 2],
    reuse_response_change: bool,
    publication_fee: Funding,
}

#[derive(Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    MaterialRequestStatus { claim: Hash64, actor: Hash64 },
    MaterialReply { claim: Hash64, actor: Hash64, request_block: Hash64, payload: PathBuf, fees: [Funding; 2] },
    Challenge {
        original_block: SourceBody,
        evidence: Challenge,
        /// If present, fund the selected seat's notice. The Court disclosure
        /// may then be submitted separately with its own fee inputs.
        notice_panel_seed: Option<PathBuf>,
        fees: [Funding; 2],
    },
    Mine {
        owner_seed: PathBuf,
        producer_seed: PathBuf,
        producer_bond: kaspa_consensus_core::tx::TransactionOutpoint,
        supplier: Option<SupplierOffer>,
        fees: [Funding; 3],
    },
    Original {
        owner_seed: PathBuf,
        producer_seed: PathBuf,
        producer_bond: kaspa_consensus_core::tx::TransactionOutpoint,
        supplier: Option<SupplierOffer>,
        fees: [Funding; 3],
    },
    Award { original_block: SourceBody, source_block: Option<PathBuf>, job_token_ids: Option<Vec<u32>>, fees: [Funding; 3] },
    Final {
        original_block: SourceBody,
        job_token_ids: Option<Vec<u32>>,
        fees: [Funding; 3],
    },
    Replay {
        original_block: SourceBody,
        panel_seed: PathBuf,
        replay_directory: Option<PathBuf>,
        responsibility: Option<PanelResponsibilityFunding>,
        fees: [Funding; 2],
    },
}

pub fn check_fee_inputs(state: &PalwChainStateV2, fees: &[Funding]) -> Result<(), &'static str> {
    for (i, fee) in fees.iter().enumerate() {
        if state.bond(&PalwBondKeyV2(fee.point)).is_some() {
            return Err("paid HEX64 fees require UTXOs outside registered bonds");
        }
        if fees[..i].iter().any(|previous| previous.point == fee.point) {
            return Err("paid HEX64 fee inputs must be distinct");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "relation", rename_all = "snake_case", deny_unknown_fields)]
enum Challenge {
    TirLane { witness: PathBuf },
    ExecInput { disclosure: PathBuf },
    End { opening: PathBuf },
    EarlyEos { opening: PathBuf },
    PositionGeometry { position: u32, headers: PathBuf, record: PathBuf, trace_path: PathBuf },
    Geometry { position: u32, occurrence: u32, node: u16, lane: u32, tile: PathBuf },
    Readout { position: u32, lane: u32, tile: PathBuf, row: PathBuf },
    Decision { position: u32, selected: u32, candidate: u32, chosen_tile: PathBuf, candidate_tile: PathBuf, answer_path: PathBuf },
}

impl Challenge {
    fn disclosure(
        self,
    ) -> Result<(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation, Vec<u8>), Box<dyn std::error::Error>> {
        use kaspa_consensus_core::{
            palw_qf1::{hex64_terminal::MAX_READOUT_OPENING_BYTES, hex64_tiles::MAX_TICKET_TILE_BYTES},
            palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation,
        };
        let mut wire = Vec::new();
        let tile = |wire: &mut Vec<u8>, path: &Path| -> Result<(), Box<dyn std::error::Error>> {
            let bytes = read(path, MAX_TICKET_TILE_BYTES)?;
            wire.extend_from_slice(&u32::try_from(bytes.len())?.to_le_bytes());
            wire.extend_from_slice(&bytes);
            Ok(())
        };
        let relation = match self {
            Self::TirLane { witness } => {
                wire = read(&witness, kaspa_consensus_core::palw_qf1::hex64_history::MAX_LOCAL_FILING_BYTES)?;
                if !wire.starts_with(b"PALWHCW1") { return Err("expected a complete local TIR witness".into()); }
                Qf1TerminalRelation::TirLane
            }
            Self::ExecInput { disclosure } => {
                wire = read(&disclosure, Qf1TerminalRelation::ExecInput.max_disclosure_bytes())?;
                Qf1TerminalRelation::ExecInput
            }
            Self::End { opening } => {
                wire = read(&opening, Qf1TerminalRelation::End.max_disclosure_bytes())?;
                Qf1TerminalRelation::End
            }
            Self::EarlyEos { opening } => {
                wire = read(&opening, Qf1TerminalRelation::EarlyEos.max_disclosure_bytes())?;
                Qf1TerminalRelation::EarlyEos
            }
            Self::PositionGeometry { position, headers, record, trace_path } => {
                wire.push(1);
                wire.extend(position.to_le_bytes());
                let headers = read(&headers, 4 * 72)?;
                if headers.len() != 4 * 72 {
                    return Err("expected four HEX64 work commitments".into());
                }
                wire.extend(headers);
                let bytes = read(&record, MAX_TICKET_TILE_BYTES)?;
                wire.extend(u16::try_from(bytes.len())?.to_le_bytes());
                wire.extend(bytes);
                wire.extend(read(&trace_path, 64 * 64)?);
                Qf1TerminalRelation::TraceGeometry
            }
            Self::Geometry { position, occurrence, node, lane, tile } => {
                wire.push(0);
                wire.extend(position.to_le_bytes());
                wire.extend(occurrence.to_le_bytes());
                wire.extend(node.to_le_bytes());
                wire.extend(lane.to_le_bytes());
                wire.extend(read(&tile, MAX_TICKET_TILE_BYTES)?);
                Qf1TerminalRelation::TraceGeometry
            }
            Self::Readout { position, lane, tile: numerical, row } => {
                wire.extend(position.to_le_bytes());
                wire.extend(lane.to_le_bytes());
                tile(&mut wire, &numerical)?;
                wire.extend(read(&row, MAX_READOUT_OPENING_BYTES)?);
                Qf1TerminalRelation::ReadoutChunk
            }
            Self::Decision { position, selected, candidate, chosen_tile, candidate_tile, answer_path } => {
                for value in [position, selected, candidate] {
                    wire.extend(value.to_le_bytes());
                }
                tile(&mut wire, &chosen_tile)?;
                tile(&mut wire, &candidate_tile)?;
                wire.extend(read(&answer_path, 32 * 64)?);
                Qf1TerminalRelation::DecodeDecision
            }
        };
        Ok((relation, wire))
    }
}

fn infer(
    artifact: &TirArtifactV1,
    descriptor: Hash64,
    attempt: [u8; 32],
    tokens: &[u32],
    limit: u32,
    eos: Option<u32>,
    mut journal: Option<&mut dyn Write>,
    mut archive: Option<(&mut File, u32)>,
) -> Result<(LocalOriginalBody, Vec<u32>), Box<dyn std::error::Error>> {
    let (&first, rest) = tokens.split_first().ok_or("empty HEX64 input")?;
    let source = DecoderReadout::resolve(artifact.plan())?;
    let mut work = DecoderWork::new(attempt, descriptor.as_bytes(), tokens, source.width)?;
    artifact.check_weights_unmodified()?;
    let mut exec = TirExecutor::new(artifact.plan(), artifact.params())?;
    let mut remaining = rest.iter().copied();
    let mut token = first;
    let mut generated = Vec::new();
    let mut row = Vec::new();
    let mut archive_offset = 0u64;
    loop {
        let pos = exec.pos();
        let next = remaining.next();
        let mut trace = DecoderPositionTrace::new(pos);
        if let Some((_, limit)) = &archive { trace.retain_position(*limit); }
        if next.is_some() {
            exec.step(token, &mut trace)?;
        } else {
            trace.observe_readout(source.slot);
            source.step_with_trace(&mut exec, token, &mut row, &mut trace)?;
        }
        let (tiles, root) = trace.commitment(&descriptor.as_bytes())?;
        let first_tile = trace.readout_first_tile();
        work.position(pos, tiles, root, first_tile.map(|index| (index, row.as_slice())))?;
        if let Some(out) = journal.as_deref_mut() {
            let mut entry = serde_json::json!({"position":pos,"token":token,"tiles":tiles,"root":root,
                "readoutFirstTile":first_tile,"readoutHex":first_tile.map(|_| hex(&row))});
            if let Some((file, _)) = archive.as_mut() {
                let bytes = trace.take_position_archive().ok_or("missing captured position")?;
                file.write_all(&bytes)?;
                entry["tileOffset"] = archive_offset.into();
                archive_offset = archive_offset.checked_add(bytes.len() as u64).ok_or("tile offset overflow")?;
            }
            write_replay_row(out, &entry)?;
        }
        if let Some(input) = next {
            token = input;
            continue;
        }
        let (_, logits) = exec.logits();
        if logits.len() == 0 {
            return Err("empty HEX64 logits".into());
        }
        let mut best = 0;
        for index in 1..logits.len() {
            if logits.get(index) > logits.get(best) {
                best = index;
            }
        }
        token = u32::try_from(best)?;
        generated.push(token);
        if Some(token) == eos || generated.len() == limit as usize {
            break;
        }
    }
    let result = work.finish(&generated, eos, limit)?;
    artifact.check_weights_unmodified()?;
    Ok((LocalOriginalBody { counts: result.counts, roots: result.roots, ticket: result.ticket }, generated))
}

fn write_replay_row(out: &mut dyn Write, row: &serde_json::Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, row)?;
    out.write_all(b"\n")
}

fn retain_record(file: tempfile::NamedTempFile, directory: &Path, name: &str) -> std::io::Result<PathBuf> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let path = directory.join(name);
    file.as_file().sync_all()?;
    match file.persist_noclobber(&path) {
        Ok(_) => (),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let mut pending = File::open(e.file.path())?;
            let mut saved = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
            let remaining = pending.metadata()?.len();
            if !saved.metadata()?.is_file() || saved.metadata()?.len() != remaining {
                return Err(std::io::Error::other("conflicting G14 duty record"));
            }
            let mut a = [0; 8192];
            let mut b = [0; 8192];
            loop {
                let n = pending.read(&mut a)?;
                if n == 0 { break; }
                saved.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] { return Err(std::io::Error::other("conflicting G14 duty record")); }
            }
        }
        Err(e) => return Err(e.error),
    }
    File::open(directory)?.sync_all()?;
    Ok(path)
}

// Keep the signing decision with the seat's key, independently of where an
// operator puts a large trace or the request JSON.
fn reserve_panel_result(seed_path: &Path, duty: &[u8; 64], approves: bool) -> std::io::Result<()> {
    let key = seed_path.canonicalize()?;
    let directory = key.parent().ok_or_else(|| std::io::Error::other("missing signer directory"))?;
    let mut record = tempfile::NamedTempFile::new_in(directory)?;
    record.write_all(if approves { b"approve" } else { b"mismatch" })?;
    retain_record(record, directory, &format!("g14-decision-{}", hex(duty)))?;
    Ok(())
}

// The native reply marker includes the signature bytes. Keep the first
// successfully persisted randomized signature so retries reproduce that marker.
fn retained_panel_approval(
    seed_path: &Path, duty: &[u8; 64], panel: &ml_dsa_87::MLDSA87KeyPair,
) -> std::io::Result<ml_dsa_87::MLDSA87Signature> {
    use std::{io::{Error, ErrorKind}, os::unix::fs::OpenOptionsExt};
    reserve_panel_result(seed_path, duty, true)?;
    let seed = seed_path.canonicalize()?;
    let directory = seed.parent().ok_or_else(|| Error::other("missing signer directory"))?;
    let path = directory.join(format!("g14-approval-{}", hex(duty)));
    let message = replay_message(duty, actor_id(&panel.verification_key));
    let open = || File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path);
    let mut saved = match open() {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let sig = ml_dsa_87::sign(&panel.signing_key, &message, REPLAY_SIGNATURE_DOMAIN, randomness()?)
                .map_err(|_| Error::other("G14 signature"))?;
            let mut pending = tempfile::NamedTempFile::new_in(directory)?;
            pending.write_all(sig.as_slice())?;
            pending.as_file().sync_all()?;
            match pending.persist_noclobber(&path) {
                Ok(_) => (),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.error),
            }
            open()?
        }
        Err(e) => return Err(e),
    };
    let mut bytes = [0; 4627];
    let metadata = saved.metadata()?;
    if !metadata.is_file() || metadata.len() != bytes.len() as u64 {
        return Err(Error::other("invalid retained G14 approval size"));
    }
    saved.read_exact(&mut bytes)?;
    let signature = ml_dsa_87::MLDSA87Signature::new(bytes);
    ml_dsa_87::verify(&panel.verification_key, &message, REPLAY_SIGNATURE_DOMAIN, &signature)
        .map_err(|_| Error::other("retained G14 approval differs from the duty or seat"))?;
    File::open(directory)?.sync_all()?;
    Ok(signature)
}

/// Reopen the G14 work and Court state at the DAA used for this Final review.
pub fn review_final(
    params: &Params, state: &PalwChainStateV2, parent: Hash64, daa: u64, source: Moe2AwardSource<'_>,
    close: &kaspa_consensus_core::block::Block, original: &kaspa_consensus_core::block::Block, disclosure: &[u8],
) -> Result<[u8; 64], Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{palw_state_v2::Qf1TerminalUpdate, palw_tb1::qf1_work_carrier::resolve_final_work};
    if !params.palw_fow1_public_final_active_at(daa) {
        return Err("public FOW1 Final is inactive".into());
    }
    let (_, deadline) = state.qf1_original_receipt(source.reference.claim).ok_or("missing Final Original")?;
    let post_final = daa < deadline && params.is_paid_devnet()
        && state.tb1_certified_exec(parent, source.reference.close)
            .and_then(|(receipt, _)| ExecCloseCarrier::read_accepted_registration(close, &receipt, source.reference.slot).ok())
            .is_some_and(|(_, registration, _)| registration.post_final.is_some());
    if (daa < deadline && !post_final) || state.tb1_exec_certificate(source.reference.close).is_none() {
        return Err("Final requires the EXEC certificate and a closed Court window".into());
    }
    source.reference.check_parent_reservation(state, daa)?;
    if state.private_moe2_attempt_work(&source.reference.attempt).is_some() {
        return Err("Final attempt already attributed to settled work".into());
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let work = resolve_final_work(&network.as_bytes(), state, source, close, original, disclosure)
        .map_err(|why| format!("invalid HEX64 Final disclosure: {why:?}"))?;
    Qf1TerminalUpdate::fow1_final_marker(state, parent, daa, &work, params.palw_current_protocol_cut())
        .ok_or_else(|| "Final requires a completed replay, closed Court window and eligible funded work".into())
}

pub fn prepare(params: &Params, state: &PalwChainStateV2, path: &Path) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_at(params, state, path, None)
}

/// Online callers also pin the selected child that commits the supplied parent state.
pub fn prepare_at(params: &Params, state: &PalwChainStateV2, path: &Path, pinned_block: Option<Hash64>)
    -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_with_tip(params, state, path, Request::load(path)?, pinned_block, None, None)
}

pub fn prepare_at_header(params: &Params, state: &PalwChainStateV2, path: &Path, header: &kaspa_rpc_core::RpcHeader)
    -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    prepare_with_tip(params, state, path, Request::load(path)?, Some(header.hash), Some(InclusionClock::after(header.blue_score, header.daa_score)), None)
}

pub async fn fetch_authenticated_body(
    client: &kaspa_wrpc_client::KaspaRpcClient, hash: Hash64,
) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let block = kaspa_consensus_core::block::Block::try_from(client.get_block(hash, true).await?)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, hash)
        .map_err(|e| format!("cannot authenticate the requested block {hash}: {e:?}"))?;
    Ok(block)
}

pub async fn candidate_clock(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, header: &kaspa_rpc_core::RpcHeader, fee: &Funding,
) -> Result<(u64, u64), Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let address = kaspa_txscript::extract_script_pub_key_address(&fee.output.script_public_key, params.prefix())?;
    let template = client.get_block_template(address, Vec::new()).await?;
    let block = kaspa_consensus_core::block::Block::try_from(template.block)?;
    if !template.is_synced || !block.header.direct_parents().contains(&header.hash)
        || block.header.blue_score <= header.blue_score || block.header.daa_score < header.daa_score
        || client.get_block_dag_info().await?.sink != header.hash
    {
        return Err("paid HEX64 preparation requires a synchronized candidate following the selected tip".into());
    }
    Ok((block.header.blue_score, block.header.daa_score))
}

async fn read_supplier_inputs(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    bond: PalwBondKeyV2, inputs: [TransactionOutpoint; 2], tip: Hash64,
) -> Result<[UtxoEntry; 2], Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    if inputs[0] == inputs[1] || client.get_block_dag_info().await?.sink != tip { return Err("invalid response pair or changed tip".into()); }
    let owner = state.bond(&bond).ok_or("missing material supplier bond")?;
    let payload = kaspa_hashes::blake2b_512_address_payload(&owner.pubkey);
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payload.as_bytes());
    let address = kaspa_txscript::extract_script_pub_key_address(&script, params.prefix())?;
    let mut found = [None, None];
    let mut cursor = String::new();
    loop {
        let page = client.get_utxos_by_address_page(address.clone(), cursor.clone(), 128).await?;
        for row in page.entries {
            let point = TransactionOutpoint::from(row.outpoint);
            if let Some(i) = inputs.iter().position(|input| *input == point)
                && found[i].replace(UtxoEntry::from(row.utxo_entry)).is_some() { return Err("duplicate indexed response input".into()); }
        }
        if found.iter().all(Option::is_some) || page.next_cursor.is_empty() { break; }
        if page.next_cursor == cursor { return Err("response input index cursor stalled".into()); }
        cursor = page.next_cursor;
    }
    if client.get_block_dag_info().await?.sink != tip { return Err("selected tip changed during response funding review".into()); }
    let [Some(response), Some(reference)] = found else { return Err("both signed supplier inputs must be unspent".into()); };
    Ok([response, reference])
}

pub async fn check_submitted_supplier_inputs(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    (terms, funding, local): (kaspa_consensus_core::palw_tb1::material_supplier::SupplierTerms,
        kaspa_consensus_core::palw_tb1::material_supplier::SupplierFunding,
        kaspa_consensus_core::palw_tb1::winner_capacity::LocalEvidencePolicy), tip: Hash64,
) -> Result<(), Box<dyn std::error::Error>> {
    let entries = read_supplier_inputs(client, params, state, terms.bond, funding.inputs, tip).await?;
    if !funding.covers_registration(params, state, terms, local,
        |input| funding.inputs.iter().position(|outpoint| outpoint == input).map(|i| entries[i].clone())) {
        return Err("response inputs cannot fund all admitted material turns with protected change".into());
    }
    Ok(())
}

/// The selected header commits its parent's state, so its own Original may not
/// yet be visible in the authenticated slot index.
pub async fn prepare_online(
    client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params, state: &PalwChainStateV2,
    path: &Path, header: &kaspa_rpc_core::RpcHeader,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let mut request = Request::load(path)?;
    request.close_block.resolve_online(client, state).await?;
    if let Operation::Mine { supplier: Some(offer), .. } | Operation::Original { supplier: Some(offer), .. } = &mut request.operation {
        let close = request.close_block.open(state)?;
        let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("missing selected EXEC close")?;
        let (_, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot)
            .map_err(|_| "invalid certified supplier slot")?;
        if registration.local_evidence_policy.is_some() {
            offer.response_utxos = Some(read_supplier_inputs(client, params, state, PalwBondKeyV2(offer.bond),
                offer.response_inputs, header.hash).await?);
        }
        request.close_block = SourceBody::Loaded(Box::new(close));
    }
    match &mut request.operation {
        Operation::Replay { original_block, .. } | Operation::Challenge { original_block, .. }
        | Operation::Final { original_block, .. } | Operation::Award { original_block, .. } => {
            original_block.resolve_online(client, state).await?;
        }
        _ => {}
    }
    let tip_body = if matches!(&request.operation, Operation::Mine { .. } | Operation::Original { .. }
        | Operation::Award { source_block: None, .. }) {
        Some(fetch_authenticated_body(client, header.hash).await?)
    } else {
        None
    };
    let template_fee = match &request.operation {
        Operation::Mine { fees, .. } | Operation::Original { fees, .. } | Operation::Final { fees, .. }
        | Operation::Award { fees, .. } => Some(&fees[0]),
        Operation::Replay { fees, .. } | Operation::Challenge { fees, .. } | Operation::MaterialReply { fees, .. } => Some(&fees[0]),
        _ => None,
    };
    let clock = if let Some(fee) = template_fee {
        let (blue, daa) = candidate_clock(client, params, header, fee).await?;
        InclusionClock { earliest_blue: Some(blue), daa }
    } else {
        InclusionClock::after(header.blue_score, header.daa_score)
    };
    prepare_with_tip(params, state, path, request, Some(header.hash), Some(clock), tip_body.as_ref())
}

struct InclusionClock {
    earliest_blue: Option<u64>,
    daa: u64,
}

impl InclusionClock {
    // Offline callers have only a parent. Blue advances by at least one,
    // while a child may have the same DAA score.
    fn after(parent_blue: u64, parent_daa: u64) -> Self {
        Self { earliest_blue: parent_blue.checked_add(1), daa: parent_daa }
    }
}

fn prepare_with_tip(
    params: &Params, state: &PalwChainStateV2, path: &Path, request: Request, pinned_block: Option<Hash64>,
    clock: Option<InclusionClock>, tip_body: Option<&kaspa_consensus_core::block::Block>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected chain point")?;
    let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
    let fees: &[Funding] = match &request.operation {
        Operation::MaterialRequestStatus { .. } => &[],
        Operation::MaterialReply { fees, .. } | Operation::Challenge { fees, .. } | Operation::Replay { fees, .. } => fees,
        Operation::Mine { fees, .. } | Operation::Original { fees, .. } | Operation::Final { fees, .. } | Operation::Award { fees, .. } => fees,
    };
    check_fee_inputs(state, fees)?;
    let close = request.close_block.open(state)?;
    let (receipt, cert) = state.tb1_certified_exec(point.block, close.hash()).ok_or("missing selected EXEC certificate")?;
    let (context, registration, _) =
        ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot).map_err(|_| "invalid certified EXEC slot")?;
    let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, accepted, source } = registration.profile else {
        return Err("slot has no registered HEX64 job".into());
    };
    if state.tb1_hex64_descriptor(close.hash(), accepted) != Some(descriptor) {
        return Err("registration differs from the certified descriptor".into());
    }
    let attempt = attempt(context, &cert.beacon_seed())?;
    let slot = Moe2ExecSlot {
        registration: registration.key,
        slot: request.slot,
        close: close.hash(),
        close_daa: close.header.daa_score,
        quote: registration.quote.ok_or("missing paid quote")?,
    };
    // The selected header commits its parent state. A new Original can only
    // be included after the header itself, even if that parent still had time.
    let clock = clock.unwrap_or_else(|| InclusionClock::after(point.blue_score, point.daa_score));
    let intake_daa = clock.daa;
    if matches!(&request.operation, Operation::Mine { .. } | Operation::Original { .. }) {
        let earliest_blue = clock.earliest_blue.ok_or("no possible child blue score")?;
        Qf1OriginalAdmission::check_certified_slot_open(state, close.hash(), request.slot, earliest_blue)?;
        if let Some(tip) = tip_body
            && Qf1OriginalAdmission::tip_carries_slot(&chain, state, &close, request.slot, tip)
        {
            return Err("selected tip already carries an Original for this EXEC slot; recheck its receipt on the next selected block".into());
        }
        let funding = Moe2AwardReference::for_slot(Hash64::default(), attempt, &slot);
        if registration.ticket_qualified_panel {
            check_winner_funding(funding, state, intake_daa, &registration, close.header.daa_score)?;
            winner_material_decoder(&close, descriptor, &registration, state, funding)?;
        } else {
            funding.check_parent_reservation(state, intake_daa)?;
        }
        if !(registration.open_daa..registration.deadline_exclusive_daa).contains(&intake_daa)
            || !state.model_mining_authorized_at_cut(registration.class_id, intake_daa, params.palw_current_protocol_cut())
            || !state.effective_admission_receipt_at_cut(registration.class_id, intake_daa, params.palw_current_protocol_cut())
                .is_some_and(|(block, decision)| block == accepted && decision.yes && decision.proposal.descriptor == descriptor)
        {
            return Err("Original intake closed".into());
        }
    }
    let config = Config::new(params.clone());
    if let Operation::MaterialRequestStatus { claim, actor } | Operation::MaterialReply { claim, actor, .. } = &request.operation {
        use kaspa_consensus_core::palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, material_reply_marker, material_reply_max_bytes};
        let (claim, actor) = (*claim, *actor);
        let case = state.qf1_pending_material_case_at(claim, actor, intake_daa)?.ok_or("no live material request")?;
        let (block, original_deadline) = state.qf1_original_receipt(claim).ok_or("missing selected Original")?;
        let reference = Moe2AwardReference::for_slot(claim, attempt, &slot);
        if !registration.ticket_qualified_panel || case.attempt() != attempt
            || !state.qf1_panel_intake_slot_matches(close.hash(), request.slot, claim, block)
        {
            return Err("material request differs from selected winner or EXEC slot".into());
        }
        let (trace_root, trace_count) = case.trace_commitment();
        let mut output = serde_json::json!({"point":point.block,"claim":claim,"originalBlock":block,"actor":actor,"request":case.request_block(),
            "descriptor":descriptor,"attempt":hex(&attempt),"traceRoot":trace_root,"traceCount":trace_count,
            "traceIndex":case.trace_index(),"deadline":original_deadline,"requestDeadline":case.deadline(),"reviewDaa":intake_daa});
        let Operation::MaterialReply { request_block, payload, fees: [a, b], .. } = request.operation else {
            return Ok(output);
        };
        if request_block != case.request_block() { return Err("selected material request changed".into()); }
        let payload = read(&payload, material_reply_max_bytes(MAX_TRACE_PATH_DEPTH))?;
        case.check_public_reply(claim, actor, Some(descriptor), &payload).ok_or("opening differs from requested position")?;
        let marker = material_reply_marker(claim, request_block, &payload);
        let transactions = [fund(&config, a, payload)?, fund(&config, b, reference.encode().to_vec())?];
        output["marker"] = serde_json::json!(hex(&marker));
        output["transactions"] = serde_json::json!(transactions);
        return Ok(output);
    }
    if let Operation::Challenge { original_block, evidence, notice_panel_seed, fees: [a, b] } = request.operation {
        use kaspa_consensus_core::{
            palw_qf1::{hex64_terminal, hex64_tiles},
            palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation},
        };
        let original = original_block.open(state)?;
        let reference =
            Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?.reference;
        reference.check_execution_slot(reference.claim, attempt, &slot)?;
        let (block, deadline) = state.qf1_original_receipt(reference.claim).ok_or("missing admitted Original")?;
        let filing_end = (if state.qf1_split_open(reference.claim) {state.qf1_hard_end(reference.claim)} else {state.qf1_filing_end(reference.claim)}).ok_or("missing Court filing window")?;
        if block != original.hash() || !(registration.open_daa..filing_end).contains(&intake_daa)
            || state.qf1_court_outcome(reference.claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted) {
            return Err("challenge outside admitted Original or window".into());
        }
        let body = Qf1OriginalCarrier::from_block(&original).map_err(|_| "missing Original body")?;
        if signing_id(&chain, &registration.key, request.slot, &attempt, body.body) != reference.claim {
            return Err("Original identity differs from selected receipt".into());
        }
        let ticket = body.body.last_chunk::<32>().ok_or("short Original ticket")?;
        let (relation, disclosure) = evidence.disclosure()?;
        if relation != Qf1TerminalRelation::TirLane && state.qf1_filing_end(reference.claim).is_none_or(|end| intake_daa >= end) {
            return Err("ordinary Court filing window has ended".into());
        }
        if matches!(relation, Qf1TerminalRelation::TirLane | Qf1TerminalRelation::ExecInput) {
            if notice_panel_seed.is_some() || !registration.ticket_qualified_panel {
                return Err("direct decoder evidence requires an admitted winning Original".into());
            }
            let packet = if relation == Qf1TerminalRelation::TirLane {
                // Keep the local witness intact. The Node codec selects either
                // direct filing or the next missing bounded carrier.
                Qf1TerminalCarrier::prepared_history_filing_for(chain, state, reference.claim, &original, &close,
                    &disclosure, params, intake_daa, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&a.output.script_public_key))?
            } else {
                let payload = Qf1TerminalCarrier { relation, original_block: block, disclosure: &disclosure }
                    .encode().map_err(|_| "invalid EXEC input disclosure")?;
                Qf1TerminalCarrier::checked_history_filing(chain, state, reference.claim, &original, &close, &payload, params, intake_daa)?
            };
            let [payload, reference_payload] = packet.ok_or("no eligible Court filing step for this witness")?;
            if payload.starts_with(kaspa_consensus_core::palw_tb1::split_filing::TAG) && a.output.script_public_key != b.output.script_public_key {
                return Err("split filing and reference require the same authorized payer".into());
            }
            let final_filing = payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::TAG);
            let txs = [fund(&config, a, payload)?, fund(&config, b, reference_payload)?];
            return Ok(serde_json::json!({"point":point.block,"originalBlock":block,"claim":reference.claim,
                "deadline":deadline,"filingEndExclusive":filing_end,"finalFiling":final_filing,"transactions":txs}));
        }
        let payload = Qf1TerminalCarrier { relation, original_block: block, disclosure: &disclosure }
            .encode()
            .map_err(|_| "challenge exceeds Court disclosure bound")?;
        Qf1TerminalCarrier::check_filing_capacity(params, state, reference.claim, disclosure.len())?;
        let refuted = match relation {
            Qf1TerminalRelation::End => matches!(
                hex64_terminal::check_ticket_end(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?,
                hex64_terminal::TerminalOutcome::Mismatch(_)
            ),
            Qf1TerminalRelation::EarlyEos => {
                hex64_terminal::check_ticket_interior_eos(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?
            }
            Qf1TerminalRelation::ReadoutChunk => hex64_tiles::judge_readout(&descriptor.as_bytes(), &attempt, ticket, &disclosure)?,
            Qf1TerminalRelation::TraceGeometry => hex64_tiles::judge_geometry(
                &descriptor.as_bytes(),
                &attempt,
                ticket,
                state.tir_class_v1(&registration.class_id).ok_or("missing registered class")?,
                &disclosure,
            )?,
            Qf1TerminalRelation::DecodeDecision => hex64_tiles::judge_decision(
                &descriptor.as_bytes(),
                &attempt,
                ticket,
                state.tir_class_v1(&registration.class_id).ok_or("missing registered class")?,
                &disclosure,
            )?,
            _ => return Err("unsupported challenge relation".into()),
        };
        if !refuted {
            return Err("opening establishes no computational mismatch".into());
        }
        if let Some(seed_path) = notice_panel_seed {
            use kaspa_consensus_core::palw_tb1::panel_mismatch::{PANEL_MISMATCH_DOMAIN, encode_panel_mismatch, panel_mismatch_message};
            if !relation.allows_mismatch_notice() {
                return Err("this relation requires direct Court disclosure".into());
            }
            let draw = state.qf1_bound_panel_draw(chain, reference.claim, point.block).ok_or("missing selected G14 duty")?;
            let signer = ml_dsa_87::generate_key_pair(seed(&seed_path)?);
            let actor = actor_id(&signer.verification_key);
            if draw.original_block != block
                || draw.deadline != deadline || draw.selected.as_slice() != [actor]
                || state.qf1_panel_approval_block(reference.claim).is_some()
                || state.qf1_court_outcome(reference.claim) != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Pending)
                || state.qf1_panel_mismatch_pending(reference.claim, relation) {
                return Err("notice differs from the live G14 duty or is already pending".into());
            }
            let observation = Hash64::from_bytes(*blake2b_simd::blake2b(&payload).as_array());
            let marker = panel_mismatch_message(&draw, actor, relation, observation);
            reserve_panel_result(&seed_path, &draw.duty, false)?;
            let sig = ml_dsa_87::sign(&signer.signing_key, &marker, PANEL_MISMATCH_DOMAIN, randomness()?)
                .map_err(|_| "G14 mismatch notice signature")?;
            let notice = encode_panel_mismatch(&signer.verification_key, relation, observation, &sig);
            let txs = [fund(&config, a, notice)?, fund(&config, b, reference.encode().to_vec())?];
            return Ok(serde_json::json!({"point":point.block,"claim":reference.claim,"originalBlock":block,
                "deadline":deadline,"filingEndExclusive":filing_end,"observation":observation,"noticeMarker":hex(&marker),"transactions":txs}));
        }
        let txs = [fund(&config, a, payload)?, fund(&config, b, reference.encode().to_vec())?];
        return Ok(serde_json::json!({"point":point.block,"originalBlock":block,"claim":reference.claim,"deadline":deadline,"filingEndExclusive":filing_end,"transactions":txs}));
    }
    let disclosed_ids = match &request.operation {
        Operation::Final { job_token_ids, .. } | Operation::Award { job_token_ids, .. } => job_token_ids.as_deref(),
        _ => None,
    };
    let ids = if let Some(ids) = disclosed_ids {
        if request.job.is_some() || request.tokenizer.is_some() {
            return Err("choose the prior job token opening or the original job and tokenizer".into());
        }
        ids.to_vec()
    } else {
        let job = read(request.job.as_deref().ok_or("missing signed job source")?, 32 << 10)?;
        let tokenizer = read(request.tokenizer.as_deref().ok_or("missing registered tokenizer")?, 32 << 20)?;
        if blake2b_simd::blake2b(&job).as_bytes() != source.as_byte_slice()
            || palw_tokenizer_raw_commitment_v1(&tokenizer) != registration.tokenizer
        {
            return Err("job source or tokenizer differs from the signed slot".into());
        }
        misaka_palw_base0::tokenizer::QwenTokenizer::from_json(&tokenizer)?.encode_without_specials(std::str::from_utf8(&job)?)?
    };
    if ids.len() != registration.job_tokens as usize || prompt_token_ids_root_v1(&ids)? != registration.job {
        return Err("job tokens differ from the signed slot".into());
    }
    if let Operation::Award { original_block, source_block, fees: [a, b, c], .. } = request.operation {
        use kaspa_consensus_core::palw_state_v2::moe3_award;
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{TAG, resolve_moe3_award_work};
        let original = original_block.open(state)?;
        let file_body = source_block.as_deref().map(|path| accepted_body(path, 64 << 20)).transpose()?;
        let source = file_body.as_ref().or(tip_body).ok_or("offline award preparation requires the source block body")?;
        if pinned_block.is_some_and(|pinned| pinned != source.hash()) {
            return Err("MOE3 subsidy source differs from the pinned selected block".into());
        }
        let job = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
        job.reference.check_execution_slot(job.reference.claim, attempt, &slot)?;
        if slot.quote.plan != kaspa_consensus_core::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms {
            return Err("signed HEX64 slot is not a MOE3 award".into());
        }
        // A saved source can be newer than the offline carriage. Its DAA is
        // the lower bound when no synchronized candidate clock is available.
        let award_daa = intake_daa.max(source.header.daa_score);
        check_moe3_award_window(params, state, source, job.reference, original.hash(), award_daa)?;
        let mut disclosure = TAG.to_vec();
        for token in &ids { disclosure.extend_from_slice(&token.to_le_bytes()); }
        let work = resolve_moe3_award_work(&chain, state, job, &close, &original, &disclosure[TAG.len()..])
            .map_err(|why| format!("invalid HEX64 award: {why:?}"))?.key();
        let txs = [
            fund(&config, a, moe3_award::TAG.to_vec())?,
            fund(&config, b, job.reference.encode_with_registration(context).map_err(|_| "invalid signed registration")?)?,
            fund(&config, c, disclosure)?,
        ];
        let txids = txs.iter().cloned().map(kaspa_consensus_core::tx::Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()?.iter().map(|tx| tx.id()).collect::<Vec<_>>();
        return Ok(serde_json::json!({"point":point.block,"close":close.hash(),"certificate":cert.certificate(),
            "slot":request.slot,"attempt":hex(&attempt),"descriptor":descriptor,"result":{"source":source.hash(),
            "sourceParent":point.block,"reviewDaa":award_daa,"claim":job.reference.claim,"work":work,"transactionIds":txids,"transactions":txs}}));
    }
    if let Operation::Final { original_block, fees: [a, b, c], .. } = request.operation {
        use kaspa_consensus_core::palw_tb1::qf1_work_carrier::{FINAL_TAG, TAG};
        let original = original_block.open(state)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
        source.reference.check_execution_slot(source.reference.claim, attempt, &slot)?;
        let mut disclosure = TAG.to_vec();
        for token in ids {
            disclosure.extend_from_slice(&token.to_le_bytes());
        }
        let marker = review_final(params, state, point.block, intake_daa, source, &close, &original, &disclosure[TAG.len()..])?;
        let terms = kaspa_consensus_core::palw_tb1::qf1_work_carrier::FinalPacketTerms::from_review(state, source.reference, intake_daa, marker)?;
        let txs = [
            fund(&config, a, FINAL_TAG.to_vec())?,
            fund(&config, b, source.reference.encode().to_vec())?,
            fund(&config, c, disclosure)?,
        ];
        return Ok(serde_json::json!({"point":point.block,"close":close.hash(),"certificate":cert.certificate(),"slot":request.slot,
            "attempt":hex(&attempt),"descriptor":descriptor,"reviewDaa":intake_daa,"result":{"claim":source.reference.claim,"marker":hex(&marker),"publicFinal":terms,"transactions":txs}}));
    }
    let open_execution = || -> Result<_, Box<dyn std::error::Error>> {
        let artifact_path = request.artifact.as_deref().ok_or("execution requires the registered artifact")?;
        let (layout, base, frame) = kaspa_consensus_core::palw_qf1::certified_hex64_program(&close, descriptor)?;
        for (path, expected) in [(request.base.as_deref(), base), (request.frame.as_deref(), frame)] {
            if let Some(path) = path {
                if read(path, expected.len())?.as_slice() != expected {
                    return Err("local HEX64 preimage differs from the certified EXEC disclosure".into());
                }
            }
        }
        let artifact = TirArtifactV1::open(artifact_path)?;
        if artifact.header().layout.as_slice() != layout {
            return Err("local artifact layout differs from the certified EXEC disclosure".into());
        }
        let decoder = DecoderSpec::open_registered(
            &descriptor.as_bytes(), base, frame,
            registration.class_id,
            registration.model_root,
            &artifact.class()?,
        )?;
        if decoder.spec.tokenizer_id != registration.tokenizer.as_bytes()
            || !decoder.accepts_exec(registration.vocab, registration.max_positions, registration.job_tokens, registration.decode_tokens)
        {
            return Err("local decoder differs from the certified EXEC terms".into());
        }
        let input = decoder.input_tokens(frame, &attempt, &ids)?;
        // Scan tensor bytes only after the class, disclosure and input terms agree.
        let (inventory, leaves) = artifact.inventory_root()?;
        if inventory != registration.model_root || leaves != decoder.spec.inventory_leaves {
            return Err("local weight inventory differs from the certified EXEC terms".into());
        }
        Ok((artifact, decoder, input))
    };
    let mine = matches!(&request.operation, Operation::Mine { .. });
    let packet = match request.operation {
        Operation::MaterialRequestStatus { .. } | Operation::MaterialReply { .. } | Operation::Challenge { .. } | Operation::Final { .. } | Operation::Award { .. } => unreachable!("Final returned before inference"),
        Operation::Mine { owner_seed, producer_seed, producer_bond, supplier, fees: [a, b, c] }
        | Operation::Original { owner_seed, producer_seed, producer_bond, supplier, fees: [a, b, c] } => 'candidate: {
            let owner = ml_dsa_87::generate_key_pair(seed(&owner_seed)?);
            let producer = ml_dsa_87::generate_key_pair(seed(&producer_seed)?);
            let key = PalwBondKeyV2(producer_bond);
            if registration.ticket_qualified_panel {
                let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                    return Err("winner mining requires native state rules".into());
                };
                check_winner_intake_authority(state, &bundle.state, params.palw_current_protocol_cut(), intake_daa,
                    (registration.class_id, accepted, descriptor), key)?;
            }
            let bond = state.bond(&key).ok_or("missing producer bond")?;
            if owner.verification_key.as_slice() != registration.owner
                || producer.verification_key.as_slice() != bond.pubkey.as_slice()
                || bonded_beneficiary(&key, bond.payout_payload) != registration.beneficiary
            {
                return Err("Original signing authority differs".into());
            }
            let attribution = params.palw_qf1_supplier_attribution.filter(|p| close.header.daa_score >= p.from_daa && registration.court_policy.is_some());
            if supplier.is_some() != attribution.is_some() || (registration.local_evidence_policy.is_some() && supplier.is_none()) {
                return Err("funded supplier offer differs from the registered Court policy".into());
            }
            let court = registration.court_policy.map(|policy| {
                policy.deadlines(intake_daa, registration.deadline_exclusive_daa, slot.quote.deadline)
                    .map(|clocks| (policy, clocks)).ok_or("Original too late for signed Court horizons")
            }).transpose()?;
            let supplier = if let (Some(offer), Some(attribution), Some((policy, clocks))) = (supplier, attribution, court) {
                use kaspa_consensus_core::palw_tb1::material_supplier::{SupplierFunding, SupplierTerms};
                check_fee_inputs(state, std::slice::from_ref(&offer.publication_fee))?;
                let spent = [a.point, b.point, c.point, offer.publication_fee.point];
                if spent[..3].contains(&offer.publication_fee.point) || offer.response_inputs.iter().any(|input|
                    spent.contains(input) || state.bond(&PalwBondKeyV2(*input)).is_some()) {
                    return Err("supplier response inputs overlap an Original fee or bond".into());
                }
                let terms = SupplierTerms { bond: PalwBondKeyV2(offer.bond), lot: offer.lot, principal: offer.principal,
                    maximum_total_fee: offer.maximum_total_fee, max_until_exclusive: offer.max_until_exclusive };
                let funding = SupplierFunding { attribution, inputs: offer.response_inputs, fees: offer.response_fees,
                    reuse_response_change: offer.reuse_response_change };
                if let Some(local) = registration.local_evidence_policy {
                    let entries = offer.response_utxos.as_ref().ok_or("provide both response_utxos for offline local Court preparation")?;
                    if !funding.covers_registration(params, state, terms, local,
                        |input| funding.inputs.iter().position(|outpoint| outpoint == input).map(|i| entries[i].clone())) {
                        return Err("supplier change or fees cannot cover the signed opening quota".into());
                    }
                }
                let signer = ml_dsa_87::generate_key_pair(seed(&offer.signer_seed)?);
                if !state.bond(&terms.bond).is_some_and(|b| b.pubkey.as_slice() == signer.verification_key.as_slice())
                    || !terms.covers_liability(clocks.liability_until)
                    || funding.total_fee().is_none_or(|fee| fee > terms.maximum_total_fee) {
                    return Err("invalid supplier signer, lot or authorized fees".into());
                }
                Some((offer.publication_fee, terms, funding, policy, signer))
            } else {
                None
            };
            let (artifact, decoder, input) = open_execution()?;
            let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let mut tiles = registration.local_evidence_policy.map(|_| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut pending = registration.ticket_qualified_panel.then(|| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut journal = pending.as_mut().map(|file| BufWriter::new(file.as_file_mut()));
            if let Some(out) = journal.as_mut() {
                write_replay_row(out, &serde_json::json!({"version":1,"chain":Hash64::from_bytes(chain),
                    "close":close.hash(),"slot":request.slot,"descriptor":descriptor,"attempt":hex(&attempt),
                    "inventory":registration.model_root,"inputTokens":input,"decodeLimit":registration.decode_tokens,"eos":decoder.spec.eos}))?;
            }
            let (body, answer) = infer(&artifact, descriptor, attempt, &input, registration.decode_tokens, decoder.spec.eos,
                journal.as_mut().map(|out| out as &mut dyn Write),
                tiles.as_mut().zip(registration.court_policy).map(|(file, policy)| (file.as_file_mut(), policy.max_position_tiles)))?;
            decoder.check_work_counts(registration.job_tokens, registration.max_leaves, body.counts)?;
            if (mine || registration.ticket_qualified_panel) && !registration.ticket_qualifies(&body.ticket)? {
                break 'candidate serde_json::json!({"outcome":"ticket_misses_target","ticket":hex(&body.ticket),
                    "target":hex(&registration.target),"transactions":[]});
            }
            let encoded = borsh::to_vec(&body)?;
            let claim = signing_id(&chain, &registration.key, request.slot, &attempt, encoded.as_slice().try_into()?);
            if let Some(out) = journal.as_mut() {
                write_replay_row(out, &serde_json::json!({"claim":claim,"body":body,"answer":answer}))?;
                out.flush()?;
            }
            drop(journal);
            if let Some(file) = tiles { retain_record(file, directory, &format!("original-{claim}.tiles"))?; }
            let retained = pending.map(|file| -> std::io::Result<_> {
                let journal_bytes = file.as_file().metadata()?.len();
                let path = retain_record(file, directory, &format!("original-{}.jsonl", hex(claim.as_byte_slice())))?;
                Ok((path, journal_bytes))
            }).transpose()?;
            let sig = ml_dsa_87::sign(&owner.signing_key, claim.as_byte_slice(), LOCAL_ORIGINAL_DOMAIN, randomness()?)
                .map_err(|_| "owner signature")?;
            let consent = ml_dsa_87::sign(
                &producer.signing_key,
                &producer_consent_message(&chain, &registration.key, request.slot),
                PRODUCER_CONSENT_DOMAIN,
                randomness()?,
            )
            .map_err(|_| "producer signature")?;
            let award = Moe2AwardReference::for_slot(claim, attempt, &slot);
            let reference = award.encode_with_registration(context).map_err(|_| "invalid Original reference")?;
            let mut transactions = vec![fund(&config,a,body.publication_payload(&sig))?,
                fund(&config,b,reference)?,fund(&config,c,producer_consent_payload(&key,&consent))?];
            if let Some((publication_fee, terms, funding, policy, signer)) = supplier {
                use kaspa_consensus_core::palw_tb1::material_supplier::FUNDED_DOMAIN;
                let msg = funding.message(terms, &chain, &award, &registration.key, encoded.as_slice().try_into()?, policy);
                let signature = ml_dsa_87::sign(&signer.signing_key, &msg, FUNDED_DOMAIN, randomness()?)
                    .map_err(|_| "supplier signature")?;
                transactions.push(fund(&config, publication_fee, funding.payload(terms, &signature))?);
            }
            let mut packet = serde_json::json!({"claim":claim,"marker":claim,"body":body,"answer":answer,"transactions":transactions});
            if let Some((path, bytes)) = retained {
                packet["retainedOriginal"] = serde_json::json!(path);
                packet["retainedOriginalJournalBytes"] = serde_json::json!(bytes);
            }
            packet
        }
        Operation::Replay { original_block, panel_seed, replay_directory, responsibility, fees: [reply_fee, reference_fee] } => {
            let original = original_block.open(state)?;
            let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
            let reference = source.reference;
            reference.check_execution_slot(reference.claim, attempt, &slot)?;
            if let Some(approval) = state.qf1_panel_approval_block(reference.claim) {
                return Err(format!("G14 approval already recorded in {approval}").into());
            }
            if state.qf1_court_outcome(reference.claim) != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Pending) {
                return Err("G14 approval requires a pending Original in its Court window".into());
            }
            let draw = state.qf1_bound_panel_draw(chain, reference.claim, point.block).ok_or("missing G14 duty")?;
            let approval_end = state.qf1_hard_end(reference.claim).ok_or("missing G14 approval horizon")?.min(draw.deadline);
            if intake_daa >= approval_end {
                return Err("G14 approval outside the selected Court adjudication window".into());
            }
            let panel = ml_dsa_87::generate_key_pair(seed(&panel_seed)?);
            let actor = actor_id(&panel.verification_key);
            let producer_key = state.qf1_original_producer(reference.claim, original.hash()).ok_or("missing Original producer")?;
            let producer = state.bond(&producer_key).ok_or("missing Original producer bond")?;
            if panel.verification_key.as_slice() == producer.pubkey.as_slice()
                || state.qf1_original_receipt(reference.claim) != Some((original.hash(), draw.deadline))
                || draw.original_block != original.hash()
                || draw.selected.as_slice() != [actor]
                || panel.verification_key.as_slice() == registration.owner
            {
                return Err("G14 assignment, actor or window differs".into());
            }
            let required = params.is_paid_devnet() && state.qf1_bmr1_requires_consent(reference.claim);
            if required != responsibility.is_some() {
                return Err("G14 responsibility funding differs from the authenticated profile".into());
            }
            let responsibility = responsibility.map(|funding| -> Result<_, Box<dyn std::error::Error>> {
                check_fee_inputs(state, std::slice::from_ref(&funding.fee))?;
                if [reply_fee.point, reference_fee.point].contains(&funding.fee.point) {
                    return Err("G14 responsibility fee must use a distinct input".into());
                }
                let policy = params.palw_bmr1_policy.ok_or("missing G14 Bond policy")?;
                let key = PalwBondKeyV2(funding.bond);
                let bond = state.bond(&key).ok_or("missing G14 responsibility Bond")?;
                let owner = ml_dsa_87::generate_key_pair(seed(&funding.owner_seed)?);
                if bond.pubkey.as_slice() != owner.verification_key.as_slice()
                    || bond.operator_id == producer.operator_id {
                    return Err("G14 responsibility requires the independent Bond owner".into());
                }
                let terms = state.qf1_bmr1_panel_terms(reference.claim, key, policy)
                    .ok_or("missing G14 responsibility terms")?;
                Ok((terms, owner, funding.fee))
            }).transpose()?;
            // Use the same owner signature, Original marker, four-root Ticket and frozen
            // target checks as admission before opening the model for full replay.
            let (wire, _, _, _) = authenticate_certified_original(&chain, state, source, &close, &original)?;
            let submitted: LocalOriginalBody = borsh::from_slice(wire.body)?;
            let (artifact, decoder, input) = open_execution()?;
            let directory = replay_directory.as_deref().unwrap_or_else(|| path.parent()
                .filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
            let mut tiles = registration.local_evidence_policy.map(|_| tempfile::NamedTempFile::new_in(directory)).transpose()?;
            let mut pending = tempfile::NamedTempFile::new_in(directory)?;
            let mut journal = BufWriter::new(pending.as_file_mut());
            write_replay_row(&mut journal, &serde_json::json!({"version":1,"chain":Hash64::from_bytes(chain),
                "claim":reference.claim,"original":original.hash(),"close":close.hash(),"duty":hex(&draw.duty),
                "actor":actor,"deadline":draw.deadline,"descriptor":descriptor,"attempt":hex(&attempt),
                "inventory":registration.model_root,"inputTokens":input,"decodeLimit":registration.decode_tokens,"eos":decoder.spec.eos}))?;
            let (body, answer) = infer(
                &artifact, descriptor, attempt, &input, registration.decode_tokens, decoder.spec.eos, Some(&mut journal),
                tiles.as_mut().zip(registration.court_policy).map(|(file, policy)| (file.as_file_mut(), policy.max_position_tiles)),
            )?;
            let counts = decoder.check_work_counts(registration.job_tokens, registration.max_leaves, body.counts);
            let outcome = if body != submitted || counts.is_err() {
                let changed: Vec<_> = ["input", "answer", "readout", "trace"].into_iter().enumerate()
                    .filter_map(|(i, name)| (body.counts[i] != submitted.counts[i] || body.roots[i] != submitted.roots[i]).then_some(name))
                    .collect();
                serde_json::json!({"body":body,"answer":answer,"submittedBody":submitted,"differingTrees":changed,
                    "ticketDiffers":body.ticket != submitted.ticket,"workCountError":counts.as_ref().err()})
            } else {
                serde_json::json!({"body":body,"answer":answer})
            };
            let mut outcome = outcome;
            if tiles.is_some() { outcome["claim"] = serde_json::json!(reference.claim); }
            write_replay_row(&mut journal, &outcome)?;
            journal.flush()?;
            drop(journal);
            let approves = counts.is_ok() && body == submitted;
            if !approves {
                let reservation = reserve_panel_result(&panel_seed, &draw.duty, false);
                let mut digest = blake2b_simd::State::new();
                digest.update(&draw.duty);
                digest.update(&borsh::to_vec(&body)?);
                let name = format!("g14-mismatch-{}.jsonl", hex(digest.finalize().as_bytes()));
                let retained = retain_record(pending, directory, &name)?;
                reservation.map_err(|e| format!("G14 signing decision conflict or storage error: {e}; comparison at {}", retained.display()))?;
                return Err(format!("G14 replay cannot approve this Original; comparison retained at {}", retained.display()).into());
            }
            let retained = retain_record(pending, directory, &format!("g14-{}.jsonl", hex(&draw.duty)))?;
            if let Some(file) = tiles {
                retain_record(file, directory, &format!("original-{}.tiles", reference.claim))?;
                let alias = directory.join(format!("panel-{}.jsonl", reference.claim));
                match std::fs::hard_link(&retained, &alias) {
                    Ok(()) => File::open(directory)?.sync_all()?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        use std::os::unix::fs::MetadataExt;
                        let a = retained.metadata()?;
                        let b = alias.symlink_metadata()?;
                        if (a.dev(), a.ino()) != (b.dev(), b.ino()) { return Err("conflicting Panel custody journal".into()); }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            let sig = retained_panel_approval(&panel_seed, &draw.duty, &panel)?;
            let replies = [(&panel.verification_key, &sig)];
            let marker = Hash64::from_bytes(panel_reply_commitment(&draw.duty, &draw.selected, &replies)?);
            let terms = G14PacketTerms { claim: reference.claim, marker, deadline_exclusive: approval_end };
            let mut transactions = vec![fund(&config, reply_fee, encode_panel_replies(&replies))?,
                fund(&config, reference_fee, reference.encode().to_vec())?];
            if let Some((liability, owner, fee)) = responsibility {
                use kaspa_consensus_core::palw_bmr1_consent::DOMAIN;
                let message = liability.message(&panel.verification_key, &owner.verification_key);
                let panel_signature = ml_dsa_87::sign(&panel.signing_key, &message, DOMAIN, randomness()?)
                    .map_err(|_| "G14 liability signature")?;
                let owner_signature = ml_dsa_87::sign(&owner.signing_key, &message, DOMAIN, randomness()?)
                    .map_err(|_| "G14 Bond owner consent")?;
                transactions.push(fund(&config, fee,
                    liability.payload(&panel.verification_key, &panel_signature, &owner_signature))?);
            }
            serde_json::json!({"claim":reference.claim,"body":body,"answer":answer,"retainedReplay":retained,"jobTokenIds":ids,
                "marker":marker,"g14Approval":terms,"transactions":transactions})
        }
    };
    Ok(serde_json::json!({"point":point.block,"close":close.hash(),"certificate":cert.certificate(),"slot":request.slot,
        "attempt":hex(&attempt),"descriptor":descriptor,"registrationKey":Hash64::from_bytes(registration.key),
        "difficultySnapshot":registration.difficulty,"targetHex":hex(&registration.target),
        "ticketQualifiedPanel":registration.ticket_qualified_panel,"result":packet}))
}

/// Prepare both carriers for inclusion together under the enrolled public committee.
pub fn propose(
    params: &Params,
    state: &PalwChainStateV2,
    candidate_path: &Path,
    request_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("{}", prepare_proposal(params, state, candidate_path, request_path)?);
    Ok(())
}

pub fn prepare_proposal(
    params: &Params, state: &PalwChainStateV2, candidate_path: &Path, request_path: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let daa = state.last_point().ok_or("missing selected parent")?.daa_score;
    prepare_proposal_at(params, state, daa, candidate_path, request_path)
}

/// Validate the supplied definition against the selected registration before signing any carrier or vote.
pub(crate) fn check_candidate_disclosure(
    proposal: &kaspa_consensus_core::palw_tb1::mad2_admission::AdmissionProposal,
    state: &PalwChainStateV2, wire: &[u8], params: &Params, daa: u64, tokenizer: Option<Hash64>,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(expected) = tokenizer
        && state.tir_class_v1(&proposal.model).is_none_or(|row| row.tokenizer_id != expected)
    {
        return Err("candidate tokenizer differs from the selected TIR registration".into());
    }
    kaspa_consensus_core::palw_tb1::mad2_admission::registration::open_registered_hex64(proposal, state, wire, params, daa)
        .ok_or("selected proposal does not bind the supplied HEX64 definition")?;
    Ok(())
}

pub fn prepare_proposal_at(
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, candidate_path: &Path, request_path: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_qf1::ReadoutMetadata,
        palw_tb1::mad2_admission::{AdmissionProposal, registration},
        palw_tir_container_v1::palw_tir_bound_container_v1,
        tx::Transaction,
    };

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Candidate {
        network: String,
        class_id: Hash64,
        inventory_root: Hash64,
        tokenizer_id: Option<Hash64>,
        descriptor: Hash64,
        program_disclosure_hex: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct ProposalRequest {
        proposal_id: Hash64,
        deadline_exclusive: u64,
        measurement_ref: Option<Hash64>,
        fees: [Funding; 2],
    }

    let point = state.last_point().ok_or("missing selected parent")?;
    let candidate: Candidate = serde_json::from_slice(&read(candidate_path, 1 << 20)?)?;
    let request: ProposalRequest = serde_json::from_slice(&read(request_path, 64 << 10)?)?;
    check_fee_inputs(state, &request.fees)?;
    let [opening_fee, disclosure_fee] = request.fees;
    if candidate.network != params.net.to_string() || request.deadline_exclusive <= intake_daa {
        return Err("expected a candidate for the selected network and a future deadline".into());
    }
    if !registration::registered_hex64_active(params, intake_daa) {
        return Err("registered HEX64 admission is inactive on the selected network".into());
    }
    let authority = state.mad2_admission_authority().ok_or("MAD2 authority is not enrolled")?;
    let bound = palw_tir_bound_container_v1(state, candidate.class_id).ok_or("class has no bound container")?;
    let mut wire = vec![0; candidate.program_disclosure_hex.len() / 2];
    if !candidate.program_disclosure_hex.len().is_multiple_of(2) { return Err("odd HEX64 disclosure length".into()); }
    faster_hex::hex_decode(candidate.program_disclosure_hex.as_bytes(), &mut wire)?;
    let proposal = AdmissionProposal {
        proposal_id: request.proposal_id,
        model: candidate.class_id,
        artifact_root: candidate.inventory_root,
        registration_ref: registration::hex64_registration_ref(candidate.class_id, candidate.inventory_root, bound.container_root, &wire),
        readout: ReadoutMetadata { manifest: bound.container_root, final_norm: u16::MAX, scales: [Hash64::default(); kaspa_consensus_core::palw_qf1::ROLES] },
        descriptor: candidate.descriptor,
        kernel_contract: registration::active_kernel(params, intake_daa).ok_or("inactive TIR kernel")?,
        measurement_ref: request.measurement_ref,
        policy: authority.policy,
        policy_version: authority.version,
        generation: state.next_admission_generation(candidate.class_id, intake_daa).ok_or("model cannot open a new generation")?,
        deadline_exclusive: request.deadline_exclusive,
    };
    if state.effective_admission_at_cut(proposal.model, intake_daa, params.palw_current_protocol_cut()).is_some_and(|decision| {
        decision.yes && decision.proposal.descriptor == proposal.descriptor
            && decision.proposal.registration_ref == proposal.registration_ref && decision.proposal.kernel_contract == proposal.kernel_contract
    }) {
        return Err("selected state already has an effective YES for this HEX64 definition".into());
    }
    check_candidate_disclosure(&proposal, state, &wire, params, intake_daa, candidate.tokenizer_id)?;
    let config = Config::new(params.clone());
    let mut disclosure = registration::HEX64_TAG.to_vec();
    disclosure.extend_from_slice(&wire);
    let transactions = [fund(&config, opening_fee, proposal.evidence_payload()?)?, fund(&config, disclosure_fee, disclosure)?];
    let native = transactions.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>()?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    // Registered HEX64 is checked against the historical class. This command never proposes a new class registration.
    let (marker, _) = state.common_admission_update(&native, network.as_bytes(), intake_daa, params, |_, _| false)
        .ok_or("proposal or disclosure rejected at the selected parent")?;
    if marker != proposal.commitment(authority) { return Err("unexpected proposal commitment".into()); }
    Ok(serde_json::json!({"point":point.block,"selectedParent":point.block,"reviewDaa":intake_daa,"proposalId":proposal.proposal_id,"descriptor":proposal.descriptor,
        "transactionIds":[native[0].id(),native[1].id()],"generation":proposal.generation,"deadlineExclusive":proposal.deadline_exclusive,"commitment":Hash64::from_bytes(marker),
        "transactions":transactions}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Funding {
    pub point: TransactionOutpoint,
    pub output: kaspa_rpc_core::RpcTransactionOutput,
    pub accepting_daa: u64,
    payer_seed: PathBuf,
    fee_cap: u64,
}

impl Funding {
    /// Apply the separately approved operation ceiling as well as the payer's limit.
    pub fn with_fee_ceiling(mut self, ceiling: u64) -> Self {
        self.fee_cap = self.fee_cap.min(ceiling);
        self
    }
}

pub fn read(path: &std::path::Path, cap: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err("paid input exceeds byte limit".into());
    }
    Ok(bytes)
}

pub fn seed(path: &std::path::Path) -> Result<[u8; 32], Box<dyn std::error::Error>> {
    // Existing paid fixtures supply raw seeds. Operator key files use the CLI's hex format.
    if std::fs::metadata(path)?.len() == 32 {
        return read(path, 32)?.try_into().map_err(|_| "expected a 32-byte signing seed".into());
    }
    Ok(misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed(path)?)
}

pub fn randomness() -> std::io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn fund(config: &Config, funding: Funding, bytes: Vec<u8>) -> Result<kaspa_rpc_core::RpcTransaction, Box<dyn std::error::Error>> {
    let payer = ml_dsa_87::generate_key_pair(seed(&funding.payer_seed)?);
    let entry = UtxoEntry::new(funding.output.value, funding.output.script_public_key, funding.accepting_daa, false);
    let mut tx =
        kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(config, &payer, funding.point, &entry, bytes, funding.fee_cap)?;
    tx.finalize();
    Ok(kaspa_rpc_core::RpcTransaction::from(&tx))
}

/// Validate the selected cohort's signed Ready for the prospective carrier window.
pub fn prepare_tb1_ready(
    params: &Params, state: &PalwChainStateV2, parent_blue: u64, purpose: &str, signed_ready: &std::path::Path, input: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let blue = parent_blue.checked_add(1).ok_or("no blue score after selected parent")?;
    let daa = state.last_point().ok_or("missing selected point")?.daa_score;
    prepare_tb1_ready_at(params, state, blue, daa, purpose, signed_ready, input)
}

pub fn prepare_tb1_ready_at(
    params: &Params, state: &PalwChainStateV2, blue: u64, daa: u64, purpose: &str, signed_ready: &std::path::Path, input: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{
        ready_carrier::{COMMON_READY_PACKET_BYTES, check_common_ready_packet_at},
        rebootstrap::RecoveryPurpose, vss_public::successor_ready::CommonVssEpoch,
    };
    let point = state.last_point().ok_or("missing selected point")?;
    if !params.palw_tb1_common_roles_active_at(daa) || state.bond(&PalwBondKeyV2(input.point)).is_some() {
        return Err("Ready funding requires active common duties and a separate fee UTXO".into());
    }
    let epoch = CommonVssEpoch::from_state(state)?.ok_or("missing common operational keys")?;
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or("invalid TB1 purpose")?;
    let payload = read(signed_ready, COMMON_READY_PACKET_BYTES)?;
    let (dealer, holder) = check_common_ready_packet_at(&payload, &epoch, purpose, blue)
        .ok_or("invalid common Ready packet, signer or inclusion window")?;
    let amount = input.output.value;
    let tx = fund(&Config::new(params.clone()), input, payload)?;
    let native = kaspa_consensus_core::tx::Transaction::try_from(tx.clone())?;
    let change = native.outputs.first().ok_or("missing Ready change")?.value;
    let fee = amount.checked_sub(change).ok_or("invalid Ready change")?;
    Ok(serde_json::json!({"point":point.block,"assignment":epoch.assignment,"round":epoch.round_ref(purpose),
        "purpose":purpose.name(),"dealer":dealer,"holder":holder,"transactionId":native.id(),"feeSompi":fee,"transactions":[tx]}))
}

/// Sign the selected TB1 seat's key binding and fund it with a separate fee output.
pub fn prepare_tb1_key_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, custody: &std::path::Path, funding: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    fund_tb1_binding(params, state, assignment, seat, funding, || {
        misaka_palw_remote::tb1_exposure::common_keys::sign_common_role_keys(params, state, assignment, seat, owner, custody)
    })
}

pub fn prepare_tb1_key_binding_from_proofs(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8,
    owner: &std::path::Path, owner_journal: &std::path::Path, proofs: &[u8], funding: Funding,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    fund_tb1_binding(params, state, assignment, seat, funding, || {
        misaka_palw_remote::tb1_exposure::common_keys::authorize_common_role_key_proofs(
            params, state, assignment, seat, owner, owner_journal, proofs,
        )
    })
}

fn fund_tb1_binding(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, seat: u8, funding: Funding,
    authorize: impl FnOnce() -> Result<Vec<u8>, Box<dyn std::error::Error>>,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected TB1 state")?;
    if state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(funding.point)).is_some() {
        return Err("use a separate fee UTXO outside registered bonds".into());
    }
    let input = funding.point;
    let amount = funding.output.value;
    let wire = authorize()?;
    let transaction = fund(&Config::new(params.clone()), funding, wire)?;
    let tx = kaspa_consensus_core::tx::Transaction::try_from(transaction.clone())?;
    let change = tx.outputs.first().ok_or("missing TB1 binding change")?.value;
    let fee = amount.checked_sub(change).ok_or("invalid TB1 binding change")?;
    Ok(serde_json::json!({"point":point.block, "assignment":assignment, "seat":seat, "fundingOutpoint":input,
                          "feeSompi":fee, "transactionId":tx.id(), "transactions":[transaction]}))
}

pub fn check_moe3_funding_source(
    params: &kaspa_consensus_core::config::params::Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block,
    reference: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference, accepted: Hash64,
) -> Result<(), Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected point for MOE3 source")?;
    // Rule E's selected source header commits the preceding state. The caller
    // pins that carriage before staging; the node rechecks at the child DAA.
    let committed = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
        .ok_or("missing source state opening")?.committed_root();
    if committed != source.header.palw_state_root || !source.header.direct_parents().contains(&point.block)
        || state.moe3_template_original(reference, source.header.daa_score, params.palw_current_protocol_cut())? != accepted
    {
        return Err("MOE3 source, selected Original, signed plan or fee inputs differ".into());
    }
    check_source_subsidy(params, source, reference)
}

/// Re-evaluate the source reservation and Court decision at the proposed
/// settlement DAA. The dedicated subsidy script is priced at its own block.
pub fn check_moe3_award_window(
    params: &Params, state: &PalwChainStateV2, source: &kaspa_consensus_core::block::Block,
    job: Moe2AwardReference, original: Hash64, award_daa: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    check_moe3_funding_source(params, state, source, job, original)?;
    if award_daa < source.header.daa_score
        || (award_daa != source.header.daa_score
            && state.moe3_template_original(job, award_daa, params.palw_current_protocol_cut())? != original) {
        return Err("MOE3 settlement candidate differs from the funded Original or source clock".into());
    }
    Ok(())
}

pub fn check_source_subsidy(
    params: &Params, source: &kaspa_consensus_core::block::Block, reference: Moe2AwardReference,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus::processes::coinbase::CoinbaseManager;
    use kaspa_consensus_core::palw_state_v2::moe3_award::source_script;
    let coinbase = source.transactions.first().filter(|tx| tx.is_coinbase()).ok_or("missing source coinbase")?;
    let data = CoinbaseManager::new(params.coinbase_payload_script_public_key_max_len, params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score, params.pre_deflationary_phase_base_subsidy, params.target_time_per_block_history())
        .deserialize_coinbase_payload(&coinbase.payload)?;
    if data.subsidy == 0 || data.miner_data.script_public_key != source_script(params.genesis.hash, reference, params.moe3_market_burn_active(source.header.daa_score)) {
        return Err("source coinbase lacks a subsidy dedicated to this job".into());
    }
    Ok(())
}

pub fn accepted_body(file: &std::path::Path, cap: usize) -> Result<kaspa_consensus_core::block::Block, Box<dyn std::error::Error>> {
    let rpc: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&read(file, cap)?)?;
    let block: kaspa_consensus_core::block::Block = rpc.try_into()?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, block.hash())
        .map_err(|error| format!("paid trial cannot authenticate the retained header and body: {error:?}"))?;
    Ok(block)
}

pub fn hex(bytes: &[u8]) -> String {
    faster_hex::hex_string(bytes)
}

#[cfg(test)]
mod approval_retry_tests {
    use super::*;

    #[test]
    fn tir_challenge_requires_a_local_witness_and_preserves_large_input_for_split_filing() {
        use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::Qf1TerminalRelation;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("witness");
        let request = || serde_json::from_value::<Challenge>(serde_json::json!({"relation":"tir_lane","witness":&path})).unwrap();
        std::fs::write(&path, b"PALWHCR2").unwrap();
        assert!(request().disclosure().is_err());
        let mut local = vec![0; 256 * 1024 + 1];
        local[..8].copy_from_slice(b"PALWHCW1");
        std::fs::write(&path, &local).unwrap();
        assert_eq!(request().disclosure().unwrap(), (Qf1TerminalRelation::TirLane, local));
    }

    #[test]
    fn source_body_accepts_existing_paths_and_explicit_block_hashes() {
        let hash = Hash64::from_u64_word(19);
        let parse = serde_json::from_value::<SourceBody>;
        assert!(matches!(parse(serde_json::json!("close.json")), Ok(SourceBody::File(path)) if path == Path::new("close.json")));
        assert!(matches!(parse(serde_json::json!({"block_hash":hash})), Ok(SourceBody::Selected { block_hash }) if block_hash == hash));
        assert!(parse(serde_json::json!({"block_hash":"invalid"})).is_err());
        assert!(parse(serde_json::json!({"block_hash":hash,"path":"other.json"})).is_err());
    }

    #[test]
    fn retry_returns_the_same_signed_reply_and_rejects_another_duty() {
        let directory = tempfile::tempdir().unwrap();
        let seed_path = directory.path().join("panel.seed");
        std::fs::write(&seed_path, [7; 32]).unwrap();
        let panel = ml_dsa_87::generate_key_pair([7; 32]);
        let duty = [9; 64];
        let first = retained_panel_approval(&seed_path, &duty, &panel).unwrap();
        let retry = retained_panel_approval(&seed_path, &duty, &panel).unwrap();
        assert_eq!(first.as_slice(), retry.as_slice());
        let other = [10; 64];
        let wrong_path = directory.path().join(format!("g14-approval-{}", hex(&other)));
        std::fs::write(wrong_path, first.as_slice()).unwrap();
        assert!(retained_panel_approval(&seed_path, &other, &panel).is_err());
        assert!(reserve_panel_result(&seed_path, &duty, false).is_err());
    }
}

#[cfg(test)]
mod retained_replay_test;
