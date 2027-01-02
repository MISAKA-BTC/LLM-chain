//! Explicit feature-only loopback private construction entry point. Public
//! kaspad Args/presets never select this constructor. Real PoW and exact salted
//! monetary genesis remain mandatory; private mechanics are not release approval.
#![allow(warnings)]
#[path="rfc12_private/gc2_bootstrap.rs"]
mod gc2_bootstrap;
#[path="rfc12_private/edge_preview.rs"]
mod edge_preview;
#[path="rfc12_private/first_listing.rs"]
mod first_listing;
use kaspa_consensus_core::config::{
    Config,
    drill::{PalwDrillSaltV1, palw_chain_params_v1, palw_drill_network_v1},
    private_population::{PrivatePopulationV1, derive_private_population_v1},
};
use kaspad_lib::{
    args::Args,
    daemon::{DESIRED_DAEMON_SOFT_FD_LIMIT, MINIMUM_DAEMON_SOFT_FD_LIMIT, Runtime},
    private_integration::{
        AdditionalCampaignWorkersV1, PrivateKernelMaterialReplacementSpecV4, PrivateKernelPaidCheckSpecV4,
        PrivateKernelPaidMaterialGenerationSpecV5, PrivateKernelPaidReplaceSpecV4, PrivateKernelPaidWorkSpecV4,
        PrivateNativeCustodySpecV3, PrivatePaidMaterialGenerationExportSpecV5, PrivatePaidObservationClaimsV5,
        PrivateProtectedClaimProfileV3, PrivateRecoveryAckFeeSpecV4, PrivateSourceBootstrapCheckerSpecV1,
        PrivateSourceBootstrapProducerSpecV1, create_private_integration_core_with_campaign_workers_v1,
        create_private_integration_core_with_native_custody_v3, create_private_integration_core_with_native_custody_v4,
        create_private_integration_core_with_runtime, create_private_integration_core_with_source_workers_v1,
        export_private_complete_bootstrap_v1, export_private_paid_bootstrap_v3, export_private_paid_bootstrap_v4,
        export_private_paid_program_work_v3, export_private_protected_bootstrap_v3, export_private_source_paid_bootstrap_v1,
        generate_private_paid_request_v4, prepare_private_integration_probe, private_complete_check_params_v1,
        private_g14_drill_params_v1, private_late_retirement_params_v1, private_native_settlement_params_v1,
        private_paid_claim_params_v3, private_paid_claim_params_v4, private_probe_manifest,
        private_source_bootstrap_paid_params_with_consumer_v6, private_source_bootstrap_params_v1,
        private_source_verifier_economics_params_v2,
    },
};
use std::{collections::BTreeMap, path::Path, sync::Arc};
const USAGE: &str = "misaka-rfc12-private-node (requires --features private-integration-config)
Paid isolated inspection/node: --print-paid-devnet-genesis|--paid-devnet-node|--stage-paid-p2-prefix NETWORK MANIFEST SHA256 RELEASE_PROFILE
  --stage-paid-p2-prefix creates a fresh loopback archive strictly before the audited P2 annex.
  Only this stage accepts --prefix-history ABSOLUTE_JSON SHA256 for ordinary block-by-block predecessor validation.
  --prefix-follow on one W13 archive waits for the eight replayed identities on stdin before ordinary clock recovery.
  --paid-exec-realtime enables current-round-only production on an isolated GC2 EXEC annex with a TX profile.
  --tb1-first-listing JSON previews the deferred private MAD2 opening in inspection mode only.
  --paid-native-pq FILE SHA256 activates native AccountPolicy only on fresh paid genesis. Cannot combine with --paid-falcon.
  --paid-falcon FILE SHA256 pins the PQ account and Falcon schedule from first startup on a fresh paid genesis.
  --isolated-delivery-receiver ABSOLUTE_JSON SHA256 pins the paid P2 local receipt service (Unix archival only).
  --initial-p2-terms ABSOLUTE_JSON SHA256 inspects a proposal with --gc2-bootstrap-sources in print mode only.
  --gc2-isolated-profile FILE SHA256 retains its independently audited P2 capability.
  --common-role-release-v2 ABSOLUTE_JSON SHA256 installs a genesis-bound ROLE release fence.
  --minimal-gc2-activation ABSOLUTE_JSON SHA256 adds the first explicit native schedule and MinimalGC2 profile.
  Every policy value and the exact prior identity/schedule/params and selected adoption parent are mandatory.
  Existing native schedules, profiles, P2 manifests, keys and signed contracts are never replaced.
--private-probe-profile=native-v1|tb1-v1|tb1-native-v1|tb1-short-v1|fow1-public-final-v1|fow1-paid-qf1-v1|fow1-paid-qf1-fast-v1|population-v1|complete-v1|paid-v3|paid-v4|g14-v1|protected-v3|source-v1|source-paid-v1 --private-probe-salt=HEX --testnet --netsuffix=12
protected-v3 requires --private-probe-protected-policy=ABSOLUTE_JSON: version 3, complete planning and manifest declarations,
  and tokenizer_policy_path naming an absolute Borsh TokenizerRegistrationPolicyV1. Parsed once; no capacity/price defaults.
  Their common finite activation must follow all shipped prerequisites. Native validators and real PoW remain mandatory.
  A salt starting with the ASCII bytes MISAKA/P200/V1/ selects a fresh isolated lifecycle genesis.
  This variant requires private-integration-clock and activates protected registration at DAA 200.
Optional isolated historical time (--features private-integration-clock, protected-v3 or a TB1 node mode only):
  --private-probe-clock-file=ABSOLUTE_JSON and KASPA_TEST_CLOCK_ISOLATED=1.
  File: {\"version\":1,\"genesis\":\"EXACT_HASH\",\"timestampMs\":INTEGER}. All isolated peers share it.
  Atomic file updates may advance at most one heartbeat interval, never past real wall time.
  Only process observation time changes; DAA, activation, PoW and consensus deadlines are unchanged.
Optional --private-probe-source-verifier-economics-policy=ABSOLUTE_BORSH supplies explicit dormant\nprivate prepayment/liability terms; it supplies no acceptance or policy approval.\nsource-v1/source-paid-v1 require --private-probe-source-policy=ABSOLUTE_BORSH (explicit nonzero activation and full policy;
  no values are selected or approved) and optionally --private-probe-source-check=ABSOLUTE_JSON
  (one actual drawn slot, registered model material, independent carrier key/input and finite resource/fee caps).
  --private-probe-source-open=ABSOLUTE_JSON opens one actual native claim with its real producer key;
  optional production generates direct Program work and submits separate immutable seal/reveal/open carriers;
  source-paid-v1 combines the exact paid-v4 base and this explicit source policy on every node.
  --private-probe-paid-bootstrap-source-policy=ABSOLUTE_BORSH optionally arms the distinct V6 consumer
  (u64 nonzero scheduled activation, PaidBootstrapSourcePolicyV6); all nodes must use the exact same policy.
tb1-v1, tb1-native-v1, tb1-short-v1 and both fow1 profiles require --private-probe-tb1-dir=DIR containing public plan.borsh and panel.borsh.
  fow1-paid-qf1-v1 enables the fixed-scale Qwen3-8B rehearsal on its own private genesis.
  fow1-public-final-v1 commits the one-seat RFC-0011 claim generation on a separate private genesis.
  fow1-paid-qf1-fast-v1 uses a separate genesis with fixed short TB1 and DAG maturity windows.
  Either paid profile additionally accepts --private-probe-extra-tb1-holder=DIR for a second independently enrolled holder.
  tb1-short-v1 pins a separate genesis for DAA-1 registration and native settlement.
  tb1-native-v1 binds a separate genesis and uses the isolated native-v1 settlement policy at DAA 1.
  Offline first enrollment: --private-probe-enroll-tb1-holder=DIR with plan.borsh, signing.seed, storage.key and outbox/.
population-v1 additionally requires --private-probe-bonds=N (actual funded registry only).
g14-v1 (the G14 collusion drill, scripts/drills/g14_collusion_drill.py): --private-probe-g14-at=N (0: every G14 fence from
  genesis; N > 0: testnet-12's shipped rules below N and the DAA-14,000 candidate set from N), --private-probe-g14-set=full|
  route-required-only | kernel-slice (default full), --private-probe-panel-seats=3..5 (default 3; R-core+ fixes the quorum at 3). Armed through drill arming records naming
  this genesis and height, never pinned; the shipped validation still refuses the ruleset.
Any profile: --private-probe-retirement-daa=N (N >= 2) arms palw_dns_retirement_v1 at DAA N instead of DAA 1, so a private
  run accumulates DNS-validator history before the fence (RFC-0012 §4.4); Rule E and its commitment stay at DAA 1. The
  height is part of the profile's identity: every node, export and print of one run must name the same N.
Read-only mode: --print-private-probe-profile
Offline export: --private-probe-export-bootstrap=FRESH_DIRECTORY (complete-v1, paid-v3, paid-v4, source-paid-v1 or protected-v3)
  protected-v3 exports only salted keys, their existing genesis outpoints and the exact parsed policy;
  it does not create a model, registration, claim, approval or chain state.
Generate authenticated live paid-v4 request:
  --private-probe-request-rpc=ws://127.0.0.1:PORT --private-probe-request-block=PINNED_HASH
  --private-probe-request-spec=JSON --private-probe-request-inputs=BORSH --private-probe-generate-paid-request=NEW_FILE
Offline actual paid Program work: --private-probe-paid-request=FILE --private-probe-export-paid-work=FRESH_DIRECTORY
paid-v3/paid-v4 node mode, RFC-0008 PAV3 native custody (unverified, unapproved mechanics):
  --private-probe-native-provider-keys=SEED_FILE@TXID:INDEX,SEED_FILE@TXID:INDEX[,...] (fixture seats, >=2 operators)
  --private-probe-native-provider-listen=ADDR:PORT (serve them to other private nodes; omit to serve this producer)
  --private-probe-native-exchange=ADDR:PORT (this node's producer seals through that provider service, signing each
    request with its --palw-producer-key; responses are verified with the chain's registered roster keys)
  --private-probe-native-network=loopback|remote (default loopback; remote admits separate hosts — every frame is
    ML-DSA-87 authenticated, nothing is encrypted: the exchanged material is public)
paid-v4 hosted providers additionally require an explicit ACK carrier fee payer:
  --private-probe-recovery-ack-key=ABSOLUTE_SEED_FILE
  --private-probe-recovery-ack-funding=TXID:INDEX[,TXID:INDEX,...]
  --private-probe-recovery-ack-fee-cap=SOMPI (maximum per carrier; same-key confirmed change may fund later ACKs)
  --private-probe-native-recovery-providers=TXID:INDEX,TXID:INDEX[,...] (v4 producing custody nodes; sorted distinct 2..8)
  --private-probe-paid-generation-export=ABSOLUTE_JSON (readonly own-state original-consent export for V5;
    exact expected sequence/current consent; immutable output, no payer/producer required)
  --private-probe-paid-observe-claims=HASH64[,HASH64,...] (1..64 exact base claims; readonly native facts,
    selected approval and full one-time settlement remain UNKNOWN without their complete evidence)
  --private-probe-kernel-paid-work=ABSOLUTE_JSON (explicit all-target producer work, owned outbox,
    separate producer carrier payer/funding and input/material/workspace/fee limits; never native acceptance by itself;
    V6 new work additionally needs source_lock_funding_outpoint + maximum_source_lock_fee_sompi,
    independent of original claim inputs; no Fund operation is synthesized)
  --private-probe-kernel-paid-check=ABSOLUTE_JSON (explicit assigned checker bond/key, provider endpoint,
    acquisition limits and separate receipt payer/funding; checker-only mode needs no producer exchange)
  --private-probe-kernel-replace=ABSOLUTE_JSON (sponsor's bounded provider replacement for one root: new sorted
    2..8 roster, signed valid_until_daa and input cap; replays the producer outbox's own request/context, never native
    acceptance by itself)
  --private-probe-kernel-paid-material-generation-v5=ABSOLUTE_JSON (exact original signed claim continuation,
    separate explicit funding slot/fee cap; exclusive with paid-work and material-replacement workers)
  --private-probe-kernel-paid-material-generation-v7=ABSOLUTE_JSON (version7 private authorization,
    exact original signed V6 source-policy commit; same native generation metadata, distinct immutable V7 WAL,
    exclusive with V5/original producer/replacement; no new enrollment/context/source draw)
  --private-probe-kernel-material-replacement=ABSOLUTE_JSON (original producer's explicit replacement sender,
    immutable context/bundle/intent, input byte/heap limits and durable proposal WAL; provider funds its carrier)
Node mode additionally needs explicit loopback P2P/gRPC/wRPC listeners, absolute owned --appdir,
--nodnsseed --outpeers=0 --disable-upnp. Ordinary node flags are parsed by the shipped Args parser.
The manifest exposes exact policy/monetary identity and releaseApproval=false; it does not prove
useful-work maturity, source independence, 128-bit security, pruned IBD, market fills or resource acceptance.";
#[derive(Debug)]
struct PrivateFlags {
    values: BTreeMap<String, String>,
    print: bool,
    help: bool,
    ordinary: Vec<String>,
}
fn split(args: Vec<String>) -> Result<PrivateFlags, String> {
    let mut out = PrivateFlags {
        values: BTreeMap::new(),
        print: false,
        help: false,
        ordinary: vec![args.first().cloned().unwrap_or_else(|| "misaka-rfc12-private-node".into())],
    };
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--print-private-probe-profile" {
            if out.print {
                return Err("duplicate private print option".into());
            }
            out.print = true;
        } else if matches!(arg.as_str(), "--help" | "-h") {
            out.help = true;
        } else {
            let (name, inline) = arg.split_once('=').map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            if name.starts_with("--private-probe-") {
                if !matches!(
                    name,
                    "--private-probe-profile"
                        | "--private-probe-salt"
                        | "--private-probe-bonds"
                        | "--private-probe-export-bootstrap"
                        | "--private-probe-paid-request"
                        | "--private-probe-export-paid-work"
                        | "--private-probe-native-provider-keys"
                        | "--private-probe-native-provider-listen"
                        | "--private-probe-native-exchange"
                        | "--private-probe-native-network"
                        | "--private-probe-recovery-ack-key"
                        | "--private-probe-recovery-ack-funding"
                        | "--private-probe-recovery-ack-fee-cap"
                        | "--private-probe-native-recovery-providers"
                        | "--private-probe-kernel-paid-work"
                        | "--private-probe-kernel-paid-check"
                        | "--private-probe-kernel-replace"
                        | "--private-probe-retirement-daa"
                        | "--private-probe-enroll-tb1-holder"
                        | "--private-probe-extra-tb1-holder"
                        | "--private-probe-tb1-dir"
                        | "--private-probe-g14-at"
                        | "--private-probe-g14-set"
                        | "--private-probe-panel-seats"
                        | "--private-probe-protected-policy"
                        | "--private-probe-clock-file"
                        | "--private-probe-request-rpc"
                        | "--private-probe-request-block"
                        | "--private-probe-request-spec"
                        | "--private-probe-request-inputs"
                        | "--private-probe-generate-paid-request"
                        | "--private-probe-kernel-paid-material-generation-v5"
                        | "--private-probe-kernel-paid-material-generation-v7"
                        | "--private-probe-kernel-material-replacement"
                        | "--private-probe-source-policy"
                        | "--private-probe-source-verifier-economics-policy"
                        | "--private-probe-paid-bootstrap-source-policy"
                        | "--private-probe-source-check"
                        | "--private-probe-source-open"
                        | "--private-probe-paid-generation-export"
                        | "--private-probe-paid-observe-claims"
                ) {
                    return Err(format!("unknown private option {name}"));
                }
                let value = if let Some(v) = inline {
                    v.to_owned()
                } else {
                    i += 1;
                    args.get(i).filter(|v| !v.starts_with("--")).ok_or_else(|| format!("{name} needs a value"))?.clone()
                };
                if value.is_empty() || out.values.insert(name.to_owned(), value).is_some() {
                    return Err(format!("empty or duplicate private option {name}"));
                }
            } else {
                out.ordinary.push(arg.clone());
            }
        }
        i += 1;
    }
    Ok(out)
}
fn private_fd_budget(args: &Args) -> Result<i32, String> {
    let limit = kaspa_utils::fd_budget::try_set_fd_limit(DESIRED_DAEMON_SOFT_FD_LIMIT).map_err(|e| e.to_string())?;
    if limit < MINIMUM_DAEMON_SOFT_FD_LIMIT {
        return Err(format!("private node needs at least {MINIMUM_DAEMON_SOFT_FD_LIMIT} file descriptors"));
    }
    let available = i32::try_from(limit).map_err(|_| "private descriptor limit exceeds the node budget type")?;
    let rpc_clients = i32::try_from(args.rpc_max_clients).map_err(|_| "RPC client count exceeds the node budget type")?;
    let inbound = i32::try_from(args.inbound_limit).map_err(|_| "inbound count exceeds the node budget type")?;
    let outbound = i32::try_from(args.outbound_target).map_err(|_| "outbound count exceeds the node budget type")?;
    let budget = available
        .checked_sub(rpc_clients)
        .and_then(|n| n.checked_sub(inbound))
        .and_then(|n| n.checked_sub(outbound))
        .filter(|n| *n > 0)
        .ok_or("private file descriptor budget exhausted")?;
    Ok(budget)
}

fn run(raw: Vec<String>) -> Result<(), String> {
    if let [_, mode, file, pin] = raw.as_slice() && mode == "--print-direct-role-descriptor" {
        use kaspa_consensus_core::{config::gc2_input, palw_tb1::common_role::handover::generation::Rules};
        let raw = gc2_input::read_pinned_bytes(Path::new(file), pin, 4096)?;
        let rules: Rules = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        if rules.genesis != Default::default() || rules.prior_schedule != Default::default()
            || rules.prior_params != Default::default() {
            return Err("pre-Genesis descriptor requires empty Genesis and predecessor fields".into());
        }
        println!("{}", serde_json::json!({"generationDescriptor":rules.direct_descriptor(),
            "sourceCommit":kaspad_lib::revision::hash_str(),"activationApproved":false}));
        return Ok(());
    }
    if matches!(raw.as_slice(), [_, option] if option == "--version") {
        println!("misaka-rfc12-private-node {}", kaspa_utils::git::version_with_commit());
        return Ok(());
    }
    if raw.get(1).is_some_and(|arg| matches!(arg.as_str(), "--print-paid-devnet-genesis" | "--paid-devnet-node" | "--stage-paid-p2-prefix")) {
        let [program, mode, network, path, digest, economics, options @ ..] = raw.as_slice() else {
            return Err("expected --print-paid-devnet-genesis NETWORK MANIFEST SHA256 RELEASE_PROFILE".into());
        };
        // Prefix construction must take the live four-DB audit path, never
        // the inspection/export path. It cannot consume a Minimal policy.
        let prefix = mode == "--stage-paid-p2-prefix";
        let mode = if prefix { "--paid-devnet-node" } else { mode.as_str() };
        let manifest = kaspa_consensus_core::config::paid_devnet::GenesisManifest::load_pinned(network, Path::new(path), digest)?;
        let mut summary = manifest.summary().map_err(|e| e.to_string())?;
        let mut params = manifest.assemble(Path::new(economics))?;
        let mut options = options.to_vec();
        if let [flag, input, sha] = options.as_slice() && flag == "--derive-w13-market" {
            if mode != "--print-paid-devnet-genesis" || network != "devnet-1" {
                return Err("W13 market derivation is inspection only".into());
            }
            let bytes = kaspa_consensus_core::config::gc2_input::read_pinned_bytes(Path::new(input), sha, 65536)?;
            let mut preview = params.preview_w13_market(&bytes)?;
            preview["sourceCommit"] = kaspad_lib::revision::hash_str().into();
            preview["inputSha256"] = sha.as_str().into();
            preview["manifestSha256"] = digest.as_str().into();
            println!("{preview}");
            return Ok(());
        }
        if let [flag, point, sha, source_flag, sources, source_sha] = options.as_slice()
            && flag == "--observe-w13-funding" && source_flag == "--gc2-bootstrap-sources"
        {
            if mode != "--print-paid-devnet-genesis" || network != "devnet-1"
                || kaspa_consensus_core::pq_accounts::trust_anchor::checked_release(params.net, params.genesis.hash)
                    .map_err(|e| e.to_string())?.is_some()
            {
                return Err("funding observation requires an isolated paid Genesis inspection".into());
            }
            let inventory = kaspad_lib::gc2_bootstrap::observe_funding(
                &params, Path::new(point), sha, Path::new(sources), source_sha)?;
            println!("{}", serde_json::json!({
                "activationAuthorized": false, "sourceCommit": kaspad_lib::revision::hash_str(),
                "genesis": params.genesis.hash, "manifestSha256": digest, "selectionSha256": sha,
                "sourcesSha256": source_sha, "fourDbBootstrapInventory": inventory,
            }));
            return Ok(());
        }
        let mut isolated = None;
        let mut preparing_p2 = false;
        let mut prefix_history = None;
        let mut prefix_follow = false;
        let mut falcon_input = None;
        let mut native_pq_input = None;
        let mut capacity_input: Option<(std::path::PathBuf, String)> = None;
        let mut generation_input: Option<(std::path::PathBuf, String)> = None;
        let mut role_release_input: Option<(std::path::PathBuf, String)> = None;
        let mut minimal_input: Option<(std::path::PathBuf, String)> = None;
        #[cfg(unix)]
        let mut receiver_input = None;
        let mut audit_sources:Option<(std::path::PathBuf,String)>=None;
        let mut index = 0;
        while index < options.len() {
            if options[index] == "--prefix-follow" {
                if !prefix || prefix_follow {
                    return Err("prefix follow is a single isolated archive option".into());
                }
                prefix_follow = true;
                options.remove(index);
                continue;
            }
            if options[index] == "--prefix-history" {
                if !prefix || prefix_history.is_some() || options.len() < index + 3 {
                    return Err("one pinned predecessor history is allowed only during fresh P2 prefix construction".into());
                }
                prefix_history = Some((std::path::PathBuf::from(&options[index + 1]), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            #[cfg(unix)]
            if options[index] == "--isolated-delivery-receiver" {
                if mode != "--paid-devnet-node" || receiver_input.is_some() || options.len() < index + 3 {
                    return Err("expected one --isolated-delivery-receiver ABSOLUTE_JSON SHA256 on a paid Devnet node".into());
                }
                receiver_input = Some((options[index + 1].clone(), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            if options[index] == "--paid-native-pq" {
                if native_pq_input.is_some() || options.len() < index + 3 || !cfg!(feature = "evm") {
                    return Err("expected one --paid-native-pq ABSOLUTE_JSON SHA256 on an EVM build".into());
                }
                native_pq_input = Some((options[index + 1].clone(), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            if options[index] == "--paid-falcon" {
                if falcon_input.is_some() || options.len() < index + 3 || !cfg!(feature = "evm") {
                    return Err("expected one --paid-falcon ABSOLUTE_JSON SHA256 on an EVM build".into());
                }
                falcon_input = Some((options[index + 1].clone(), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            if options[index] == "--tb1-generation-rules" {
                if generation_input.is_some() || options.len() < index + 3 {
                    return Err("expected one --tb1-generation-rules ABSOLUTE_JSON SHA256".into());
                }
                generation_input = Some((options[index + 1].clone().into(), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            if options[index] == "--common-role-release-v2" {
                if role_release_input.is_some() || options.len() < index + 3 {
                    return Err("expected one --common-role-release-v2 ABSOLUTE_JSON SHA256".into());
                }
                role_release_input = Some((options[index + 1].clone().into(), options[index + 2].clone()));
                options.drain(index..index + 3);
                continue;
            }
            if options[index] == "--minimal-gc2-activation" {
                if minimal_input.is_some() || options.len() < index + 3 {
                    return Err("expected one --minimal-gc2-activation ABSOLUTE_JSON SHA256".into());
                }
                minimal_input = Some((options[index + 1].clone().into(), options[index + 2].clone()));
                options.drain(index..index + 3); continue;
            }
            if options[index] == "--gc2-capacity" {
                if capacity_input.is_some() || options.len() < index + 3 { return Err("expected one --gc2-capacity FILE SHA256".into()); }
                capacity_input = Some((options[index + 1].clone().into(), options[index + 2].clone()));
                options.drain(index..index + 3); continue;
            }
            if options[index]=="--gc2-bootstrap-sources" {
                if audit_sources.is_some() || options.len()<index+3{return Err("expected one --gc2-bootstrap-sources FILE SHA256".into());}
                audit_sources=Some((options[index+1].clone().into(),options[index+2].clone()));
                options.drain(index..index+3);continue;
            }
            if options[index] == "--initial-p2-terms" {
                if mode != "--print-paid-devnet-genesis" || isolated.is_some() || options.len() < index + 3 {
                    return Err("initial P2 terms require one inspection-only proposal and no installed profile".into());
                }
                isolated = Some(kaspa_consensus_core::config::gc2_isolated::inspect_initial_terms(
                    Path::new(&options[index + 1]), &options[index + 2],
                )?);
                preparing_p2 = true;
                options.drain(index..index + 3);
                continue;
            }
            if options[index] != "--gc2-isolated-profile" { index += 1; continue; }
            if isolated.is_some() || options.len() < index + 3 {
                return Err("expected one --gc2-isolated-profile FILE SHA256".into());
            }
            isolated = Some(kaspa_consensus_core::config::gc2_isolated::load_pinned(
                Path::new(&options[index + 1]), &options[index + 2],
            )?);
            options.drain(index..index + 3);
        }
        if let Some((path, pin)) = native_pq_input {
            if falcon_input.is_some() { return Err("native PQ trial excludes --paid-falcon".into()); }
            summary["nativePqTrial"] = params.install_paid_native_pq(Path::new(&path), &pin)?;
        }
        if let Some((path, pin)) = falcon_input {
            summary["falconTrial"] = params.install_paid_falcon(Path::new(&path), &pin)?;
        }
        if prefix {
            kaspad_lib::private_integration::initial_prefix::check_options(&options)?;
            if prefix_follow && prefix_history.is_none() {
                return Err("prefix follow requires the audited block archive".into());
            }
            if minimal_input.is_some() || isolated.is_none() || audit_sources.is_none() {
                return Err("prefix requires an audited initial P2 and no Minimal policy".into());
            }
            #[cfg(unix)]
            if receiver_input.is_some() {
                return Err("delivery receiver unavailable on a prefix".into());
            }
        }
        if preparing_p2 && (audit_sources.is_none() || minimal_input.is_some() || capacity_input.is_some()
            || generation_input.is_some() || role_release_input.is_some() || !options.is_empty())
        {
            return Err("initial P2 inspection requires four native sources and no later policy".into());
        }
        if audit_sources.is_some() && isolated.is_none(){return Err("four-DB source inventory requires a pinned GC2 profile".into())}
        if capacity_input.is_some() && isolated.is_none() { return Err("prospective capacity requires its pinned base P2 profile".into()); }
        if minimal_input.is_some() && isolated.is_none() { return Err("MinimalGC2 activation requires its pinned base P2 profile".into()); }
        // Keep the exact predecessor used to install the pinned profile.
        // Later capacity and policy files can change the live params ID.
        // An initial P2 proposal is inspected against the four original
        // owners before any profile installation. A node or a later
        // policy instead needs the final settings for the recovery pin.
        // A release-pinned export must check the final configuration
        // against the same predecessor before creating any output.
        let pinned_network = audit_sources.is_some()
            && kaspa_consensus_core::pq_accounts::trust_anchor::checked_release(params.net, params.genesis.hash)
                .map_err(|e| e.to_string())?.is_some();
        let inspect_initial = !pinned_network && mode == "--print-paid-devnet-genesis" && minimal_input.is_none()
            && capacity_input.is_none() && generation_input.is_none() && role_release_input.is_none()
            && isolated.is_some_and(|m| m.exec_annex.is_some());
        let bootstrap_predecessor = audit_sources.as_ref().filter(|_| !inspect_initial).map(|_| params.clone());
        if let Some(manifest) = isolated {
            if manifest.version==2 && mode=="--paid-devnet-node" && audit_sources.is_none(){
                return Err("new isolated GC2 node requires --gc2-bootstrap-sources FILE SHA256".into());
            }
            if let Some((path,pin))=audit_sources.as_ref().filter(|_| inspect_initial) {
                let profile=kaspa_consensus_core::palw_gc2::profile::Gc2Profile::adopt(&params,manifest).map_err(|e|format!("{e:?}"))?;
                let findings=gc2_bootstrap::audit(&params,profile,path,pin,mode=="--paid-devnet-node")?;
                if mode == "--print-paid-devnet-genesis" && manifest.exec_annex.is_some() && minimal_input.is_none() {
                    let observations: Vec<_> = findings.iter().map(|r| r.observed_checkpoint()).collect();
                    let candidate = manifest.initial_annex_candidate(&observations)
                        .map_err(|e| format!("initial P2 checkpoint differs from the pinned point or schedule: {e:?}"))?;
                    let proposed = kaspa_consensus_core::palw_gc2::profile::Gc2Profile::adopt(&params, candidate)
                        .map_err(|e| format!("invalid isolated P2 candidate: {e:?}"))?;
                    let bytes = candidate.to_bytes().map_err(|e| e.to_string())?;
                    summary["initialP2Candidate"] = serde_json::json!({
                        "inputProfileId": profile.id().to_string(),
                        "profileId": proposed.id().to_string(),
                        "matchesPinnedBootstrap": candidate == manifest,
                        "manifestHex": faster_hex::hex_string(&bytes),
                        "sha256": kaspa_consensus_core::config::gc2_input::sha256_reader(&bytes[..]).map_err(|e| e.to_string())?,
                        "activationAuthorized": false,
                    });
                }
                summary["fourDbBootstrapInventory"]=serde_json::to_value(&findings).map_err(|e|e.to_string())?;
            }
            if preparing_p2 {
                // Never install a JSON proposal, even for the remainder of inspection.
                summary["build"] = serde_json::json!({ "sourceCommit": kaspad_lib::revision::hash_str() });
                println!("{summary}");
                return Ok(());
            }
            params.install_isolated_gc2_profile(manifest)?;
            if let Some((path, pin)) = &capacity_input {
                params.install_gc2_capacity_file(path, pin)?;
            }
            params.validate_palw_v2().map_err(|e| e.to_string())?;
            let profile = params.isolated_gc2_profile().ok_or("isolated GC2 installation failed")?;
            summary["isolatedGc2"] = serde_json::json!({
                "profileId": profile.id().to_string(),
                "activationDaa": profile.manifest().activation_daa,
                "headerVersion": profile.manifest().header_version,
                "bootstrapBlock": profile.manifest().bootstrap.block.to_string(),
                "bootstrapDaa": profile.manifest().bootstrap.daa_score,
                "bootstrapBlue": profile.manifest().bootstrap.blue_score,
                "maturityFromDaa": profile.manifest().maturity.map(|rules| rules.from_daa),
                "maturityRulesId": profile.manifest().maturity_rules_id().map_err(|e| format!("{e:?}"))?.map(|id| id.to_string()),
            });
        }
        if let Some(annex) = params.isolated_gc2_profile().and_then(|p| p.manifest().exec_annex) {
            summary["isolatedGc2"]["execAnnex"] = serde_json::json!({
                "version": annex.version, "activationDaa": annex.activation_daa,
                "txProfileId": annex.tx_profile.to_string(), "scheduleId": annex.schedule_id.to_string(),
            });
        }
        if let Some((path, pin)) = minimal_input {
            let (value, tx) = params.install_isolated_policy_file(&path, &pin)?;
            let mut view = value.view().map_err(|e| e.to_string())?;
            if let Some(profile) = tx {
                view["txProfile"] = serde_json::json!({"id": profile.id(), "policy": profile});
            }
            if let Some(market) = params.palw_batch_auction {
                view["marketTrial"] = serde_json::json!({"rules":market,"paramsId":params.consensus_params_id(),
                    "scheduleId":params.consensus_schedule_id()});
            }
            view["inputPath"] = path.display().to_string().into();
            view["inputSha256"] = pin.into();
            summary["minimalGc2Activation"] = view;
        }
        if let Some((path, pin)) = role_release_input {
            params.install_isolated_role_release_v2_file(&path, &pin)?;
            summary["commonRoleReleaseV2"] = serde_json::json!({
                "descriptor": params.palw_common_role_release_v2,
                "inputSha256": pin,
            });
        }
        if let Some((path, pin)) = generation_input {
            params.install_isolated_tb1_generation_file(&path, &pin)?;
            let rules = params.palw_tb1_generation.ok_or("missing installed TB1 rules")?;
            summary["tb1Generation"] = serde_json::json!({"rules": rules, "id": rules.id(), "inputSha256": pin});
            if let Some(config) = params.palw_tb1_direct.as_deref() {
                let seats = config.resolve(&params).map_err(|e| e.to_string())?;
                let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    params.net.to_string().as_bytes(), Some(params.genesis.hash));
                let assignment = config.selected_assignment(&params, network, &seats).map_err(|e| e.to_string())?;
                let role = config.successor_terms(&params).map_err(|e| e.to_string())?;
                let direct = &mut summary["tb1DirectService"];
                direct["generationDescriptor"] = rules.direct_descriptor().to_string().into();
                direct["assignment"] = assignment.to_string().into();
                direct["rolePolicy"] = role.policy_root().to_string().into();
                direct["roleTermsHex"] = faster_hex::hex_string(&borsh::to_vec(&role).map_err(|e|e.to_string())?).into();
            }
            if let Some(fence) = params.palw_first_lead_t12 {
                summary["tb1Generation"]["firstExecV4Daa"] = fence.activation_daa.into();
            }
        }
        if let (Some(legacy), Some((path, pin))) = (bootstrap_predecessor.as_ref(), audit_sources.as_ref()) {
            let manifest = isolated.ok_or("missing pinned bootstrap profile")?;
            let profile = kaspa_consensus_core::palw_gc2::profile::Gc2Profile::adopt(legacy, manifest)
                .map_err(|e| format!("{e:?}"))?;
            let findings = gc2_bootstrap::audit_with_installed_profile(legacy, Some(&params), profile, path, pin, mode == "--paid-devnet-node")?;
            summary["fourDbBootstrapInventory"] = serde_json::to_value(&findings).map_err(|e| e.to_string())?;
        }
        if let Some(capacity) = params.isolated_gc2_profile().and_then(|p| p.capacity()) {
            summary["prospectiveCapacity"] = capacity.view().map_err(|e| e.to_string())?;
        }
        if let Some(config) = params.palw_tb1_direct.as_deref() {
            use kaspa_consensus_core::palw_tb1::direct;
            if config.version == direct::AUTHENTICATED {
                summary["directRegistration"] = serde_json::json!({
                    "version": config.version, "rulesId": config.registration_rules(),
                    "selectedEdges": direct::REGISTRATION_EDGES, "blue": direct::REGISTRATION_BLUE,
                    "daa": direct::REGISTRATION_DAA,
                });
                if let Some(rules) = params.palw_tb1_carriage {
                    if rules.per_edge() { summary["tb1CarriageVersion"] = serde_json::json!(rules.version); }
                    summary["tb1CarriageCapacity"] = kaspa_consensus_core::palw_tb1::carriage_block::budget::profile_bounds(&params)
                        .map_err(|e|e.to_string())?;
                }
                if let (Some(tx), Some(profile)) = (params.palw_tx_profile, params.palw_fast_final600) {
                    use kaspa_consensus_core::{palw_fast_final600 as fast, pow_layer0};
                    summary["directSupply"] = serde_json::json!({
                        "activationDaa": tx.activation_daa, "originMs": profile.origin_ms,
                        "market1": tx.t13_market_1.is_some(), "recovery": tx.recovery,
                        "roundCarriesPosition": !pow_layer0::algo_id_carries_no_chain_position(pow_layer0::POW_ALGO_ID_PALW_ROUND_V1),
                        "closeLeadMs": fast::cycle::CycleLeaseV1::RESIDENT_CLOSE_LEAD_MS,
                        "execEndMs": fast::EXEC_RELEASE_END_MS,
                        "panelStartMs": fast::ORIGINAL_WINDOW_MS[1], "panelEndMs": fast::PANEL_READY_END_MS,
                    });
                    if let Some(r) = params.palw_tb1_carriage {
                        kaspa_consensus_core::palw_tb1::carriage_genesis::check(&params).map_err(|e| e.to_string())?;
                        summary["directSupply"]["carriage"] = serde_json::json!({
                            "version": r.version, "rulesId": r.id(), "genesis": params.genesis.hash,
                            "activationDaa": config.open_daa, "originMs": r.origin_ms, "intervalMs": r.interval_ms,
                            "slotLimit": r.slot_limit, "operators": config.seats.each_ref().map(|seat| seat.operator),
                            "order": r.order, "faults": r.max_faults, "quorum": r.quorum, "skewMs": r.max_skew_ms,
                            "signatureMs": r.signature_ms, "propagationMs": r.propagation_ms,
                            "verificationMs": r.verification_ms, "clockPolicy": "tb1-time-quorum-v1",
                            "parentStallPolicy": "next-certified-slot-v1", "selectionPolicy": "gc2-security-parent-v1",
                        });
                    }
                }
            }
            summary["consensusIdentityId"] = params.consensus_identity_id().to_string().into();
            summary["finalityDepth"] = params.finality_depth().into();
            summary["coinbaseSpendMaturity"] = params.coinbase_spend_maturity().into();
        }
        summary["consensusParamsId"] = params.consensus_params_id().to_string().into();
        summary["consensusScheduleId"] = params.consensus_schedule_id().to_string().into();
        if let Some(fence) = params.palw_deferred_award_fence() {
            let daa = fence.daa_score();
            let post_final = params.palw_post_final_policy_at(daa).ok_or("missing v5 post-Final policy")?;
            let court_clock = params.palw_winner_court_clock.ok_or("missing v5 Court clock")?;
            let marker_calendar = post_final.deferred_award.ok_or("missing v5 award settings")?.marker_calendar(&params, court_clock)?;
            summary["v5Registration"] = serde_json::json!({
                "fromDaa": daa,
                "postFinalPolicy": post_final,
                "courtClock": court_clock,
                "markerPeriod": marker_calendar.0,
                "markerWidthDaa": marker_calendar.1,
                "serviceCapacity": params.palw_winner_service_capacity_at(daa),
            });
        }
        summary["build"] = serde_json::json!({
            "sourceCommit": kaspad_lib::revision::hash_str(),
            "privateIntegrationConfig": cfg!(feature = "private-integration-config"),
            "privateIntegrationClock": cfg!(feature = "private-integration-clock"),
        });
        if !pinned_network && mode != "--paid-devnet-node" && let Some((path,pin))=audit_sources.as_ref() {
            kaspad_lib::gc2_bootstrap::export_after_audit(&params,path,pin)?;
        }
        if mode == "--paid-devnet-node" {
            if prefix {
                let end = kaspad_lib::private_integration::initial_prefix::require_audited_prefix(&params)?;
                eprintln!("isolated P2 archive accepts ordinary blocks only below DAA {end}");
            } else {
                params.check_isolated_exec_annex_binding()?;
            }
            let realtime = options.iter().position(|arg| arg == "--paid-exec-realtime");
            if let Some(i) = realtime {
                options[i] = "--palw-exec-realtime".into();
                let tx = params.palw_tx_profile.ok_or("realtime EXEC requires a paid TX profile")?;
                if !params.is_paid_devnet() || !params.isolated_gc2_profile_at(tx.activation_daa)
                    .is_some_and(|profile| profile.exec_annex_at(tx.activation_daa))
                {
                    return Err("realtime EXEC requires the isolated GC2 annex at TX activation".into());
                }
            }
            let argv = std::iter::once(program.clone()).chain(options.iter().cloned());
            let mut args = Args::parse(argv).map_err(|e| e.to_string())?;
            if !args.devnet || args.testnet || args.simnet { return Err("paid Devnet requires --devnet".into()); }
            if !args.archival && params.isolated_gc2_profile().is_some() {
                kaspa_consensus::model::stores::gc2_bootstrap::require_pruned_start_v1(&params)
                    .map_err(|e| format!("GC2 pruned sync held: {e}"))?;
            }
            if let Some(profile) = params.isolated_gc2_profile().filter(|p| p.minimal_activation().is_some()) {
                let archival = args.archival && options.iter().any(|option| option == "--archival");
                let replay = !args.archival && args.node_profile.is_sync_only()
                    && kaspa_consensus::model::stores::gc2_bootstrap::has_audited_predecessor_v1(profile);
                if !archival && !replay {
                    return Err("MinimalGC2 requires --archival or a pruned sync-only profile with its four-DB predecessor audit".into());
                }
            }
            args.paid_devnet_manifest_selected = true;
            #[cfg(unix)]
            {
                args.private_p2_receiver = receiver_input;
            }
            if args.palw_exec_realtime && params.isolated_gc2_profile().is_some() {
                let tx = params.palw_tx_profile.ok_or("realtime EXEC requires a paid TX profile for GC2")?;
                if !params.isolated_gc2_profile_at(tx.activation_daa).is_some_and(|p| p.exec_annex_at(tx.activation_daa)) {
                    return Err("GC2 realtime EXEC requires an active annex".into());
                }
            }
            if args.palw_exec_realtime && (args.palw_producer_key.is_none() || args.palw_producer_bond.is_none()) {
                return Err("realtime EXEC requires a producer key and bond".into());
            }
            let replay = prefix_history.map(|(path, pin)| {
                kaspad_lib::private_integration::initial_prefix::history::Replay::load(&params, &path, &pin)
            }).transpose()?;
            let mut config = Config::new(params);
            config.perf.adjust_to_consensus_params(&config.params);
            #[cfg(not(feature = "private-integration-clock"))]
            if std::env::var_os("MISAKA_PAID_DEVNET_CLOCK").is_some() {
                return Err("paid Devnet clock requires the private-integration-clock feature".into());
            }
            #[cfg(feature = "private-integration-clock")]
            let _clock = std::env::var_os("MISAKA_PAID_DEVNET_CLOCK").map(|path| {
                let origin = std::env::var("MISAKA_PAID_DEVNET_CLOCK_FROM_MS").map_err(|_| "missing paid Devnet clock origin")?
                    .parse::<u64>().map_err(|_| "invalid paid Devnet clock origin")?;
                kaspad_lib::private_integration::PrivateHistoricalClockV1::start_paid_devnet(&args, &config, Path::new(&path), origin)
            }).transpose()?;
            let runtime = Runtime::from_args(&args);
            if let Some(history) = replay {
                return history.run(&runtime, &args, private_fd_budget(&args)?, config, prefix_follow);
            }
            let (core, rpc) = create_private_integration_core_with_runtime(&runtime, &args, private_fd_budget(&args)?, config)?;
            Arc::new(kaspa_core::signals::Signals::new(&core)).init();
            drop(rpc);
            core.run();
        } else {
            if let [flag, preimages] = options.as_slice() {
                match (network.as_str(), flag.as_str()) {
                    ("devnet-1", "--tb1-edge-preview") => summary["tb1EdgePreview"] = edge_preview::preview(&params, preimages)?,
                    ("devnet-1", "--tb1-first-listing") => {
                        let listing = if let Some(first) = summary["genesisModels"].get(0) {
                            serde_json::json!({"model": first["model"], "artifact": first["artifact"]})
                        } else { summary["deferredListing"].clone() };
                        let (opening, window) = first_listing::preview(&params, &listing, preimages)?;
                        summary["firstListing"] = opening;
                        if let Some(window) = window {
                            summary["firstListingWindow"] = window;
                        }
                    }
                    _ => return Err("invalid isolated TB1 inspection".into()),
                }
            } else if !options.is_empty() { return Err("unexpected options on genesis inspection".into()); }
            println!("{summary}");
        }
        return Ok(());
    }
    let mut flags = split(raw)?;
    if flags.help {
        println!("{USAGE}");
        #[cfg(feature = "private-integration-clock")]
        println!("Isolated heartbeat restriction: mergeCoinbaseOnlySink + otherParent + daa");
        return Ok(());
    }
    let profile = flags.values.remove("--private-probe-profile").ok_or("explicit private profile required")?;
    let salt = PalwDrillSaltV1::from_hex(&flags.values.remove("--private-probe-salt").ok_or("explicit private salt required")?)
        .map_err(|e| e.to_string())?;
    let bonds = flags
        .values
        .remove("--private-probe-bonds")
        .map(|n| n.parse::<u32>().map_err(|_| "private bond size must be u32".to_owned()))
        .transpose()?;
    let retirement_daa = flags
        .values
        .remove("--private-probe-retirement-daa")
        .map(|n| n.parse::<u64>().map_err(|_| "private retirement DAA must be u64".to_owned()))
        .transpose()?;
    let enrollment = flags.values.remove("--private-probe-enroll-tb1-holder");
    let extra_holder = flags.values.remove("--private-probe-extra-tb1-holder");
    if extra_holder.is_some() && !matches!(profile.as_str(), "fow1-paid-qf1-v1" | "fow1-paid-qf1-fast-v1") {
        return Err("the second holder requires the isolated paid rehearsal".into());
    }
    let tb1_dir = flags.values.remove("--private-probe-tb1-dir");
    let tb1_profile = matches!(profile.as_str(), "tb1-v1" | "tb1-native-v1" | "tb1-short-v1" | "fow1-public-final-v1" | "fow1-paid-qf1-v1" | "fow1-paid-qf1-fast-v1");
    if tb1_profile != tb1_dir.is_some() || (tb1_profile && retirement_daa.is_some()) {
        return Err("TB1 profiles require their bootstrap directory and fixed retirement schedule".into());
    }
    let g14_at = flags
        .values
        .remove("--private-probe-g14-at")
        .map(|n| n.parse::<u64>().map_err(|_| "the G14 drill height must be u64".to_owned()))
        .transpose()?;
    let g14_set = match flags.values.remove("--private-probe-g14-set").as_deref() {
        None | Some("full") => kaspad_lib::private_integration::g14_drill_factory::PrivateG14DrillSetV1::Full,
        Some("route-required-only") => kaspad_lib::private_integration::g14_drill_factory::PrivateG14DrillSetV1::RouteRequiredOnly,
        Some("kernel-slice") => kaspad_lib::private_integration::g14_drill_factory::PrivateG14DrillSetV1::KernelSlice,
        Some(other) => return Err(format!("unknown G14 drill set {other} (full | route-required-only | kernel-slice)")),
    };
    let panel_seats = flags
        .values
        .remove("--private-probe-panel-seats")
        .map(|n| n.parse::<u16>().map_err(|_| "the G14 drill Panel size must be u16".to_owned()))
        .transpose()?;
    if profile == "g14-v1" && g14_at.is_none() {
        return Err("the g14-v1 profile requires --private-probe-g14-at (0: genesis mode)".into());
    }
    if profile != "g14-v1" && (g14_at.is_some() || panel_seats.is_some()) {
        return Err("--private-probe-g14-at / --private-probe-panel-seats belong to the g14-v1 profile".into());
    }
    let bootstrap = flags.values.remove("--private-probe-export-bootstrap");
    let clock_file = flags.values.remove("--private-probe-clock-file");
    let paid_request = flags.values.remove("--private-probe-paid-request");
    let paid_output = flags.values.remove("--private-probe-export-paid-work");
    let generate = flags.values.remove("--private-probe-generate-paid-request");
    let request_rpc = flags.values.remove("--private-probe-request-rpc");
    let request_block = flags.values.remove("--private-probe-request-block");
    let request_spec = flags.values.remove("--private-probe-request-spec");
    let request_inputs = flags.values.remove("--private-probe-request-inputs");
    let request_parts = [request_rpc.is_some(), request_block.is_some(), request_spec.is_some(), request_inputs.is_some()];
    if (generate.is_some() && !request_parts.iter().all(|v| *v)) || (generate.is_none() && request_parts.iter().any(|v| *v)) {
        return Err("request generation requires its RPC, pinned block, spec, inputs and fresh output together".into());
    }
    let source_profile = matches!(profile.as_str(), "source-v1" | "source-paid-v1");
    let protected_policy_file = flags.values.remove("--private-probe-protected-policy");
    if (profile == "protected-v3") != protected_policy_file.is_some() {
        return Err("protected-v3 requires its explicit policy file and other profiles cannot use it".into());
    }
    let protected_policy = protected_policy_file.map(|file| PrivateProtectedClaimProfileV3::read(Path::new(&file))).transpose()?;
    let paid_v4_profile = matches!(profile.as_str(), "paid-v4" | "source-paid-v1");
    let source_policy = flags.values.remove("--private-probe-source-policy");
    if source_profile != source_policy.is_some() {
        return Err("source-v1/source-paid-v1 require their explicit policy file and other profiles cannot use it".into());
    }
    let source_economics_policy = flags.values.remove("--private-probe-source-verifier-economics-policy");
    if source_economics_policy.is_some() && !source_profile {
        return Err("source verifier economics requires an explicit private source profile".into());
    }
    let paid_bootstrap_source_policy = flags.values.remove("--private-probe-paid-bootstrap-source-policy");
    if paid_bootstrap_source_policy.is_some() && profile != "source-paid-v1" {
        return Err("V6 downstream source policy requires explicit source-paid-v1 profile".into());
    }
    let source_checker_file = flags.values.remove("--private-probe-source-check");
    if source_checker_file.is_some() && (!source_profile || flags.print || bootstrap.is_some() || paid_output.is_some()) {
        return Err("source checker requires explicit source-v1/source-paid-v1 node mode".into());
    }
    let source_checker = source_checker_file.map(|file| PrivateSourceBootstrapCheckerSpecV1::read(Path::new(&file))).transpose()?;
    let source_producer = flags
        .values
        .remove("--private-probe-source-open")
        .map(|file| {
            if !source_profile || flags.print || bootstrap.is_some() || paid_output.is_some() {
                return Err("source opening requires explicit source-v1/source-paid-v1 node mode".into());
            }
            PrivateSourceBootstrapProducerSpecV1::read(Path::new(&file))
        })
        .transpose()?;
    let generation_export = flags
        .values
        .remove("--private-probe-paid-generation-export")
        .map(|file| {
            if !paid_v4_profile || flags.print || bootstrap.is_some() || paid_output.is_some() {
                return Err("readonly generation export requires paid-v4/source-paid-v1 node mode".into());
            }
            PrivatePaidMaterialGenerationExportSpecV5::read(Path::new(&file))
        })
        .transpose()?;
    let observations = match flags.values.remove("--private-probe-paid-observe-claims") {
        Some(raw) => {
            if !paid_v4_profile || flags.print || bootstrap.is_some() || paid_output.is_some() {
                return Err("paid observation claims require explicit paid-v4 node mode".into());
            }
            PrivatePaidObservationClaimsV5::parse(&raw)?
        }
        None => PrivatePaidObservationClaimsV5::empty(),
    };
    let native = PrivateNativeCustodySpecV3::parse(
        flags.values.remove("--private-probe-native-provider-keys").as_deref(),
        flags.values.remove("--private-probe-native-provider-listen").as_deref(),
        flags.values.remove("--private-probe-native-exchange").as_deref(),
        flags.values.remove("--private-probe-native-network").as_deref(),
    )?;
    let ack_fees = PrivateRecoveryAckFeeSpecV4::parse(
        flags.values.remove("--private-probe-recovery-ack-key").as_deref(),
        flags.values.remove("--private-probe-recovery-ack-funding").as_deref(),
        flags.values.remove("--private-probe-recovery-ack-fee-cap").as_deref(),
    )?;
    let recovery_providers = flags
        .values
        .remove("--private-probe-native-recovery-providers")
        .map(|raw| kaspad_lib::private_integration::parse_private_recovery_provider_roster_v4(&raw))
        .transpose()?
        .unwrap_or_default();
    let kernel_work_file = flags.values.remove("--private-probe-kernel-paid-work");
    if kernel_work_file.is_some()
        && (!paid_v4_profile || native.is_none() || flags.print || bootstrap.is_some() || paid_output.is_some())
    {
        return Err("kernel paid-work options require an explicit paid-v4 custody producer node".into());
    }
    let kernel_work = kernel_work_file
        .map(|file| {
            let path = Path::new(&file);
            if !path.is_absolute() {
                return Err("kernel paid-work specification path must be absolute".into());
            }
            PrivateKernelPaidWorkSpecV4::read(path)
        })
        .transpose()?;
    let kernel_checker_file = flags.values.remove("--private-probe-kernel-paid-check");
    let kernel_replace_file = flags.values.remove("--private-probe-kernel-replace");
    if kernel_replace_file.is_some()
        && (!paid_v4_profile || native.is_none() || flags.print || bootstrap.is_some() || paid_output.is_some())
    {
        return Err("kernel replacement options require an explicit paid-v4 custody sponsor node".into());
    }
    let kernel_replace = kernel_replace_file
        .map(|file| {
            let path = Path::new(&file);
            if !path.is_absolute() {
                return Err("kernel replacement specification path must be absolute".into());
            }
            PrivateKernelPaidReplaceSpecV4::read(path)
        })
        .transpose()?;
    if kernel_checker_file.is_some() && (!paid_v4_profile || flags.print || bootstrap.is_some() || paid_output.is_some()) {
        return Err("kernel checker options require explicit paid-v4 node mode".into());
    }
    let kernel_checker = kernel_checker_file
        .map(|file| {
            let path = Path::new(&file);
            if !path.is_absolute() {
                return Err("kernel checker specification path must be absolute".into());
            }
            PrivateKernelPaidCheckSpecV4::read(path)
        })
        .transpose()?;
    let kernel_replacement_file = flags.values.remove("--private-probe-kernel-material-replacement");
    if kernel_replacement_file.is_some()
        && (!paid_v4_profile || native.is_none() || flags.print || bootstrap.is_some() || paid_output.is_some())
    {
        return Err("kernel material replacement requires an explicit paid-v4 custody producer node".into());
    }
    let kernel_replacement = kernel_replacement_file
        .map(|file| {
            let path = Path::new(&file);
            if !path.is_absolute() {
                return Err("kernel material replacement specification path must be absolute".into());
            }
            PrivateKernelMaterialReplacementSpecV4::read(path)
        })
        .transpose()?;
    let generation_v5 = flags.values.remove("--private-probe-kernel-paid-material-generation-v5");
    let generation_v7 = flags.values.remove("--private-probe-kernel-paid-material-generation-v7");
    if generation_v5.is_some() && generation_v7.is_some() {
        return Err("one immutable continuation slot permits only one explicit V5 or V7 namespace".into());
    }
    let kernel_generation = if let Some(file) = generation_v7 {
        if profile != "source-paid-v1"
            || paid_bootstrap_source_policy.is_none()
            || flags.print
            || bootstrap.is_some()
            || paid_output.is_some()
        {
            return Err("V7 continuation requires source-paid-v1 node mode and its explicit V6 source policy".into());
        }
        PrivateKernelPaidMaterialGenerationSpecV5::read_v7(Path::new(&file)).map(Some)?
    } else if let Some(file) = generation_v5 {
        if !paid_v4_profile || flags.print || bootstrap.is_some() || paid_output.is_some() {
            return Err("V5 continuation requires paid-v4 node mode".into());
        }
        PrivateKernelPaidMaterialGenerationSpecV5::read(Path::new(&file)).map(Some)?
    } else {
        None
    };
    if kernel_replace.is_some() && kernel_replacement.is_some() {
        return Err("one root uses either the sponsor replacement or the producer replacement sender".into());
    }
    if kernel_generation.is_some() && (kernel_work.is_some() || kernel_replacement.is_some() || kernel_replace.is_some()) {
        return Err("V5 continuation cannot run with the original paid producer/replacement worker".into());
    }
    if !recovery_providers.is_empty()
        && (!paid_v4_profile || native.is_none() || flags.print || bootstrap.is_some() || paid_output.is_some())
    {
        return Err("recovery provider roster requires paid-v4 custody node mode".into());
    }
    if ack_fees.is_some() && (!paid_v4_profile || native.is_none() || flags.print || bootstrap.is_some() || paid_output.is_some()) {
        return Err("recovery ACK fee options require paid-v4 hosted provider node mode".into());
    }
    if native.is_some()
        && (!matches!(profile.as_str(), "paid-v3" | "paid-v4" | "source-paid-v1")
            || flags.print
            || bootstrap.is_some()
            || paid_output.is_some())
    {
        return Err("the PAV3 native custody options require paid-v3 or paid-v4 node mode".into());
    }
    if enrollment.is_some()
        && (!tb1_profile || flags.print || bootstrap.is_some() || paid_output.is_some() || generate.is_some())
    {
        return Err("TB1 enrollment requires exclusive offline TB1 profile mode".into());
    }
    if !flags.values.is_empty() {
        return Err("unconsumed private option".into());
    }
    if clock_file.is_some()
        && (!cfg!(feature = "private-integration-clock")
            || (profile != "protected-v3" && !tb1_profile)
            || enrollment.is_some()
            || flags.print
            || bootstrap.is_some()
            || paid_output.is_some()
            || generate.is_some())
    {
        return Err("historical clock requires the explicit private-integration-clock feature and protected-v3 or a TB1 node mode".into());
    }
    if usize::from(flags.print) + usize::from(bootstrap.is_some()) + usize::from(paid_output.is_some()) > 1
        || paid_request.is_some() != paid_output.is_some()
    {
        return Err("private manifest/bootstrap/paid-export modes are exclusive; paid export needs its request".into());
    }
    let mut args = match Args::parse(flags.ordinary) {
        Ok(args) => args,
        Err(e) if matches!(e.kind(), clap::error::ErrorKind::DisplayVersion | clap::error::ErrorKind::DisplayHelp) => e.exit(),
        Err(e) => return Err(e.to_string()),
    };
    if extra_holder.is_some() && args.palw_tb1_holder_dir.is_none() {
        return Err("co-located holder requires its own primary holder directory".into());
    }
    args.private_extra_tb1_holder_dir = extra_holder;
    if args.network() != palw_drill_network_v1() || args.palw_drill_genesis_salt.is_some() || args.override_params_file.is_some() {
        return Err("private entry requires testnet-12 and refuses ordinary genesis/parameter overrides".into());
    }
    let population = match (profile.as_str(), bonds) {
        ("population-v1", Some(n)) => Some(PrivatePopulationV1::new(n)?),
        ("population-v1", None) => return Err("population-v1 requires an explicit funded size".into()),
        (_, Some(_)) => return Err("only population-v1 accepts a registry size".into()),
        _ => None,
    };
    let params = match profile.as_str() {
        "fow1-paid-qf1-fast-v1" => kaspad_lib::private_integration::private_paid_qf1_fast_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "fow1-paid-qf1-v1" => kaspad_lib::private_integration::private_paid_qf1_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "fow1-public-final-v1" => kaspad_lib::private_integration::private_fow1_public_final_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "tb1-short-v1" => kaspad_lib::private_integration::private_tb1_short_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "tb1-native-v1" => kaspad_lib::private_integration::private_tb1_native_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "tb1-v1" => kaspad_lib::private_integration::private_tb1_params(&salt, Path::new(tb1_dir.as_ref().unwrap()))?,
        "protected-v3" => protected_policy.as_ref().ok_or("protected policy absent")?.params_v3(&salt)?,
        "source-v1" => private_source_bootstrap_params_v1(&salt, Path::new(source_policy.as_ref().ok_or("source policy absent")?))?,
        "source-paid-v1" => private_source_bootstrap_paid_params_with_consumer_v6(
            &salt,
            Path::new(source_policy.as_ref().ok_or("source policy absent")?),
            paid_bootstrap_source_policy.as_deref().map(Path::new),
        )?,
        "complete-v1" => private_complete_check_params_v1(&salt)?,
        "paid-v3" => private_paid_claim_params_v3(&salt)?,
        "paid-v4" => private_paid_claim_params_v4(&salt)?,
        "native-v1" => private_native_settlement_params_v1(palw_chain_params_v1(palw_drill_network_v1(), Some(&salt))?)?,
        "population-v1" => {
            private_native_settlement_params_v1(derive_private_population_v1(&salt, population.expect("size checked"))?.params)?
        }
        "g14-v1" => private_g14_drill_params_v1(&salt, g14_at.expect("height checked"), g14_set, panel_seats.unwrap_or(3))?,
        _ => return Err("unallocated private profile".into()),
    };
    let params = match source_economics_policy {
        Some(path) => private_source_verifier_economics_params_v2(params, &salt, Path::new(&path))?,
        None => params,
    };
    // RFC-0012 §4.4: only the retirement height moves; the DAA-1 profile is unchanged when the option is absent.
    let params = match retirement_daa {
        Some(daa) => private_late_retirement_params_v1(params, daa)?,
        None => params,
    };
    if params.skip_proof_of_work {
        return Err("private fixture must retain real PoW".into());
    }
    let mut config = Config::new(params);
    config.palw_drill_genesis_salt = Some(salt);
    config.private_population = population;
    if let Some(output) = generate {
        if profile != "paid-v4"
            || flags.print
            || bootstrap.is_some()
            || paid_output.is_some()
            || native.is_some()
            || kernel_work.is_some()
            || kernel_checker.is_some()
            || kernel_replace.is_some()
            || kernel_replacement.is_some()
            || kernel_generation.is_some()
            || generation_export.is_some()
            || source_checker.is_some()
            || source_producer.is_some()
            || !observations.is_empty()
            || ack_fees.is_some()
            || !recovery_providers.is_empty()
        {
            return Err("request generation is an exclusive paid-v4 tooling mode".into());
        }
        let report = generate_private_paid_request_v4(
            &config,
            request_rpc.as_deref().unwrap(),
            request_block.as_deref().unwrap(),
            Path::new(request_spec.as_deref().unwrap()),
            Path::new(request_inputs.as_deref().unwrap()),
            Path::new(&output),
        )?;
        println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if let Some(root) = enrollment {
        return kaspad_lib::private_integration::enroll_private_tb1_holder(&config.params, Path::new(&root))
            .map_err(|e| e.to_string());
    }
    if flags.print {
        println!("{}", serde_json::to_string_pretty(&private_probe_manifest(&config)).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if let Some(output) = bootstrap {
        let exported = match profile.as_str() {
            "complete-v1" => export_private_complete_bootstrap_v1(&config, Path::new(&output))?,
            "paid-v3" => export_private_paid_bootstrap_v3(&config, Path::new(&output))?,
            "paid-v4" => export_private_paid_bootstrap_v4(&config, Path::new(&output))?,
            "source-paid-v1" => export_private_source_paid_bootstrap_v1(&config, Path::new(&output))?,
            "protected-v3" => export_private_protected_bootstrap_v3(&config, Path::new(&output))?,
            _ => return Err("bootstrap export requires complete-v1, paid-v3, paid-v4, source-paid-v1 or protected-v3".into()),
        };
        println!("{}", serde_json::to_string_pretty(&exported).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if let (Some(request), Some(output)) = (paid_request, paid_output) {
        println!(
            "{}",
            serde_json::to_string_pretty(&export_private_paid_program_work_v3(&config, Path::new(&request), Path::new(&output))?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    // Ownership must be pinned before the logger can make a nonempty directory.
    prepare_private_integration_probe(&args, &config)?;
    #[cfg(feature = "private-integration-clock")]
    let _historical_clock = clock_file
        .as_deref()
        .map(|path| kaspad_lib::private_integration::PrivateHistoricalClockV1::start(&args, &config, Path::new(path)))
        .transpose()?;
    let budget = private_fd_budget(&args)?;
    let runtime = Runtime::from_args(&args);
    let (core, rpc) = if profile == "source-v1" {
        create_private_integration_core_with_source_workers_v1(&runtime, &args, budget, config, source_checker, source_producer)?
    } else if profile == "source-paid-v1"
        || generation_export.is_some()
        || kernel_replace.is_some()
        || kernel_work.is_some()
        || kernel_checker.is_some()
        || kernel_replacement.is_some()
        || kernel_generation.is_some()
        || !observations.is_empty()
    {
        create_private_integration_core_with_campaign_workers_v1(
            &runtime,
            &args,
            budget,
            config,
            native,
            ack_fees,
            recovery_providers,
            kernel_work,
            kernel_checker,
            kernel_replacement,
            kernel_generation,
            observations,
            AdditionalCampaignWorkersV1 { source_checker, source_producer, generation_export, kernel_paid_replace: kernel_replace },
        )?
    } else {
        match native {
            Some(native) if profile == "paid-v4" => create_private_integration_core_with_native_custody_v4(
                &runtime,
                &args,
                budget,
                config,
                native,
                ack_fees,
                recovery_providers,
            )?,
            Some(native) => create_private_integration_core_with_native_custody_v3(&runtime, &args, budget, config, native)?,
            None => create_private_integration_core_with_runtime(&runtime, &args, budget, config)?,
        }
    };
    Arc::new(kaspa_core::signals::Signals::new(&core)).init();
    // Rpc service does not outlive shutdown's Core reference accounting.
    drop(rpc);
    core.run();
    Ok(())
}
fn main() {
    kaspa_alloc::init_allocator_with_default_settings();
    if let Err(why) = run(std::env::args().collect()) {
        eprintln!("private RFC12 node: {why}");
        std::process::exit(1);
    }
}
