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
use misaka_palw_sdk::external_fulfillment::payout::Stage;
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
        let stages = j.stages().map_err(error)?;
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
            let shot = read::<Shot>(&self.path("lock"), 8192)?.ok_or_else(|| error("missing original lock dispatch"))?;
            if shot.transaction != id || !shot.matches(self.route, false, stages[0]) {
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
        write_new_json(&self.path(if payout { "pay" } else { "lock" }), &shot)?;
        Ok(shot)
    }

    pub(super) fn acknowledge(&self, shot: Shot) -> CliResult {
        let (attempt, ack) = if shot.payout { ("pay", "pay-ack") } else { ("lock", "lock-ack") };
        if shot.route != self.route || read::<Shot>(&self.path(attempt), 8192)? != Some(shot) {
            return Err(error("payout dispatch disappeared before acknowledgment"));
        }
        write_new_json(&self.path(ack), &shot)
    }
}

fn shot(dir: &Path, request: Hash64, payout: bool, stage: Stage, route: Option<Route>) -> Result<(Option<Shot>, bool), CliError> {
    let path = |suffix| dir.join(format!("client-v1-{request}-{suffix}.json"));
    let (attempt, ack) = if payout { ("pay", "pay-ack") } else { ("lock", "lock-ack") };
    let shot = read::<Shot>(&path(attempt), 8192)?;
    let reply = read::<Shot>(&path(ack), 8192)?;
    if reply.is_some() && reply != shot {
        return Err(error("unmatched payout acknowledgment"));
    }
    if shot.is_some_and(|s| !route.is_some_and(|r| s.matches(r, payout, stage))) {
        return Err(error("inconsistent payout dispatch evidence"));
    }
    Ok((shot, reply.is_some()))
}

pub(super) fn inspect_inputs(
    dir: &Path, genesis: Hash64, policy: Hash64, request: Hash64,
) -> Result<serde_json::Value, CliError> {
    let scan = Journal::reservation_inventory(dir).map_err(error)?;
    for &(plan, stages) in &scan.rows {
        if plan.request.id().map_err(error)? == request && plan.request.genesis == genesis && plan.request.policy == policy {
            let transport = transport(dir, &plan, stages, None)?;
            return Ok(serde_json::json!({"requestId":request,"genesis":genesis,"policy":policy,"transport":transport,
                "nonce":plan.request.nonce.to_string(),"paymentConfirmed":null,"externalFulfillment":null,
                "resendAuthorized":false,"newSignatures":0}));
        }
    }
    Err(error("missing matching original payout request"))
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
    transport(dir, plan, j.stages().map_err(error)?, Some(Route::new(plan, endpoints, ids)?))
}

fn transport(dir: &Path, plan: &Plan, [lock, pay]: [Stage; 2], expected: Option<Route>) -> Result<serde_json::Value, CliError> {
    use serde_json::json;
    let dir = dir.canonicalize().map_err(error)?;
    let request = plan.request.id().map_err(error)?;
    let funding = digest(&("payout-inputs-v1", plan.funding.map(|f| f.point)))?;
    let route = read::<Route>(&dir.join(format!("client-v1-{request}-route.json")), 4096)?;
    if route.is_some_and(|r| r.version != 1 || r.request != request || r.funding != funding || r.readers == Hash64::default()) {
        return Err(error("unrelated payout route record"));
    }
    let stage = |payout: bool, stage: Stage| -> Result<serde_json::Value, CliError> {
        let (shot, acknowledged) = shot(&dir, request, payout, stage, route)?;
        let (tx, hash) = match stage {
            Stage::Signed { id, hash, .. } => (Some(id), Some(hash)),
            _ => (None, None),
        };
        let state = match stage {
            Stage::Absent => "notSigned",
            Stage::Intent => "signatureUnknown",
            Stage::Signed { .. } if route.is_none() => "dispatchUnknown",
            Stage::Signed { handed_off: false, .. } => "signedNotDispatched",
            Stage::Signed { handed_off: true, .. } if acknowledged => "rpcAcknowledged",
            Stage::Signed { handed_off: true, .. } => "dispatchUnknown",
        };
        Ok(json!({"state":state,"transaction":tx,"original":hash,"dispatch":shot,"resendAuthorized":false}))
    };
    let pending = inventory::pending_escrow(&dir, request, [lock, pay], route)?;
    let reservations = inventory::observation(&dir, *plan, [lock, pay], route)?;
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
}
