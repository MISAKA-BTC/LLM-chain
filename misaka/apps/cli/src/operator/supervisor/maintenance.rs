//! RFC-0006. A planned stop is checked by both the requesting CLI and the
//! supervisor that owns the child. A view is never a reusable stop permit.
use super::{Child, CliError, Cmd, Duration, Plan, Profile, Snapshot, State, owed_known, spawn_inner, stop_child_checked};
use kaspa_rpc_core::{GetPalwClaimsResponse, GetPalwFenceScheduleRequest, GetPalwFenceScheduleResponse, api::rpc::RpcApi};

const VIEW: &str = "tb1-maintenance-v1";
pub(super) const ID_ENV: &str = "MISAKA_TB1_MAINTENANCE_ID";
const UNAVAILABLE: &str = "no current, synchronized local maintenance view";
const MISMATCH: &str = "maintenance view does not match the selected node";
const TIMEOUT: Duration = Duration::from_secs(5);

fn holder(args: &[String]) -> bool {
    args.iter().any(|arg| {
        matches!(
            arg.split('=').next(),
            Some(
                "--palw-tb1-custody-dir"
                    | "--palw-tb1-holder-dir"
                    | "--palw-tb1-standby"
                    | "--palw-tb1-duty-transfer"
                    | "--private-probe-extra-tb1-holder"
            )
        )
    })
}

fn indirect(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--configfile" || arg.starts_with("--configfile=") || arg.starts_with("-C"))
}

// Keep the ID out of the reusable Cmd, service lines, process arguments,
// helper environments and diagnostics. A restart creates a new binding.
#[cfg(unix)]
pub(super) fn spawn_node(cmd: &Cmd, dir: &std::path::Path, state: &mut State) -> Result<Child, String> {
    let id = if holder(&cmd.args) || indirect(&cmd.args) || std::env::var_os("KASPAD_CONFIGFILE").is_some() {
        let bytes = misaka_cli::paid_hex64::randomness().map_err(|e| format!("maintenance ID: {e}"))?;
        Some(faster_hex::hex_string(&bytes))
    } else {
        None
    };
    let child = spawn_inner(cmd, dir, id.as_deref())?;
    state.maintenance_id = id;
    state.kaspad_pid = Some(child.child.id());
    Ok(child)
}

#[cfg(not(unix))]
pub(super) fn spawn_node(_cmd: &Cmd, _dir: &std::path::Path, _state: &mut State) -> Result<Child, String> {
    Err("the mining supervisor requires Unix".into())
}

fn canonical(text: &str, width: usize) -> bool {
    text.len() == width && text.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && text.bytes().any(|c| c != b'0')
}

fn loopback(url: &str) -> bool {
    url.strip_prefix("ws://")
        .or_else(|| url.strip_prefix("wss://"))
        .and_then(|s| s.trim_end_matches('/').parse::<std::net::SocketAddr>().ok())
        .is_some_and(|s| s.ip().is_loopback())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    kind: String,
    version: u8,
    genesis: String,
    network: String,
    selected_tip: String,
    selected_daa: String,
    virtual_generation: String,
    import_epoch: String,
    protected_holder: bool,
    can_stop: bool,
    reason: String,
    read_only: bool,
    pid: u32,
}

struct Pin<'a> {
    pid: u32,
    network: &'a str,
    genesis: &'a str,
    tip: &'a str,
    daa: u64,
    explicit: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Publication {
    protected: bool,
    generation: u64,
    epoch: u64,
}

fn counter(value: &str) -> Result<u64, &'static str> {
    value.parse::<u64>().ok().filter(|n| n.to_string() == value).ok_or(MISMATCH)
}

fn validate(reply: &GetPalwFenceScheduleResponse, pin: &Pin<'_>) -> Result<Publication, &'static str> {
    if !reply.available || !reply.found {
        return Err(UNAVAILABLE);
    }
    let v: View = serde_json::from_str(&reply.view_json).map_err(|_| MISMATCH)?;
    if v.kind != VIEW
        || v.version != 1
        || !v.read_only
        || v.pid != pin.pid
        || v.network != pin.network
        || !canonical(&v.genesis, 128)
        || v.genesis != pin.genesis
        || v.selected_tip != pin.tip
        || reply.now_daa != pin.daa
        || v.selected_daa != pin.daa.to_string()
        || (pin.explicit && !v.protected_holder)
    {
        return Err(MISMATCH);
    }
    if !v.can_stop || v.reason != "quiet" {
        return Err("protected exchange or outstanding duty; retry after the exchange");
    }
    Ok(Publication { protected: v.protected_holder, generation: counter(&v.virtual_generation)?, epoch: counter(&v.import_epoch)? })
}

// Snapshot::gather is a display read. Its last 200 rows include terminal
// claims and it can fall back to the local log. Ask separately whether any
// live executor claim exists for the actual child, across both lanes.
fn pending_claims(reply: &GetPalwClaimsResponse, bond: &str, daa: u64) -> Result<bool, &'static str> {
    if !reply.available
        || reply.tip_daa != daa
        || reply.bond != bond
        || reply.role != "executor"
        || (reply.truncated && reply.claims.is_empty())
    {
        return Err("unconfirmed live executor claims");
    }
    Ok(!reply.claims.is_empty())
}

pub(super) struct Check {
    pub(super) guarded: bool,
    pub(super) pending: bool,
}

/// Inspect the managed process before requesting a stop. Plain nodes retain their
/// existing behavior, including when paired with pre-maintenance binaries.
pub(super) async fn check(snap: &Snapshot, state: Option<&State>) -> Result<Check, &'static str> {
    let p = &snap.profile;
    let extras = p.config.as_ref().map(|c| c.advanced.extra_kaspad_args.as_slice()).unwrap_or_default();
    let args = p.kaspad.as_ref().map(|(proc, _)| proc.args.as_slice()).unwrap_or_default();
    let explicit = holder(args) || holder(extras);
    let id = state.and_then(|s| s.maintenance_id.as_deref());
    if !p.ambiguous_kaspads.is_empty()
        || state.is_some_and(|s| p.kaspad.as_ref().is_none_or(|(proc, _)| Some(proc.pid) != s.kaspad_pid))
    {
        return Err(MISMATCH);
    }
    if id.is_none() && !explicit && !indirect(args) && !indirect(extras) {
        return Ok(Check { guarded: false, pending: false });
    }
    let id = id.filter(|s| canonical(s, 64)).ok_or("no matching supervisor maintenance ID")?;
    let state = state.ok_or(MISMATCH)?;
    let (proc, actual) = p.kaspad.as_ref().ok_or(MISMATCH)?;
    let node = snap.node.as_ref().map_err(|_| UNAVAILABLE)?;
    if proc.pid == 0
        || !matches!(state.phase.as_str(), "mining" | "draining")
        || !loopback(&node.url)
        || !node.server.is_synced
        || node.server.network_id.to_string() != p.network
    {
        return Err(MISMATCH);
    }
    let genesis = &node.node_status.as_ref().ok_or(UNAVAILABLE)?.genesis_hash;
    let client = node.client();
    tokio::time::timeout(TIMEOUT, async {
        let session = client.read_session();
        if client.get_palw_node_status().await.map_err(|_| UNAVAILABLE)?.genesis_hash != *genesis {
            return Err(MISMATCH);
        }
        let tip = client.get_sink().await.map_err(|_| UNAVAILABLE)?.sink;
        let header = client.get_block(tip, false).await.map_err(|_| UNAVAILABLE)?.header;
        let tip_hex = tip.to_string();
        if header.hash != tip || !canonical(&tip_hex, 128) {
            return Err(MISMATCH);
        }
        let pin = Pin { pid: proc.pid, network: &p.network, genesis, tip: &tip_hex, daa: header.daa_score, explicit };
        let request = || GetPalwFenceScheduleRequest { view: VIEW.into(), key: format!("{tip_hex}/{id}") };
        let reply = client.get_palw_fence_schedule(request()).await.map_err(|_| UNAVAILABLE)?;
        let publication = validate(&reply, &pin)?;
        let mut pending = false;
        if publication.protected {
            let bond = actual.bond.as_ref().filter(|b| Some(*b) == p.bond.as_ref()).ok_or("producer bond changed or missing")?;
            let live = client.get_palw_claims(bond.clone(), "executor".into(), false, 1).await.map_err(|_| UNAVAILABLE)?;
            pending = pending_claims(&live, bond, header.daa_score)?;
            let last = client.get_palw_fence_schedule(request()).await.map_err(|_| UNAVAILABLE)?;
            if publication != validate(&last, &pin)? {
                return Err("claim and duty observations changed");
            }
        }
        if !client.get_sync_status().await.map_err(|_| UNAVAILABLE)?
            || client.get_sink().await.map_err(|_| UNAVAILABLE)?.sink != tip
            || !client.same_read_session(&session)
        {
            return Err(UNAVAILABLE);
        }
        Ok(Check { guarded: true, pending })
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[cfg(unix)]
async fn recheck(
    plan: &Plan,
    state: &State,
    child: &mut Child,
    reprofile: &dyn Fn() -> Result<Profile, CliError>,
    draining: bool,
) -> Result<(), &'static str> {
    let profile = reprofile().map_err(|_| UNAVAILABLE)?;
    if profile.network != plan.network || state.kaspad_pid != Some(child.child.id()) {
        return Err(MISMATCH);
    }
    let snap =
        tokio::time::timeout(Duration::from_secs(20), Snapshot::gather(profile, TIMEOUT, true)).await.map_err(|_| UNAVAILABLE)?;
    if owed_known(&snap).is_none_or(|owed| !draining && !owed.is_empty()) {
        return Err("claims outstanding or unreadable");
    }
    let check = check(&snap, Some(state)).await?;
    if check.pending && !draining {
        return Err("executor claims still in flight");
    }
    if !check.guarded || !matches!(child.child.try_wait(), Ok(None)) {
        return Err(MISMATCH);
    }
    Ok(())
}

#[cfg(unix)]
pub(super) async fn prepare(
    plan: &Plan,
    state: &mut State,
    child: &mut Child,
    helpers: &mut Vec<Child>,
    reprofile: &dyn Fn() -> Result<Profile, CliError>,
    draining: bool,
) -> bool {
    if state.maintenance_id.is_none() {
        return true;
    }
    let mut checked = recheck(plan, state, child, reprofile, draining).await;
    if checked.is_ok() && !helpers.is_empty() {
        // A rail finishing an in-flight submission may take a minute. Do
        // not carry permission across that wait, even on an unchanged tip.
        helpers.sort_by_key(|h| h.cmd.name != "rail");
        for h in helpers.iter_mut() {
            if stop_child_checked(h, Duration::from_secs(60)).await.is_err() {
                checked = Err("helper exit unconfirmed");
                break;
            }
            match h.cmd.name {
                "rail" => state.rail_pid = None,
                "gateway" => state.gateway_pid = None,
                _ => {}
            }
        }
        if checked.is_ok() {
            checked = recheck(plan, state, child, reprofile, draining).await;
        }
        if checked.is_ok() {
            helpers.clear();
        } else {
            // Return the stopped helpers to the ordinary restart loop.
            helpers.reverse();
        }
    }
    if let Err(why) = checked {
        state.message = format!("TB1 maintenance hold: {why}");
        state.maintenance_holds = state.maintenance_holds.saturating_add(1);
        state.write(&plan.run_dir);
        eprintln!("{}", state.message);
        return false;
    }
    true
}

pub(super) fn same_owner(old: Option<&State>, new: Option<&State>) -> bool {
    let (Some(a), Some(b)) = (old, new) else {
        return false;
    };
    a.supervisor_pid > 1
        && a.supervisor_pid == b.supervisor_pid
        && a.kaspad_pid.is_some()
        && a.kaspad_pid == b.kaspad_pid
        && a.maintenance_id.is_some()
        && a.maintenance_id == b.maintenance_id
        && a.maintenance_holds == b.maintenance_holds
        && a.phase == b.phase
}

// A supervisor may replace a crashed child while the CLI waits. Even
// "stopped" is insufficient unless the terminal record names the same run.
pub(super) fn same_run(request: &State, observed: &State) -> bool {
    request.supervisor_pid == observed.supervisor_pid
        && request.maintenance_id.is_some()
        && request.maintenance_id == observed.maintenance_id
        && request.maintenance_holds == observed.maintenance_holds
        && if observed.phase == "stopped" {
            observed.kaspad_pid.is_none() && observed.gateway_pid.is_none() && observed.rail_pid.is_none()
        } else {
            request.kaspad_pid == observed.kaspad_pid
        }
}

// A stale supervisor state file must never turn PID reuse into a SIGUSR2
// to an unrelated process. Require the live child to still be its child.
pub(super) fn parent_matches(state: &State) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let Some(pid) = state.kaspad_pid.map(Pid::from_u32) else {
        return false;
    };
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), ProcessRefreshKind::new());
    sys.process(pid).and_then(|p| p.parent()).is_some_and(|parent| parent.as_u32() == state.supervisor_pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_holders_and_config_files_require_maintenance() {
        for flag in [
            "--palw-tb1-holder-dir",
            "--palw-tb1-custody-dir",
            "--palw-tb1-standby",
            "--palw-tb1-duty-transfer",
            "--private-probe-extra-tb1-holder",
        ] {
            assert!(holder(&[flag.into(), "dir".into()]));
            assert!(holder(&[format!("{flag}=dir")]));
        }
        for plain in ["--palw-court-worker-dir=dir", "--palw-tb1-enroll-dir=dir", "--palw-produce", "--palw-tb1-holder-dir-other=dir"]
        {
            assert!(!holder(&[plain.into()]));
        }
        for flag in ["-C", "-Cconfig", "--configfile", "--configfile=config"] {
            assert!(indirect(&[flag.into()]));
        }
    }

    #[test]
    fn maintenance_key_is_local_only() {
        assert!(loopback("ws://127.0.0.1:1000"));
        assert!(loopback("wss://[::1]:1000/"));
        for url in ["ws://127.0.0.1.example:1000", "ws://127.0.0.1:1000@192.0.2.1:1000", "ws://192.0.2.1:1000", "ws://0.0.0.0:1000"] {
            assert!(!loopback(url));
        }
        assert!(canonical(&"ab".repeat(32), 64));
        assert!(!canonical(&"AB".repeat(32), 64));
        assert!(!canonical(&"00".repeat(32), 64));
        assert!(!canonical(&"ab".repeat(31), 64));
    }

    #[test]
    fn old_state_and_rotated_child_cannot_receive_planned_signal() {
        let old: State = serde_json::from_value(serde_json::json!({
            "supervisor_pid":3,"phase":"mining","kaspad_pid":4,"gateway_pid":null,
            "rail_pid":null,"restarts":0,"message":"","updated_unix":1
        }))
        .unwrap();
        assert!(!same_owner(Some(&old), Some(&old)));
        let a = State { maintenance_id: Some("ab".repeat(32)), ..old };
        assert!(same_owner(Some(&a), Some(&a)));
        for new in [
            State { maintenance_id: Some("cd".repeat(32)), ..a.clone() },
            State { supervisor_pid: 42, ..a.clone() },
            State { kaspad_pid: Some(5), ..a.clone() },
            State { phase: "stopping".into(), ..a.clone() },
        ] {
            assert!(!same_owner(Some(&a), Some(&new)));
        }
    }

    #[test]
    fn stopped_record_is_scoped_to_the_requested_child() {
        let run = State {
            supervisor_pid: 3,
            kaspad_pid: Some(4),
            phase: "mining".into(),
            maintenance_id: Some("ab".repeat(32)),
            ..Default::default()
        };
        let done = State { phase: "stopped".into(), kaspad_pid: None, ..run.clone() };
        assert!(same_run(&run, &done));
        for other in [
            State { maintenance_id: None, ..done.clone() },
            State { maintenance_id: Some("cd".repeat(32)), ..done.clone() },
            State { supervisor_pid: 9, ..done.clone() },
            State { maintenance_holds: 1, ..done.clone() },
            State { kaspad_pid: Some(4), ..done.clone() },
            State { rail_pid: Some(6), ..done },
        ] {
            assert!(!same_run(&run, &other));
        }
    }

    #[test]
    fn incomplete_live_query_cannot_clear_the_stop_gate() {
        let mut page =
            GetPalwClaimsResponse { available: true, role: "executor".into(), bond: "A".into(), tip_daa: 44, ..Default::default() };
        assert_eq!(pending_claims(&page, "A", 44), Ok(false));
        assert!(pending_claims(&page, "B", 44).is_err());
        assert!(pending_claims(&page, "A", 45).is_err());
        page.truncated = true;
        assert!(pending_claims(&page, "A", 44).is_err());
        page.claims.push(Default::default());
        assert_eq!(pending_claims(&page, "A", 44), Ok(true));
        page.truncated = false;
        assert_eq!(pending_claims(&page, "A", 44), Ok(true));
        page.available = false;
        assert!(pending_claims(&page, "A", 44).is_err());
        page.available = true;
        page.role = "seat".into();
        assert!(pending_claims(&page, "A", 44).is_err());
    }

    #[test]
    fn only_pinned_quiet_view_allows_planned_stop() {
        use serde_json::json;
        let pin = Pin { network: "devnet", genesis: &"ab".repeat(64), tip: &"cd".repeat(64), pid: 7, daa: 42, explicit: true };
        let good = json!({
            "kind": VIEW,"version":1,"network":pin.network,"genesis":pin.genesis,"selectedTip":pin.tip,
            "selectedDaa":"42","readOnly":true,"pid":7,"protectedHolder":true,"canStop":true,"reason":"quiet",
            "virtualGeneration":"9","importEpoch":"1",
        });
        let mut response = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: 42, view_json: good.to_string() };
        assert_eq!(validate(&response, &pin), Ok(Publication { protected: true, generation: 9, epoch: 1 }));
        response.available = false;
        assert!(validate(&response, &pin).is_err());
        response.available = true;
        response.found = false;
        assert!(validate(&response, &pin).is_err());
        response.found = true;
        response.now_daa = 41;
        assert!(validate(&response, &pin).is_err());
        response.now_daa = 42;
        for (field, bad) in [
            ("kind", json!("other")),
            ("version", json!(2)),
            ("network", json!("mainnet")),
            ("genesis", json!(pin.tip)),
            ("selectedTip", json!(pin.genesis)),
            ("selectedDaa", json!("042")),
            ("selectedDaa", json!(42)),
            ("virtualGeneration", json!("09")),
            ("importEpoch", json!("18446744073709551616")),
            ("readOnly", json!(false)),
            ("pid", json!(9)),
            ("protectedHolder", json!(false)),
            ("canStop", json!(false)),
            ("canStop", json!("true")),
            ("reason", json!("exchange")),
        ] {
            let mut view = good.clone();
            view[field] = bad;
            response.view_json = view.to_string();
            assert!(validate(&response, &pin).is_err(), "{field}");
            view.as_object_mut().unwrap().remove(field);
            response.view_json = view.to_string();
            assert!(validate(&response, &pin).is_err(), "missing {field}");
        }
        let mut plain = good;
        plain["protectedHolder"] = json!(false);
        response.view_json = plain.to_string();
        assert_eq!(
            validate(&response, &Pin { explicit: false, ..pin }),
            Ok(Publication { protected: false, generation: 9, epoch: 1 })
        );
    }
}
