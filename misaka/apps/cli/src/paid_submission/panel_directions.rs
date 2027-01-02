//! A payee authorizes its own on-chain destination for one EXEC freeze.
//! Only the public request and signed TB1PAY01 payload cross the signer boundary.
use super::{check_paid_profile, error, payee_session, selected_carriage, signing_journal};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier, freeze::Tb1MiningClosure, panel_payee, panel_policy::public_panel_policy,
        panel_reply_carrier::actor_id,
    },
    tx::{Transaction, TransactionOutpoint},
};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_cli::paid_hex64::{Funding, fund, randomness, read, seed};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Signer {
    #[serde(skip)]
    session: Option<tokio::process::Child>,
    program: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    actor: Hash64,
    pub(super) bond: TransactionOutpoint,
    funding: PathBuf,
    #[serde(skip)]
    reserved_funding: Option<Hash64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    genesis: Hash64,
    assignment: Hash64,
    preparation: Hash64,
    parent: Hash64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidate_blue: Option<u64>,
    candidate_daa: u64,
    closure: Vec<u8>,
    actor: Hash64,
    bond: TransactionOutpoint,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authority {
    genesis: Hash64,
    assignment: super::assignment::Assignment,
    actor_seed: PathBuf,
    bond_seed: PathBuf,
    bond: TransactionOutpoint,
}

impl Signer {
    pub(super) fn inspect_funding(&self, spent: &mut HashSet<TransactionOutpoint>) -> CliResult {
        self.read_funding()?.0.inspect_payer(spent).map_err(error)
    }

    /// Pin exactly the bytes consumed by the payer journal, including cap and payer path.
    /// Inspecting the grant does not follow the referenced seed.
    pub(super) fn reserve_funding(&mut self) -> Result<Hash64, CliError> {
        let (_, digest) = self.read_funding()?;
        self.reserved_funding = Some(digest);
        Ok(digest)
    }

    pub(super) fn read_funding(&self) -> Result<(Funding, Hash64), CliError> {
        let bytes = read(&self.funding, 64 << 10).map_err(error)?;
        let digest = signing_journal::digest(&bytes)?;
        if self.reserved_funding.is_some_and(|pin| pin != digest) {
            return Err(error("PANEL funding changed after finite series input reservation"));
        }
        Ok((serde_json::from_slice(&bytes).map_err(error)?, digest))
    }

    pub(super) fn funding_pin(&self) -> Option<Hash64> {
        self.reserved_funding
    }
}

pub(super) fn from_bytes(bytes: &[u8]) -> Result<Vec<Signer>, CliError> {
    let signers: Vec<Signer> = serde_json::from_slice(bytes).map_err(error)?;
    if !(1..=3).contains(&signers.len()) {
        return Err(error("expected one to three PANEL payee signers"));
    }
    Ok(signers)
}

/// A tip retry replaces the child session but preserves the series reservation.
pub(super) fn retry(bytes: &[u8], pins: &[Option<Hash64>]) -> Result<Vec<Signer>, CliError> {
    let mut group = from_bytes(bytes)?;
    if group.len() != pins.len() {
        return Err(error("PANEL retry changed the reserved signer count"));
    }
    for (signer, pin) in group.iter_mut().zip(pins) {
        signer.reserved_funding = *pin;
    }
    Ok(group)
}

pub(crate) async fn sign(ctx: &Ctx, authority: &Path) -> CliResult {
    let authority_bytes = read(authority, 64 << 10).map_err(error)?;
    let local: Authority = serde_json::from_slice(&authority_bytes).map_err(error)?;
    // The native child may establish RPC early. Recheck authority and live
    // profile after receiving the actual request, before opening either seed.
    let early = if payee_session::warming() {
        let node = wallet::connect(ctx).await?;
        check_paid_profile(&node).await?;
        if node.params.genesis.hash != local.genesis { return Err(error("PANEL warmup genesis mismatch")); }
        payee_session::announce()?;
        Some(node)
    } else { None };
    // The CLI runtime is single threaded. Keep the wRPC connection alive
    // while this child waits for the originally authorized request.
    let bytes = tokio::task::spawn_blocking(|| {
        let mut bytes = Vec::new();
        std::io::stdin().lock().take(8193).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    }).await.map_err(error)?.map_err(error)?;
    if bytes.len() > 8192 {
        return Err(error("PANEL payee request exceeds input limit"));
    }
    let request: Request = serde_json::from_slice(&bytes).map_err(error)?;
    if (request.genesis, request.bond) != (local.genesis, local.bond) {
        return Err(error("PANEL request differs from local assignment or bond authority"));
    }
    let node = match early {
        Some(node) => {
            if read(authority, 64 << 10).map_err(error)? != authority_bytes {
                return Err(error("PANEL authority changed during warmup"));
            }
            node
        }
        None => wallet::connect(ctx).await?,
    };
    check_paid_profile(&node).await?;
    if node.params.genesis.hash != local.genesis { return Err(error("PANEL direction genesis differs from local authority")); }
    let sink = node.client.get_block_dag_info().await.map_err(error)?.sink;
    if sink != request.parent {
        return Err(error(format!("PANEL before signing: requested parent {}, selected tip {sink}", request.parent)));
    }
    let (view, head) = selected_carriage(&node, request.parent).await?;
    let epoch = view
        .state
        .tb1_common_prepared_epoch(request.preparation)
        .map_err(error)?
        .filter(|epoch| epoch.assignment == request.assignment)
        .ok_or_else(|| error("missing authorized common PREPARED"))?;
    let pair = view
        .state
        .tb1_prepared_mining_pair(request.preparation, view.parent)
        .map_err(error)?
        .ok_or_else(|| error("missing qualified EXEC/PANEL pair"))?;
    let closure: Tb1MiningClosure = borsh::from_slice(&request.closure).map_err(error)?;
    if closure.round.id() != pair.exec().id()
        || closure.qual_root != pair.exec_qual()
        || closure.policy_root != epoch.plan.rounds[0].freeze_policy.as_bytes()
        || head.daa_score > request.candidate_daa
        || epoch.has_selected_joint() != request.candidate_blue.is_some()
        || (!epoch.has_selected_joint() && head.blue_score >= pair.exec().close_blue_score)
        || !pair.exec().accepts_exec_close_at(pair.exec().close_blue_score, request.candidate_daa)
    {
        return Err(error("PANEL direction differs from the qualified EXEC schedule"));
    }
    if let Some(blue) = request.candidate_blue
        && misaka_cli::paid_registration::edge::review(&node.client,&node.params,&view.state,request.preparation,
            &pair,&head,blue,request.candidate_daa).await.map_err(error)?.is_none() {
        return Err(error("PANEL direction missed the selected EXEC edge"));
    }
    let actor = ml_dsa_87::generate_key_pair(seed(&local.actor_seed).map_err(error)?);
    let owner = ml_dsa_87::generate_key_pair(seed(&local.bond_seed).map_err(error)?);
    let id = actor_id(&actor.verification_key);
    let policy = public_panel_policy(&node.params, request.candidate_daa).map_err(error)?;
    let bond = PalwBondKeyV2(local.bond);
    let record = view.state.bond(&bond).ok_or_else(|| error("missing PANEL bond"))?;
    if id != request.actor
        || !policy.candidates.iter().any(|(candidate, _)| *candidate == id)
        || record.pubkey.as_slice() != owner.verification_key.as_slice()
    {
        return Err(error("PANEL actor or registered bond key differs from local authority"));
    }
    let sink = super::worker_sink(&node).await?;
    if sink != request.parent {
        return Err(error(format!("PANEL immediately before signing: requested parent {}, selected tip {sink}", request.parent)));
    }
    if local.genesis != node.params.genesis.hash
        || !local.assignment.panel_matches(&view.state, &node.params, authority, request.assignment)?
    {
        return Err(error("PANEL request is outside the selected assignment authority"));
    }
    if super::worker_sink(&node).await? != request.parent {
        return Err(error("PANEL parent changed during assignment check"));
    }
    let digest = panel_payee::message(&closure.round.chain_id, &closure.commitment(request.parent), id, bond, record.payout_payload);
    let consent = |key| {
        ml_dsa_87::sign(key, &digest, panel_payee::DOMAIN, randomness().map_err(error)?)
            .map_err(|_| error("PANEL payee signature failed"))
    };
    let writer = node.writer()?;
    let payload = payee_session::sign_once(&request, || Ok(panel_payee::payload(
        &actor.verification_key,
        bond,
        record.payout_payload,
        &consent(&actor.signing_key)?,
        &consent(&owner.signing_key)?,
    ).to_vec()))?;
    drop(writer);
    let sink = super::worker_sink(&node).await?;
    if sink != request.parent {
        return Err(error(format!("PANEL after signing: requested parent {}, selected tip {sink}; preserve the pending intent", request.parent)));
    }
    let _writer = node.writer()?;
    std::io::stdout().lock().write_all(&payload).map_err(error)
}

pub(super) async fn warm(signers: &mut [Signer], registration: &Path) -> CliResult {
    for (index, signer) in signers.iter_mut().enumerate() {
        let directory = registration.with_extension("stages").join(format!("native-payee-{index}"));
        signer.session = payee_session::start(&signer.program, &signer.args, &directory)?;
    }
    for child in signers.iter_mut().filter_map(|s| s.session.as_mut()) {
        payee_session::ready(child).await?;
    }
    Ok(())
}

/// Only cancel unopened waiting payees before deferring an unsigned job.
/// No exchange has started. Funding pins and signing journals stay intact.
pub(super) fn drop_warm_sessions(signers: &mut [Signer]) {
    for signer in signers { drop(signer.session.take()); }
}

pub(super) fn check_sessions(signers: &mut [Signer]) -> CliResult {
    for child in signers.iter_mut().filter_map(|s| s.session.as_mut()) {
        payee_session::alive(child)?;
    }
    Ok(())
}

async fn call(signer: Signer, request: &Request) -> Result<Vec<u8>, CliError> {
    payee_session::exchange(&signer.program, &signer.args, signer.session, serde_json::to_vec(request).map_err(error)?).await
}

pub(super) enum Attachment {
    Complete,
    SelectedTipChanged(crate::CliError),
}

pub(super) async fn attach_journaled(
    node: &wallet::NodeView,
    state: &PalwChainStateV2,
    assignment: Hash64,
    parent: Hash64,
    blue: u64,
    daa: u64,
    packet: &mut serde_json::Value,
    signers: Vec<Signer>,
    journal: Option<&signing_journal::Journal>,
) -> Result<Attachment, crate::CliError> {
    let mut wire: Vec<RpcTransaction> = serde_json::from_value(packet["transactions"].clone()).map_err(error)?;
    let mut native = wire.iter().cloned().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
    let close = ExecCloseCarrier::decode(
        &native.first().ok_or_else(|| error("missing EXEC close"))?.payload,
        usize::from(u16::MAX),
        node.params.max_block_mass as usize,
    )
    .map_err(|e| error(format!("invalid EXEC close: {e:?}")))?;
    let (preparation, closure) = (close.preparation, close.closure);
    let freeze = closure.commitment(parent);
    let mut inputs: HashSet<_> = native.iter().flat_map(|tx| tx.inputs.iter().map(|i| i.previous_outpoint)).collect();
    let mut payees = panel_payee::read_close(state, &closure.round.chain_id, &freeze, daa, &native).map_err(error)?;
    let config = Config::new(node.params.clone());
    let policy = public_panel_policy(&node.params, daa).map_err(error)?;
    let mut planned = Vec::new();
    for (index, signer) in signers.into_iter().enumerate() {
        let (fee, fee_digest) = signer.read_funding()?;
        if !inputs.insert(fee.point) || state.qf1_supplier_input_reserved(fee.point) || state.bond(&PalwBondKeyV2(fee.point)).is_some()
        {
            return Err(error("PANEL carrier fee input is reserved or repeated"));
        }
        let bond = PalwBondKeyV2(signer.bond);
        let payout = state.bond(&bond).ok_or_else(|| error("unknown PANEL payee bond"))?.payout_payload;
        let expected = (signer.actor, bond, payout);
        add_direction(&policy.candidates, &mut payees, expected)?;
        let request = Request {
            genesis: node.params.genesis.hash,
            assignment,
            preparation,
            parent,
            candidate_blue: state.tb1_common_prepared_epoch(preparation).map_err(error)?
                .filter(|e|e.has_selected_joint()).map(|_|blue),
            candidate_daa: daa,
            closure: borsh::to_vec(&closure).map_err(error)?,
            actor: signer.actor,
            bond: signer.bond,
        };
        if let Some(journal) = journal {
            journal.check(&format!("payee-{index}-reply"), &request, 128 << 10)?;
        }
        planned.push((index, signer, request, expected, fee, fee_digest));
    }
    let mut pending = tokio::task::JoinSet::new();
    for (index, signer, request, expected, fee, fee_digest) in planned {
        let journal = journal.cloned();
        let params = node.params.clone();
        pending.spawn(async move {
            let name = format!("payee-{index}-reply");
            let reply = if let Some(journal) = &journal {
                if let Some(saved) = journal.inspect::<Vec<u8>>(&name, &request, 128 << 10)? {
                    return Ok((index, expected, fee, fee_digest, saved));
                }
                let _writer = misaka_cli::writer::lease(&params).map_err(error)?;
                match journal.begin(&name, &request, 128 << 10)? {
                    signing_journal::Step::Saved(reply) => reply,
                    signing_journal::Step::Fresh(stage) => {
                        let reply = tokio::time::timeout(std::time::Duration::from_secs(15), call(signer, &request))
                            .await.map_err(error)??;
                        // Persist inside this task; another signer failing must not
                        // discard responses that this signer has already completed.
                        stage.complete(&reply)?;
                        reply
                    }
                }
            } else {
                let _writer = misaka_cli::writer::lease(&params).map_err(error)?;
                tokio::time::timeout(std::time::Duration::from_secs(15), call(signer, &request)).await.map_err(error)??
            };
            Ok::<_, CliError>((index, expected, fee, fee_digest, reply))
        });
    }
    let mut replies = payee_session::collect(pending).await?;
    replies.sort_by_key(|(_, expected, _, _, _)| expected.0);
    // A slow or invalid last reply must not leave the first payer signed.
    let mut validated = Vec::with_capacity(replies.len());
    for (index, expected, fee, fee_digest, reply) in replies {
        let verified =
            panel_payee::verify_payloads(state, &closure.round.chain_id, &freeze, daa, [reply.as_slice()]).map_err(error)?;
        if verified.as_slice() != [expected] {
            return Err(error("signed PANEL direction differs from authorized payee"));
        }
        let request = serde_json::json!({"actor":expected.0,"bond":expected.1.0,"payout":expected.2,
            "fee":fee.point,"funding":fee_digest,"reply":signing_journal::digest(&reply)?});
        let name = format!("payee-{index}-fee");
        if let Some(journal) = journal { journal.check(&name, &request, 512 << 10)?; }
        validated.push((name, request, fee, reply));
    }
    for (name, request, fee, reply) in validated {
        let sink = super::worker_sink(node).await?;
        if sink != parent {
            return Ok(Attachment::SelectedTipChanged(error(format!(
                "PANEL before funding {name}: requested parent {parent}, selected tip {sink}"
            ))));
        }
        let saved = journal.map(|j| j.inspect::<kaspa_rpc_core::RpcTransaction>(&name, &request, 512 << 10)).transpose()?.flatten();
        let tx = if let Some(tx) = saved {
            tx
        } else if let Some(journal) = journal {
            let _writer = node.writer()?;
            match journal.begin(&name, &request, 512 << 10)? {
                signing_journal::Step::Saved(tx) => tx,
                signing_journal::Step::Fresh(stage) => {
                    let tx = fund(&config, fee, reply).map_err(error)?;
                    stage.complete(&tx)?;
                    tx
                }
            }
        } else { fund(&config, fee, reply).map_err(error)? };
        native.push(Transaction::try_from(tx.clone()).map_err(error)?);
        wire.push(tx);
    }
    let verified = panel_payee::read_close(state, &closure.round.chain_id, &freeze, daa, &native).map_err(error)?;
    packet["panelPayees"] = serde_json::json!(
        verified
            .iter()
            .map(|(actor, bond, payout)| serde_json::json!({"actor":actor,"bond":bond.0,"payout":payout}))
            .collect::<Vec<_>>()
    );
    packet["transactions"] = serde_json::json!(wire);
    Ok(Attachment::Complete)
}

fn add_direction(
    candidates: &[(Hash64, u64)],
    payees: &mut Vec<panel_payee::Payee>,
    expected: panel_payee::Payee,
) -> CliResult {
    if !candidates.iter().any(|(actor, _)| *actor == expected.0)
        || payees.len() >= 3
        || payees.iter().any(|(actor, bond, _)| *actor == expected.0 || *bond == expected.1)
    {
        return Err(error("PANEL signer is duplicate or outside the authorized candidate set"));
    }
    payees.push(expected);
    Ok(())
}

fn planned_payees(state: &PalwChainStateV2, daa: u64, signers: &[Signer]) -> Result<Vec<panel_payee::Payee>, CliError> {
    let mut planned = Vec::with_capacity(signers.len());
    for signer in signers {
        let bond = PalwBondKeyV2(signer.bond);
        let row = state.bond(&bond).filter(|row| row.registered_daa <= daa)
            .ok_or_else(|| error("missing PANEL payee bond at EXEC close"))?;
        planned.push((signer.actor, bond, row.payout_payload));
    }
    Ok(planned)
}

// A merge changes the freeze. No individual draft direction can be
// carried over. The producer needs the entire selected set before signing.
pub(super) fn check_shared_plan(
    state: &PalwChainStateV2, daa: u64, candidates: &[(Hash64, u64)], signers: &[Signer],
) -> CliResult {
    check_shared_payees(candidates, planned_payees(state, daa, signers)?)
}

fn check_shared_payees(candidates: &[(Hash64, u64)], planned: Vec<panel_payee::Payee>) -> CliResult {
    let mut verified = Vec::new();
    for payee in planned {
        add_direction(candidates, &mut verified, payee)?;
    }
    if verified.len() != candidates.len() {
        return Err(error("shared EXEC needs a funded signer for every selected PANEL candidate"));
    }
    Ok(())
}

fn check_planned_payees(
    candidates: &[(Hash64, u64)],
    mut retained: Vec<panel_payee::Payee>,
    planned: impl IntoIterator<Item = panel_payee::Payee>,
    (executor, producer, miner_bond): (Hash64, Hash64, PalwBondKeyV2),
) -> CliResult {
    for payee in planned {
        add_direction(candidates, &mut retained, payee)?;
    }
    let paid = retained.into_iter().filter_map(|(actor, bond, _)| (bond != miner_bond).then_some(actor)).collect();
    check_draw_payees(candidates, executor, producer, &paid)
}

/// Check only whether the supplied directions and planned signers can cover
/// this draw. No signer is called. The signed group is still verified later.
pub(super) fn check_before_registration(
    params: &kaspa_consensus_core::config::params::Params,
    state: &PalwChainStateV2,
    daa: u64,
    report: &serde_json::Value,
    chain: &[u8; 64],
    retained: &[&[u8]],
    signers: &[Signer],
    actors: (Hash64, Hash64, PalwBondKeyV2),
) -> CliResult {
    if serde_json::from_value::<Hash64>(report["executorActor"].clone()).map_err(error)? != actors.0 {
        return Err(error("registered executor differs from Original authorization"));
    }
    let policy = public_panel_policy(params, daa).map_err(error)?;
    let freeze: Hash64 = serde_json::from_value(report["freeze"].clone()).map_err(error)?;
    let verified = panel_payee::verify_payloads(state, chain, &freeze.as_bytes(), daa, retained.iter().copied()).map_err(error)?;
    let planned = planned_payees(state, daa, signers)?;
    check_planned_payees(&policy.candidates, verified, planned, actors)
}

pub(crate) fn check_coverage(
    params: &kaspa_consensus_core::config::params::Params,
    daa: u64,
    packet: &serde_json::Value,
    (executor, producer, miner_bond): (Hash64, Hash64, PalwBondKeyV2),
) -> CliResult {
    if serde_json::from_value::<Hash64>(packet["executorActor"].clone()).map_err(error)? != executor {
        return Err(error("registered executor differs from Original authorization"));
    }
    let rows = packet["panelPayees"].as_array().ok_or_else(|| error("missing verified PANEL payees"))?;
    let mut paid = HashSet::new();
    for row in rows {
        let bond: TransactionOutpoint = serde_json::from_value(row["bond"].clone()).map_err(error)?;
        if bond != miner_bond.0 {
            paid.insert(serde_json::from_value::<Hash64>(row["actor"].clone()).map_err(error)?);
        }
    }
    let policy = public_panel_policy(params, daa).map_err(error)?;
    check_draw_payees(&policy.candidates, executor, producer, &paid)
}

fn check_draw_payees(candidates: &[(Hash64, u64)], executor: Hash64, producer: Hash64, paid: &HashSet<Hash64>) -> CliResult {
    let mut eligible = candidates.iter().map(|row| row.0).filter(|actor| *actor != executor && *actor != producer).peekable();
    if eligible.peek().is_none() {
        return Err(error("no independent G14 candidate"));
    }
    for actor in eligible {
        if !paid.contains(&actor) {
            return Err(error(format!("missing signed payment direction for eligible G14 actor {actor}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_preflight_cannot_count_an_individual_draft_payee() {
        let [a, b, c] = [1, 2, 3].map(Hash64::from_u64_word);
        let candidates = [(a, 1), (b, 1), (c, 1)];
        let bond = |n| PalwBondKeyV2(TransactionOutpoint::new(a, n));
        let planned = vec![(a, bond(1), a), (b, bond(2), b)];
        assert!(check_shared_payees(&candidates, planned.clone()).is_err());
        for third in [(a, bond(3), c), (c, bond(2), c)] {
            let mut duplicate = planned.clone();
            duplicate.push(third);
            assert!(check_shared_payees(&candidates, duplicate).is_err());
        }
        let mut all = planned;
        all.push((c, bond(3), c));
        assert!(check_shared_payees(&candidates, all).is_ok());
    }

    #[test]
    fn individual_preflight_combines_retained_directions_and_planned_signers() {
        let [a, b, c, producer] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let candidates = [(a, 1), (b, 1), (c, 1)];
        let bond = |n| PalwBondKeyV2(TransactionOutpoint::new(producer, n));
        let actors = (a, producer, bond(0));
        let first = (b, bond(1), b);
        let second = (c, bond(2), c);
        let check = |retained, planned: Vec<_>| check_planned_payees(&candidates, retained, planned, actors);
        assert!(check(vec![], vec![]).is_err());
        assert!(check(vec![first], vec![]).is_err());
        assert!(check(vec![first], vec![second]).is_ok());
        assert!(check(vec![first, second], vec![]).is_ok());
        assert!(check(vec![], vec![second, first]).is_ok());
        assert!(check(vec![first], vec![(c, bond(0), c)]).is_err());
        assert!(check(vec![first], vec![(c, bond(1), c)]).is_err());
        assert!(check(vec![first], vec![(b, bond(3), b), second]).is_err());
        assert!(check(vec![first], vec![(producer, bond(3), producer), second]).is_err());
        assert!(check_planned_payees(&candidates, vec![], [second], (a, b, bond(0))).is_ok());
    }

    #[test]
    fn every_possible_independent_draw_has_a_payee() {
        let [a, b, c, d] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let candidates = [(a, 1), (b, 1), (c, 1)];
        assert!(check_draw_payees(&candidates, a, b, &HashSet::from([c])).is_ok());
        assert!(check_draw_payees(&candidates, a, d, &HashSet::from([c])).is_err());
        assert!(check_draw_payees(&[(a, 1), (b, 1)], a, b, &HashSet::from([c])).is_err());
    }
}
