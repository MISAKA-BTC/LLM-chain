//! Optional recovery of the real P2 clock after the parent verified all
//! eight replays. No external listener, peer RPC, worker key or time override.
use crate::palw_heartbeat_miner::{PalwHeartbeatMinerConfig, PalwHeartbeatMinerService};
use kaspa_consensus_core::{Hash64, config::params::Params};
use kaspa_core::{core::Core, task::service::AsyncService, time::unix_now};
use kaspa_p2p_flows::flow_context::FlowContext;
use kaspa_utils::networking::PeerId;
use serde::Deserialize;
use std::{
    io::Read,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, OnceLock, atomic::Ordering},
    time::{Duration, Instant},
};

pub(in crate::private_integration) type Capture = Arc<OnceLock<Arc<FlowContext>>>;

pub(super) fn prepare(params: &Params) -> Result<Capture, String> {
    super::require_audited_prefix(params)?;
    if !params.palw_tb1_carriage.is_some_and(|r| r.reserved_control())
        || params.palw_heartbeat_lane_fence().is_none()
        || ["MISAKA_PRIVATE_HEARTBEAT_PERMIT", "MISAKA_HEARTBEAT_PALW_PACKET", "MISAKA_HEARTBEAT_MAD2_PACKET"]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
    {
        return Err("prefix follow requires W13 with the ordinary heartbeat and no mailbox".into());
    }
    Ok(Arc::default())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Order {
    genesis: Hash64,
    profile: Hash64,
    sink: Hash64,
    peers: [PeerId; 8],
    port_base: u16,
    pay_address: String,
    until_ms: u64,
    #[serde(default)]
    first_listing: bool,
}

impl Order {
    // The independent Genesis binding must already be accepted at the
    // governance opening. Only the four funded steps remain after that cut.
    #[cfg(test)]
    fn stop_at(&self, activation: u64, open: Option<u64>, end: u64) -> Result<u64, String> {
        self.stop_for(activation, open, end, false)
    }

    fn stop_for(&self, activation: u64, open: Option<u64>, end: u64, initial: bool) -> Result<u64, String> {
        if !self.first_listing {
            return Ok(activation);
        }
        let start = activation.max(open.ok_or("missing W13 service opening")?);
        start.checked_add(if initial { 4 } else { 8 }).filter(|last| last.saturating_add(1) < end).ok_or_else(|| "insufficient pre-annex listing positions".into())
    }

    fn check(&self, listen: SocketAddr, own: PeerId, now: u64) -> Result<Duration, String> {
        if !(1024..=65535 - 74).contains(&self.port_base)
            || self.address(0) != listen
            || self.peers[0] != own
            || self.peers.iter().enumerate().any(|(i, id)| id.is_nil() || self.peers[..i].contains(id))
            || self.until_ms <= now
            || self.until_ms - now > 3_000_000
        {
            return Err("wrong prefix topology, identity or preparation deadline".into());
        }
        Ok(Duration::from_millis(self.until_ms - now))
    }

    fn address(&self, i: usize) -> SocketAddr {
        (Ipv4Addr::LOCALHOST, self.port_base + 10 * i as u16).into()
    }

    fn linked(&self, flow: &FlowContext) -> Result<bool, String> {
        let active = flow.hub().active_peers();
        let mut seen = [false; 8];
        for peer in active {
            let i = self.peers.iter().position(|id| *id == peer.identity()).ok_or("unexpected prefix peer")?;
            if i == 0 || seen[i] || !peer.is_outbound() || peer.net_address() != self.address(i) {
                return Err("changed prefix connection".into());
            }
            seen[i] = true;
        }
        Ok(seen[1..].iter().all(|x| *x))
    }
}

async fn receive(core: &Core) -> Result<Order, String> {
    let (send, recv) = tokio::sync::oneshot::channel();
    // A shutdown before the read barrier must not strand core.join().
    std::thread::Builder::new()
        .name("prefix-follow".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = std::io::stdin().take(4097).read_to_end(&mut bytes).map_err(|e| e.to_string()).and_then(|n| {
                if n > 4096 {
                    return Err("oversized prefix order".into());
                }
                serde_json::from_slice::<Order>(&bytes).map_err(|e| e.to_string())
            });
            let _ = send.send(result);
        })
        .map_err(|e| e.to_string())?;
    tokio::select! {
        result=recv=>result.map_err(|e|e.to_string())?,
        _=async {while core.keep_running.load(Ordering::SeqCst){tokio::time::sleep(Duration::from_millis(200)).await;}}=>Err("prefix stopped before linking".into()),
    }
}

pub(super) async fn advance(core: &Core, flow: &Arc<FlowContext>, listen: SocketAddr, sink: Hash64) -> Result<(), String> {
    let order = receive(core).await?;
    let params = &flow.config.params;
    let end = super::require_audited_prefix(params)?;
    let profile = params.isolated_gc2_profile().ok_or("missing P2")?;
    let initial = params.uses_initial_paid_models();
    let stop = order.stop_for(profile.manifest().activation_daa, params.palw_tb1_direct.as_ref().map(|p| p.open_daa), end, initial)?;
    if order.first_listing {
        let binding = stop.checked_sub(if initial { 6 } else { 10 }).ok_or("missing binding position")?;
        if profile.manifest().bootstrap.daa_score > binding
            || !params.palw_tir_container_identity_v1_fence().is_some_and(|f| f.is_active(binding))
            || !params.palw_common_admission_active_at(binding + 1)
        {
            return Err("missed Genesis binding or inactive TIR profile".into());
        }
    }
    let until = Instant::now() + order.check(listen, flow.node_id, unix_now())?;
    let address = kaspa_addresses::Address::try_from(order.pay_address.as_str()).map_err(|e| e.to_string())?;
    if order.sink != sink
        || order.genesis != params.genesis.hash
        || order.profile != profile.id()
        || address.version != kaspa_addresses::Version::PubKeyHashMlDsa87
        || address.prefix != params.prefix()
        || flow.hub().has_peers()
    {
        return Err("wrong replay, heartbeat payout or premature connections".into());
    }
    let instance = flow.consensus_manager.consensus();
    let session = instance.unguarded_session_blocking();
    let check = || -> Result<(), String> {
        if !core.keep_running.load(Ordering::SeqCst)
            || Instant::now() >= until
            || unix_now() >= order.until_ms
            || !flow.consensus_manager.is_current_consensus_v1(&*session)
            || session.is_consensus_in_transitional_ibd_state()
            || !kaspa_utils::storage_budget::global_writable()
        {
            return Err("prefix stopped, expired, importing or changed generation".into());
        }
        Ok(())
    };
    let manager = flow.connection_manager().ok_or("missing prefix connection manager")?;
    for i in 1..8 {
        check()?;
        manager.add_connection_request(order.address(i), false).await;
    }
    loop {
        check()?;
        if order.linked(flow)? {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if session.get_checked_sink_v1().map_err(|e| e.to_string())? != sink
        || session.get_virtual_daa_score() >= end
        || !flow.is_consensus_participation_allowed()
    {
        return Err("prefix changed before clock recovery".into());
    }
    let worker = Arc::new(PalwHeartbeatMinerService::new(
        PalwHeartbeatMinerConfig {
            pay_address: order.pay_address.clone(),
            address_prefix: params.prefix(),
            network_id: params.net,
            heartbeat_work_log2: params.heartbeat_work_log2_for_genesis(),
        },
        flow.consensus_manager.clone(),
        flow.mining_manager().clone(),
        flow.clone(),
    ));
    let mining = worker.worker();
    tokio::pin!(mining);
    let result = loop {
        tokio::select! {
            _=&mut mining=>return Err("heartbeat stopped before the P2 anchor".into()),
            _=tokio::time::sleep(Duration::from_millis(100))=>{}
        }
        if let Err(e) = check() {
            break Err(e);
        }
        if !matches!(order.linked(flow), Ok(true)) {
            break Err("lost prefix topology".into());
        }
        let daa = session.get_sink_daa_score_timestamp().daa_score;
        if daa >= end {
            break Err("prefix crossed annex".into());
        }
        if daa >= stop {
            break Ok(());
        }
    };
    worker.clone().signal_exit();
    mining.await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follow_requires_distinct_live_fleet_and_original_time() {
        let mut order = Order {
            genesis: Hash64::from_bytes([1; 64]),
            profile: Hash64::from_bytes([2; 64]),
            sink: Hash64::from_bytes([3; 64]),
            peers: std::array::from_fn(|i| PeerId::from_slice(&[i as u8 + 1; 16]).unwrap()),
            port_base: 32000,
            pay_address: String::new(),
            until_ms: 3_000_001,
            first_listing: false,
        };
        assert_eq!(order.stop_at(16, None, 18).unwrap(), 16);
        order.first_listing = true;
        assert!(order.stop_at(16, None, 40).is_err());
        assert!(order.stop_at(16, Some(17), 26).is_err());
        assert_eq!(order.stop_at(16, Some(17), 27).unwrap(), 25);
        assert_eq!(order.stop_for(10, Some(10), 16, true).unwrap(), 14);
        assert!(order.stop_for(10, Some(10), 15, true).is_err());
        assert_eq!(order.stop_at(17, Some(16), 27).unwrap(), 25);
        assert!(order.stop_at(u64::MAX, Some(16), u64::MAX).is_err());
        let own = order.peers[0];
        let addr = order.address(0);
        assert_eq!(order.check(addr, own, 1).unwrap(), Duration::from_secs(3000));
        assert!(order.check(addr, own, 0).is_err());
        assert!(order.check(addr, own, order.until_ms).is_err());
        assert!(order.check(order.address(1), own, 1).is_err());
        assert!(order.check(addr, order.peers[2], 1).is_err());
        order.peers[7] = order.peers[3];
        assert!(order.check(addr, own, 1).is_err());
    }
}
