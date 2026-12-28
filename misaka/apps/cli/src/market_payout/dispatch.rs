//! Additional client-side protection for the P2 signer's original destination,
//! funding and transport evidence. The SDK book remains the sole issuer of
//! signed packets. Reading a sidecar can never authorize a retry.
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

    fn escrow(&self, lock: Hash64, restoring: bool) -> CliResult {
        client_grant(
            self.plan.request.genesis,
            &self.dir,
            "market-payout-escrow",
            self.route.request,
            digest(&self.route)?,
            [TransactionOutpoint::new(lock, 0)],
            restoring,
        )
    }

    /// Called after agreement on a spendable state, while holding the SDK
    /// book exclusively. Legacy signed books remain available for inspection.
    pub(super) fn before(&self, j: &Journal, lock: Option<Hash64>) -> CliResult {
        let stages = j.stages().map_err(error)?;
        let path = self.path("route");
        match read::<Route>(&path, 4096)? {
            Some(route) if route == self.route => self.original_inputs(true)?,
            None if stages == [Stage::Absent; 2] && lock.is_none() => {
                self.original_inputs(false)?;
                write_new_json(&path, &self.route)?;
            }
            _ => return Err(error("original payout route unavailable or changed; inspect the retained payout without signing")),
        }
        if let Some(id) = lock {
            let shot = read::<Shot>(&self.path("lock"), 8192)?.ok_or_else(|| error("missing original lock dispatch"))?;
            if shot.transaction != id || !shot.matches(self.route, false, stages[0]) {
                return Err(error("payout does not spend the original protected lock"));
            }
            self.escrow(id, true)?;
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
        if read::<Route>(&self.path("route"), 4096)? != Some(self.route)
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
            self.escrow(point.transaction_id, true)?;
        } else {
            // No lock can leave the process before its output zero is held.
            self.escrow(tx.id(), false)?;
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

/// Inspect the original sealed journal under its exclusive guard. This path
/// only adds a hold. In particular it cannot recreate a missing route or shot.
pub(super) fn protect_legacy(dir: &Path, book: &Journal, genesis: Hash64) -> Result<serde_json::Value, CliError> {
    let query = book.query(genesis);
    let req = query.request;
    let request = req.id().map_err(error)?;
    let dir = dir.canonicalize().map_err(error)?;
    for suffix in ["route", "lock", "lock-ack", "pay", "pay-ack"] {
        let path = dir.join(format!("client-v1-{request}-{suffix}.json"));
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(error(e)),
            Ok(_) => return Err(error("modern payout evidence exists; preserve and inspect the original route")),
        }
    }
    let [lock, pay] = book.stages().map_err(error)?;
    let identity = |s: Stage| match s {
        Stage::Absent => None,
        Stage::Intent => Some(None),
        Stage::Signed { id, hash, handed_off } => Some(Some((id, hash, handed_off))),
    };
    if lock == Stage::Absent || req.genesis != genesis {
        return Err(error("no original payout intent in this journal"));
    }
    let escrow = match lock {
        Stage::Signed { id, .. } => Some(TransactionOutpoint::new(id, 0)),
        _ => None,
    };
    let funding = query.funding.map(|f| (f.point, f.accepting_block));
    let binding = digest(&("legacy-payout-hold-v1", request, funding, lock == Stage::Intent,
        pay == Stage::Intent, identity(lock), identity(pay)))?;
    let nonce = digest(&("payout-nonce-v1", req.owner, req.policy, req.nonce))?;
    crate::paid_submission::grant_inventory::protect_payout(
        genesis, &dir, nonce, binding, funding.map(|f| f.0).into_iter().chain(escrow),
    )?;
    Ok(serde_json::json!({"requestId":request,"binding":binding,"fundingInputsHeld":3,"nonceHeld":true,
        "escrowHeld":escrow,"resendAuthorized":false,"paymentConfirmed":null,"externalFulfillment":null}))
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
    use serde_json::json;
    let guard = Guard::new(dir, *plan, endpoints, ids)?;
    let route = read::<Route>(&guard.path("route"), 4096)?;
    if route.is_some_and(|r| r.version != 1 || r.request != guard.route.request || r.funding != guard.route.funding) {
        return Err(error("unrelated payout route record"));
    }
    let [lock, pay] = j.stages().map_err(error)?;
    let stage = |payout: bool, stage: Stage| -> Result<serde_json::Value, CliError> {
        let (attempt, ack) = if payout { ("pay", "pay-ack") } else { ("lock", "lock-ack") };
        let shot = read::<Shot>(&guard.path(attempt), 8192)?;
        let reply = read::<Shot>(&guard.path(ack), 8192)?;
        if reply.is_some() && reply != shot {
            return Err(error("unmatched payout acknowledgment"));
        }
        if let Some(s) = shot {
            if !route.is_some_and(|r| s.matches(r, payout, stage)) {
                return Err(error("inconsistent payout dispatch evidence"));
            }
        }
        let state = match stage {
            Stage::Absent => "notSigned",
            Stage::Intent => "signatureUnknown",
            Stage::Signed { handed_off: false, .. } => "signedNotDispatched",
            Stage::Signed { handed_off: true, .. } if reply.is_some() => "rpcAcknowledged",
            Stage::Signed { handed_off: true, .. } => "dispatchUnknown",
        };
        Ok(json!({"state":state,"dispatch":shot,"resendAuthorized":false}))
    };
    Ok(json!({"version":1,"sameRoute":route.map(|r|r==guard.route),"lock":stage(false,lock)?,"payout":stage(true,pay)?}))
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
