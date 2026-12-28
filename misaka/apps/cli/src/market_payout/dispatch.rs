//! Additional client-side protection for the P2 signer's original destination,
//! funding and transport evidence. The SDK book remains the sole issuer of
//! signed packets. Reading a sidecar can never authorize a retry.
mod inventory;
pub(super) use inventory::protect_legacy;
pub(crate) use inventory::enrollment_holds;
use super::{CliError, CliResult, Hash64, Journal, Plan, SocketAddr, TransactionOutpoint, error};
use crate::paid_submission::{
    grant_inventory::client_grant,
    signing_journal::{digest, read},
    write_new_json,
};
use kaspa_consensus_core::{
    hashing::tx::hash,
    market_external_v2::{LOCK_TAG, Prefix},
    tx::Transaction,
};
use misaka_palw_sdk::external_fulfillment::payout::{AttemptEvidence, ReservationInventory, Stage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Route {
    version: u8,
    request: Hash64,
    // Ordered. Index zero is the unique submit endpoint.
    readers: Hash64,
    funding: Hash64,
}

impl Route {
    fn new(plan: &Plan, endpoints: &[SocketAddr], ids: &[String]) -> Result<Self, CliError> {
        if endpoints.len() != 4
            || ids.len() != 4
            || endpoints.iter().enumerate().any(|(i, v)| {
                !v.ip().is_loopback()
                    || v.port() == 0
                    || endpoints[..i].contains(v)
                    || ids[i].is_empty()
                    || ids[..i].contains(&ids[i])
            })
        {
            return Err(error("payout needs four distinct local readers"));
        }
        Ok(Self {
            version: 1,
            request: plan.request.id().map_err(error)?,
            readers: digest(&("payout-readers-v1", endpoints, ids))?,
            funding: digest(&("payout-inputs-v1", plan.funding.map(|f| f.point)))?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Shot {
    route: Route,
    payout: bool,
    transaction: Hash64,
    original: Hash64,
    tips: [Hash64; 4],
    protected_block: Hash64,
    protected_root: Hash64,
    attempt: u8,
    remaining: u8,
}

impl Shot {
    fn matches(self, route: Route, payout: bool, stage: Stage) -> bool {
        self.route == route
            && self.payout == payout
            && self.attempt == 1
            && self.remaining == 0
            && !self.tips.contains(&Hash64::default())
            && self.protected_block != Hash64::default()
            && self.protected_root != Hash64::default()
            && stage == Stage::Signed { id: self.transaction, hash: self.original, handed_off: true }
    }
}

pub(super) struct Guard {
    dir: PathBuf,
    plan: Plan,
    route: Route,
}

impl Guard {
    pub(super) fn new(dir: &Path, plan: Plan, endpoints: &[SocketAddr], ids: &[String]) -> Result<Self, CliError> {
        Ok(Self { dir: dir.canonicalize().map_err(error)?, plan, route: Route::new(&plan, endpoints, ids)? })
    }

    fn path(&self, suffix: &str) -> PathBuf {
        self.dir.join(format!("client-v1-{}-{suffix}.json", self.route.request))
    }

    fn original_inputs(&self, restoring: bool) -> CliResult {
        let req = self.plan.request;
        // A second journal cannot reuse the same account nonce with a new source.
        let nonce = digest(&("payout-nonce-v1", req.owner, req.policy, req.nonce))?;
        client_grant(
            req.genesis,
            &self.dir,
            "market-payout",
            nonce,
            digest(&self.route)?,
            self.plan.funding.map(|f| f.point),
            restoring,
        )
    }

    fn escrow(&self, lock: Hash64) -> CliResult {
        client_grant(
            self.plan.request.genesis,
            &self.dir,
            "market-payout-escrow",
            self.route.request,
            digest(&self.route)?,
            [TransactionOutpoint::new(lock, 0)],
            true,
        )
    }

    /// Called after agreement on a spendable state, while holding the SDK
    /// book exclusively. Legacy signed books remain available for inspection.
    pub(super) fn before(&self, j: &Journal, lock: Option<Hash64>) -> CliResult {
        let evidence = j.attempt_evidence().map_err(error)?;
        let stages = evidence.stages;
        self.check_consumed(evidence)?;
        let path = self.path("route");
        let registered = self.check_modern()?;
        match read::<Route>(&path, 4096)? {
            Some(route) if route == self.route => self.original_inputs(true)?,
            None if !registered && stages == [Stage::Absent; 2] && lock.is_none() => {
                // A crash can occur after committing this exact grant but
                // before publishing its route. No signature exists yet.
                if self.original_inputs(true).is_err() {
                    self.original_inputs(false)?;
                }
                write_new_json(&path, &self.route)?;
            }
            _ => return Err(error("original payout route unavailable or changed; inspect the retained payout without signing")),
        }
        self.remember()?;
        if let Some(id) = lock {
            let (lock_shot, _, withheld) = shot(&self.dir, self.route.request, false, stages[0], Some(self.route))?;
            if withheld || lock_shot.is_none_or(|shot| shot.transaction != id) {
                return Err(error("payout does not spend the original protected lock"));
            }
            self.escrow(id)?;
        }
        Ok(())
    }

    pub(super) fn reserve(&self, j: &Journal, tx: &Transaction, tips: [Hash64; 4], prefix: Prefix) -> Result<Shot, CliError> {
        let payout = !tx.payload.starts_with(LOCK_TAG);
        let shot = Shot {
            route: self.route,
            payout,
            transaction: tx.id(),
            original: hash(tx),
            tips,
            protected_block: prefix.block,
            protected_root: prefix.root,
            attempt: 1,
            remaining: 0,
        };
        if !self.check_modern()? || read::<Route>(&self.path("route"), 4096)? != Some(self.route)
            || !shot.matches(self.route, payout, j.stages().map_err(error)?[usize::from(payout)])
        {
            return Err(error("payout packet, original route or observer cut changed"));
        }
        self.original_inputs(true)?;
        if payout {
            let point = tx.inputs.first().ok_or_else(|| error("missing escrow"))?.previous_outpoint;
            if point.index != 0 {
                return Err(error("wrong escrow output"));
            }
            self.escrow(point.transaction_id)?;
        } else {
            // The SDK may only hand us a lock after its escrow was held.
            self.escrow(tx.id())?;
            self.finish_escrow(tx.id(), shot.original)?;
        }
        self.consume_dispatch(shot)?;
        write_new_json(&self.path(if payout { "pay" } else { "lock" }), &shot)?;
        Ok(shot)
    }

    // Only the original invocation knows it failed before entering RPC.
    // The sealed attempt and shared consumption remain spent either way.
    pub(super) fn withhold(&self, shot: Shot) -> CliResult {
        let name = if shot.payout { "pay" } else { "lock" };
        if shot.route != self.route || read::<Shot>(&self.path(name), 8192)? != Some(shot)
            || read::<Shot>(&self.path(&format!("{name}-ack")), 8192)?.is_some()
        {
            return Err(error("cannot establish a withheld original payout"));
        }
        write_new_json(&self.path(&format!("{name}-withheld")), &shot)
    }

    pub(super) fn acknowledge(&self, shot: Shot) -> CliResult {
        let (attempt, ack) = if shot.payout { ("pay", "pay-ack") } else { ("lock", "lock-ack") };
        if shot.route != self.route || read::<Shot>(&self.path(attempt), 8192)? != Some(shot)
            || read::<Shot>(&self.path(&format!("{attempt}-withheld")), 8192)?.is_some()
        {
            return Err(error("payout dispatch disappeared before acknowledgment"));
        }
        write_new_json(&self.path(ack), &shot)
    }
}

fn shot(dir: &Path, request: Hash64, payout: bool, stage: Stage, route: Option<Route>) -> Result<(Option<Shot>, bool, bool), CliError> {
    let path = |suffix| dir.join(format!("client-v1-{request}-{suffix}.json"));
    let (attempt, ack) = if payout { ("pay", "pay-ack") } else { ("lock", "lock-ack") };
    let shot = read::<Shot>(&path(attempt), 8192)?;
    let reply = read::<Shot>(&path(ack), 8192)?;
    let withheld = read::<Shot>(&path(&format!("{attempt}-withheld")), 8192)?;
    if reply.is_some() && (reply != shot || withheld.is_some()) || withheld.is_some() && withheld != shot {
        return Err(error("unmatched or contradictory payout dispatch result"));
    }
    if shot.is_some_and(|s| !route.is_some_and(|r| s.matches(r, payout, stage))) {
        return Err(error("inconsistent payout dispatch evidence"));
    }
    Ok((shot, reply.is_some(), withheld.is_some()))
}

pub(super) fn check_request_ids(dir: &Path, ids: &[Hash64]) -> std::io::Result<()> {
    let path = dir.canonicalize()?;
    inventory::home().and_then(|home| inventory::check_request_ids(&home, &path, ids))
        .map_err(|fault| std::io::Error::other(fault.msg))
}

pub(super) fn original_book(dir: &Path, genesis: Hash64, policy: Hash64) -> Result<ReservationInventory, CliError> {
    let scan = Journal::reservation_inventory(dir).map_err(error)?;
    if scan.policy.genesis != genesis || scan.policy.id() != policy {
        return Err(error("payout inventory policy or genesis mismatch"));
    }
    Ok(scan)
}

pub(super) fn inspect_inputs(
    dir: &Path, scan: &ReservationInventory, selected: Option<Hash64>,
) -> Result<serde_json::Value, CliError> {
    let policy = scan.policy;
    if selected.is_none() {
        inventory::check_members(&inventory::home()?, &dir.canonicalize().map_err(error)?, &scan.rows)?;
    }
    let mut requests = Vec::new();
    for (plan, evidence) in scan.attempts() {
        let request = plan.request.id().map_err(error)?;
        if selected.is_some_and(|id| id != request) {
            continue;
        }
        let transport = transport(dir, &plan, evidence, None)?;
        let item = serde_json::json!({"requestId":request,"genesis":policy.genesis,"policy":policy.id(),"transport":transport,
            "nonce":plan.request.nonce.to_string(),"paymentConfirmed":null,"externalFulfillment":null,
            "resendAuthorized":false,"newSignatures":0});
        if selected.is_some() {
            return Ok(item);
        }
        requests.push(item);
    }
    if selected.is_some() {
        return Err(error("missing matching original payout request"));
    }
    Ok(serde_json::json!({"kind":"payout-input-inventory-v1","genesis":policy.genesis,"policy":policy.id(),
        "requests":requests,"readOnly":true,"resendAuthorized":false,"newSignatures":0,
        "paymentConfirmed":null,"externalFulfillment":null}))
}

/// Report the saved sender's route even if the current readers differ.
/// A missing handoff from an older release never means "unsent".
pub(super) fn report(
    dir: &Path,
    j: &Journal,
    plan: &Plan,
    endpoints: &[SocketAddr],
    ids: &[String],
) -> Result<serde_json::Value, CliError> {
    transport(dir, plan, j.attempt_evidence().map_err(error)?, Some(Route::new(plan, endpoints, ids)?))
}

fn transport(dir: &Path, plan: &Plan, evidence: AttemptEvidence, expected: Option<Route>) -> Result<serde_json::Value, CliError> {
    use serde_json::json;
    let [lock, pay] = evidence.stages;
    let dir = dir.canonicalize().map_err(error)?;
    let request = plan.request.id().map_err(error)?;
    let funding = digest(&("payout-inputs-v1", plan.funding.map(|f| f.point)))?;
    let route = read::<Route>(&dir.join(format!("client-v1-{request}-route.json")), 4096)?;
    if route.is_some_and(|r| r.version != 1 || r.request != request || r.funding != funding || r.readers == Hash64::default()) {
        return Err(error("unrelated payout route record"));
    }
    let pending = inventory::pending_escrow(&dir, request, [lock, pay], route)?;
    let (reservations, consistent) = inventory::observation(&dir, *plan, evidence, route)?;
    let stage = |payout: bool, stage: Stage| -> Result<serde_json::Value, CliError> {
        let (shot, acknowledged, withheld) = shot(&dir, request, payout, stage, route)?;
        let (tx, hash) = match stage {
            Stage::Signed { id, hash, .. } => (Some(id), Some(hash)),
            _ => (None, None),
        };
        let state = match stage {
            Stage::Absent if !consistent => "signatureUnknown",
            Stage::Absent => "notSigned",
            Stage::Intent => "signatureUnknown",
            Stage::Signed { .. } if route.is_none() || !consistent => "dispatchUnknown",
            Stage::Signed { .. } if withheld => "signedNotDispatched",
            Stage::Signed { handed_off: false, .. } => "signedNotDispatched",
            Stage::Signed { handed_off: true, .. } if acknowledged => "rpcAcknowledged",
            Stage::Signed { handed_off: true, .. } => "dispatchUnknown",
        };
        let dispatch = shot.filter(|_| !withheld);
        Ok(json!({"state":state,"transaction":tx,"original":hash,"dispatch":dispatch,"resendAuthorized":false}))
    };
    Ok(json!({"version":1,"escrowPreparationPending":pending,"sameRoute":route.zip(expected).map(|(r,e)|r==e),"lock":stage(false,lock)?,
        "payout":stage(true,pay)?,"reservations":reservations}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payout_ack_requires_exact_original_and_sender_even_across_aliases() {
        let h = Hash64::from_u64_word;
        let route = Route { version: 1, request: h(1), readers: h(2), funding: h(3) };
        let shot = Shot {
            route,
            payout: true,
            transaction: h(4),
            original: h(5),
            tips: [h(6); 4],
            protected_block: h(7),
            protected_root: h(8),
            attempt: 1,
            remaining: 0,
        };
        let sent = Stage::Signed { id: h(4), hash: h(5), handed_off: true };
        assert!(shot.matches(route, true, sent));
        assert!(!shot.matches(Route { readers: h(9), ..route }, true, sent));
        assert!(!shot.matches(route, false, sent));
        assert!(!shot.matches(route, true, Stage::Signed { id: h(4), hash: h(9), handed_off: true }));
        assert!(!shot.matches(route, true, Stage::Signed { id: h(4), hash: h(5), handed_off: false }));
        assert!(!shot.matches(route, true, Stage::Intent));
    }

    #[test]
    fn archived_payout_book_requires_both_policy_id_and_genesis_even_when_empty() {
        let h = Hash64::from_u64_word;
        let policy = super::super::PayoutPolicy {
            network:h(1), genesis:h(2), tx_profile:h(3), activation_daa:10,
            service:h(4), asset:h(5), destination:h(6), escrow:h(7), owner:h(8),
            max_amount:100_000_000, max_lock_fee:10_000_000, max_payout_fee:10_000_000,
            max_pending:3, max_rows:5, max_bytes:1 << 20,
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("archive");
        Journal::initialize(&dir, policy).unwrap();
        assert!(original_book(&dir, h(99), policy.id()).is_err());
        assert!(original_book(&dir, policy.genesis, h(99)).is_err());
        let scan = original_book(&dir, policy.genesis, policy.id()).unwrap();
        assert!(scan.rows.is_empty());
        assert!(inspect_inputs(&dir, &scan, Some(h(8))).is_err());
        assert!(!dir.join("safety-stop").exists());
    }

    #[test]
    fn payout_withheld_before_rpc_is_neither_an_ack_nor_a_retry_grant() {
        let h = Hash64::from_u64_word;
        let route = Route { version: 1, request: h(1), readers: h(2), funding: h(3) };
        let attempt = Shot {
            route, payout:true, transaction:h(4), original:h(5), tips:[h(6);4],
            protected_block:h(7), protected_root:h(8), attempt:1, remaining:0,
        };
        let tmp = tempfile::tempdir().unwrap();
        let file = |suffix| tmp.path().join(format!("client-v1-{}-{suffix}.json", route.request));
        let stage = Stage::Signed { id:h(4), hash:h(5), handed_off:true };
        let read = || shot(tmp.path(), route.request, true, stage, Some(route));
        write_new_json(&file("pay"), &attempt).unwrap();
        assert!(matches!(read(), Ok((Some(_),false,false))));
        write_new_json(&file("pay-withheld"), &attempt).unwrap();
        assert!(matches!(read(), Ok((Some(_),false,true))));
        write_new_json(&file("pay-ack"), &attempt).unwrap();
        assert!(read().is_err());
    }
}
