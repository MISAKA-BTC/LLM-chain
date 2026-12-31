//! T12 incident only. No spending key, network submission or role delegation.
//! Each signer reads its own local selected tip. A request supplies neither
//! the contract bytes nor an authority to override the deployed profile.
pub(crate) mod payments;
use super::{
    check_paid_profile, error, persist_new, selected_carriage,
    signing_journal::{Journal, Step, digest},
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_state_v2::{
        PalwBlockContextV2,
        t12_expired::consent::{POSSESSIONS_LEN, ROSTER_LEN, SeatReview, public_roster},
    },
    palw_tb1::common_keys::{CHANNEL_DOMAINS, POSSESSION_DOMAIN},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::common_keys::{read_key, read_operator_seed};
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(clap::Args, Debug)]
pub(crate) struct Options {
    #[arg(long)]
    pinned_block: Hash64,
    #[arg(long)]
    contract: Hash64,
    #[arg(long)]
    seat: u8,
    /// Ordered public commitment and four public keys per original seat.
    #[arg(long)]
    roster: PathBuf,
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand, Debug)]
enum Action {
    /// Verify the four-seat public roster without opening a signing key.
    Review,
    /// Produce only the four proofs of possession on this duty host.
    Possess {
        #[arg(long)]
        custody: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify the worker and issue one unfunded consent on the owner host.
    Consent {
        #[arg(long)]
        owner_seed: PathBuf,
        #[arg(long)]
        proof: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
}

type ResultOf<T> = Result<T, CliError>;

fn input(path: &Path, len: usize) -> ResultOf<Vec<u8>> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() != len as u64 {
        return Err(error("invalid T12 public input type or extent"));
    }
    let mut buf = Vec::with_capacity(len);
    file.take(len as u64 + 1).read_to_end(&mut buf).map_err(error)?;
    if buf.len() != len {
        return Err(error("T12 public input changed length"));
    }
    Ok(buf)
}

fn publish(path: &Path, bytes: &[u8]) -> CliResult {
    match fs::symlink_metadata(path) {
        Ok(_) if input(path, bytes.len())? == bytes => Ok(()),
        Ok(_) => Err(error("conflicting published T12 original")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => persist_new(path, |f| f.write_all(bytes).map_err(error)),
        Err(e) => Err(error(e)),
    }
}

// The same incident/seat/role always uses the same directory. Parent tips
// may advance, but cannot change the contract, key, body or custody proofs.
fn once(
    base: &Path,
    seat: u8,
    owner: bool,
    request: &serde_json::Value,
    sign: impl FnOnce() -> ResultOf<Vec<u8>>,
) -> ResultOf<Vec<u8>> {
    const LIMIT: usize = 96 << 10;
    let role = if owner { "owner" } else { "worker" };
    let root = base.canonicalize().map_err(error)?;
    let hold = File::open(&root).map_err(error)?;
    misaka_palw_remote::monetary_material::try_exclusive_lease(&hold).map_err(error)?;
    let dir = root.join(format!("t12-36536-{seat}-{role}"));
    let journal = Journal::open(&dir, digest(request)?)?;
    let encoded: String = match journal.begin(role, request, LIMIT)? {
        Step::Saved(saved) => saved,
        Step::Fresh(token) => {
            let result = sign()?;
            token.complete(&faster_hex::hex_string(&result))?;
            journal.inspect(role, request, LIMIT)?.ok_or_else(|| error("T12 signed original missing after write"))?
        }
    };
    let mut bytes = vec![0; if owner { 4627 } else { POSSESSIONS_LEN }];
    if encoded.len() != 2 * bytes.len() {
        return Err(error("T12 saved original has wrong length"));
    }
    faster_hex::hex_decode(encoded.as_bytes(), &mut bytes).map_err(error)?;
    Ok(bytes)
}

async fn current(node: &wallet::NodeView, tip: Hash64, daa: u64) -> CliResult {
    check_paid_profile(node).await?;
    let anchor = SeatReview::anchor();
    let reply = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-recovery-anchor".into(),
            key: format!("{tip}/{anchor}"),
        })
        .await
        .map_err(error)?;
    let row: serde_json::Value = serde_json::from_str(&reply.view_json).map_err(error)?;
    if !reply.available
        || !reply.found
        || reply.now_daa != daa
        || row["point"] != tip.to_string()
        || row["anchor"] != anchor.to_string()
        || row["stable"] != true
        || node.client.get_block_dag_info().await.map_err(error)?.sink != tip
    {
        return Err(error("T12 expiry is not finalized at this selected tip or the tip moved"));
    }
    Ok(())
}

fn worker(
    review: &SeatReview<'_>,
    keys: &kaspa_consensus_core::palw_state_v2::t12_expired::PublicSeat<'_>,
    custody: &Path,
    seat: u8,
    request: &serde_json::Value,
) -> ResultOf<Vec<u8>> {
    let mut pairs = Vec::with_capacity(4);
    for (file, expected) in
        ["signing", "channel-EXEC", "channel-PANEL", "channel-ROLE"].iter().zip(std::iter::once(keys.signing).chain(keys.channels))
    {
        let path = custody.join(format!("common-87-keys/common-{file}-87.seed"));
        let pair = ml_dsa_87::generate_key_pair(read_key(&path).map_err(error)?);
        if pair.verification_key.as_slice() != expected {
            return Err(error("T12 local custody differs from pinned public roster"));
        }
        pairs.push(pair);
    }
    let proof = once(custody, seat, false, request, || {
        let mut out = review.body().to_vec();
        for (i, (pair, domain)) in pairs.iter().zip(std::iter::once(POSSESSION_DOMAIN).chain(CHANNEL_DOMAINS)).enumerate() {
            if i > 0 {
                out.extend_from_slice(pair.verification_key.as_slice())
            }
            let signature =
                ml_dsa_87::sign(&pair.signing_key, review.body(), domain, [0; 32]).map_err(|_| error("T12 key signing failed"))?;
            out.extend_from_slice(signature.as_slice());
        }
        Ok(out)
    })?;
    review.check_possessions(&proof).map_err(error)?;
    Ok(proof)
}

pub(crate) async fn run(ctx: &Ctx, opts: Options) -> CliResult {
    let Options { pinned_block: tip, contract, seat, roster, action } = opts;
    if ctx.network != "testnet-12"
        || ctx.paid_devnet.is_some()
        || ctx.palw_drill_genesis_salt.is_some()
        || !ctx.rpc.as_deref().is_some_and(crate::node::paid_devnet_rpc_is_loopback)
        || seat >= 4
    {
        return Err(error("T12 replacement requires testnet-12, a seat 0..3 and explicit numeric loopback --rpc"));
    }
    let roster = input(&roster, ROSTER_LEN)?;
    let node = wallet::connect(ctx).await?;
    if node.params.palw_t12_enrollment.as_ref().is_none_or(|p| p.id() != contract) {
        return Err(error("T12 replacement contract not installed or different from requested ID"));
    }
    check_paid_profile(&node).await?;
    let (view, header) = selected_carriage(&node, tip).await?;
    let at = PalwBlockContextV2 { block: tip, daa_score: header.daa_score, blue_score: header.blue_score, subsidy: 0 };
    let review = SeatReview::open(&node.params, &view.state, &at, contract, seat, &roster).map_err(error)?;
    let deadline = review.deadline_exclusive();
    let request = json!({"incident":review.incident(),"contract":contract,"seat":seat,
        "body":digest(&review.body().as_slice())?,"roster":digest(&roster)?,"owner":digest(&review.owner())?});
    let (output, packet) = match action {
        Action::Review => {
            current(&node, tip, header.daa_score).await?;
            let owner = kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(review.owner());
            let scope = node
                .params
                .palw_t12_enrollment
                .as_ref()
                .ok_or_else(|| error("missing T12 profile"))?
                .holder_scope(&node.params, owner, None)
                .map_err(error)?
                .filter(|s| s.seat == seat)
                .ok_or_else(|| error("wrong replacement duty owner"))?;
            let keys = public_roster(&roster).map_err(error)?;
            let slot = &keys[seat as usize];
            let channels = slot.channels.map(kaspa_consensus_core::palw_tb1::common_keys::channel_commitment);
            if !scope.matches_worker(slot.signing, channels) {
                return Err(error("replacement custody differs from the pinned seat"));
            }
            let duty = json!({"initialAssignment":scope.assignment, "initialAuthority":scope.authority, "profile":scope.profile,
                "owner":owner, "worker":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(slot.signing), "channels":channels,
                "serviceFromDaa":scope.service_from, "serviceUntilExclusive":scope.service_until,
                "evidenceUntilExclusive":scope.evidence_until, "exposureSompi":scope.exposure});
            println!(
                "{}",
                json!({"review":request,"tip":tip,"endExclusive":deadline,"requiredDuty":duty,"signed":false,"submitted":false})
            );
            return Ok(());
        }
        Action::Possess { custody, output } => {
            let keys = public_roster(&roster).map_err(error)?;
            current(&node, tip, header.daa_score).await?;
            (output, worker(&review, &keys[seat as usize], &custody, seat, &request)?)
        }
        Action::Consent { owner_seed, proof, output } => {
            let proof = input(&proof, POSSESSIONS_LEN)?;
            review.check_possessions(&proof).map_err(error)?;
            let request = json!({"review":request,"workerProof":digest(&proof)?});
            let path = owner_seed.canonicalize().map_err(error)?;
            let root = path.parent().ok_or_else(|| error("invalid owner key location"))?;
            current(&node, tip, header.daa_score).await?;
            let owner = ml_dsa_87::generate_key_pair(read_operator_seed(&owner_seed).map_err(error)?);
            if owner.verification_key.as_slice() != review.owner() {
                return Err(error("T12 ownership key differs from registered owner"));
            }
            let sig = once(root, seat, true, &request, || {
                Ok(ml_dsa_87::sign(&owner.signing_key, review.body(), review.owner_domain(), [0; 32])
                    .map_err(|_| error("T12 consent signing failed"))?
                    .as_slice()
                    .to_vec())
            })?;
            (output, review.complete(&proof, &sig).map_err(error)?)
        }
    };
    current(&node, tip, header.daa_score)
        .await
        .map_err(|e| error(format!("original retained, recheck under a fresh pin before export: {}", e.msg)))?;
    publish(&output, &packet)?;
    println!(
        "{}",
        json!({"contract":contract,"seat":seat,"tip":tip,"endExclusive":deadline,
        "bytes":packet.len(),"output":output,"funded":false,"submitted":false})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovered_consent_requires_the_identical_request_and_never_resigns() {
        let dir = tempfile::tempdir().unwrap();
        let req = json!({"contract":"fixture","seat":2});
        let saved = once(dir.path(), 2, true, &req, || Ok(vec![1; 4627])).unwrap();
        let again = once(dir.path(), 2, true, &req, || panic!("second signature")).unwrap();
        assert_eq!(saved, again);
        assert!(once(dir.path(), 2, true, &json!({"contract":"other"}), || panic!("new contract")).is_err());
        let path = dir.path().join("out");
        publish(&path, &saved).unwrap();
        publish(&path, &again).unwrap();
        assert!(publish(&path, &vec![2; 4627]).is_err());
        assert_eq!(input(&path, 4627).unwrap(), saved);
        assert!(once(dir.path(), 2, false, &req, || Err(error("interrupted"))).is_err());
        assert!(once(dir.path(), 2, false, &req, || panic!("bare intent retried")).is_err());
    }
}
