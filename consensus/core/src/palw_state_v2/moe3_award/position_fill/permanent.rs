//! RFC-0016 §7. The award and its immutable source index already contain
//! the identities, amounts and beneficiary. Retain only the missing opening
//! and a commitment to both sides of the swap, never a redeemable balance.
use super::*;
use crate::config::params::Params;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io::{self, ErrorKind::InvalidData};

const PREFIX: &[u8] = b"MOE3I";
const BAD: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent permanent LP contribution");
type Opening = (MarketAmounts, Hash64);

impl Params {
    pub fn records_permanent_lp(&self) -> bool {
        self.is_paid_devnet() || self.mainnet_paid_tb1_profile().is_some()
    }
}

fn id(source: Hash64) -> Vec<u8> {
    row(b'I', source.as_byte_slice())
}

fn digest(route: &Route, award: &AwardReceipt, before: MarketAmounts, after: MarketAmounts, wallet: Option<WalletCredit>) -> io::Result<Hash64> {
    // A later BFT transfer changes custody only. The original budget and
    // authority remain in the commitment. J=A, D=B-J and M=q-L.
    let mut immutable = award.clone();
    immutable.bft_paid = false;
    if let Some(credit) = wallet {
        let bytes = borsh::to_vec(&(route.header.policy.network_domain, immutable, before, after, credit))?;
        return Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/MOE3/atoms8/permanent-lp/wallet/v1", &bytes));
    }
    // The original Bond commitment has no option tag.
    let bytes = borsh::to_vec(&(route.header.policy.network_domain, immutable, before, after))?;
    Ok(kaspa_hashes::blake2b_512_keyed(b"MISAKA/MOE3/MISAKA-POSITION/atoms8/permanent-lp/v1", &bytes))
}

pub(super) fn record(
    builder: &mut TransitionBuilder<'_>,
    award: &AwardReceipt,
    before: MarketAmounts,
    after: MarketAmounts,
    wallet: Option<WalletCredit>,
) -> Result<(), PalwStateV2Error> {
    let route = builder.state.kernel_route.as_ref().ok_or(BAD)?;
    let key = id(award.source);
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(BAD);
    }
    let value = (before, digest(route, award, before, after, wallet).map_err(|_| BAD)?);
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&value))
}

struct Fill {
    before: MarketAmounts,
    after: MarketAmounts,
    binding: Hash64,
    wallet: Option<WalletCredit>,
}

fn reopen(route: &Route, claim: Hash64, award: &AwardReceipt, raw: &[u8]) -> io::Result<Fill> {
    let wallet = destination(route, claim, award).map_err(|_| InvalidData)?;
    reopen_for(route, award, raw, wallet)
}

// A missing Original must not turn an existing Wallet commitment into a
// historical Bond payment. Old contracts can legitimately have no LP row.
pub(super) fn check_destination(
    route: &Route, claim: Hash64, award: &AwardReceipt, wallet: Option<WalletCredit>,
) -> io::Result<Option<AwardReceipt>> {
    if let Some(value) = route.aux.get(&(TABLE, id(award.source))) {
        let (actual, selected) = owner(route, award.source)?;
        if actual != claim || wallet.is_some_and(|w| w.claim != claim) { return Err(InvalidData.into()); }
        reopen_for(route, award, value, wallet)?;
        return Ok(Some(selected));
    }
    if wallet.is_some() && award.gross_atoms != 0 {
        return Err(InvalidData.into());
    }
    Ok(None)
}

// Component fixtures pass an explicit credit before the full Job history
// is available. The very same stored LP must reject a Bond interpretation.
#[cfg(test)]
pub(super) fn check_wallet_award(route: &Route, award: &AwardReceipt, credit: WalletCredit) -> io::Result<()> {
    let selected = check_destination(route, credit.claim, award, Some(credit))?;
    if selected.as_ref() != Some(award) || check_destination(route, credit.claim, award, None).is_ok() {
        return Err(InvalidData.into());
    }
    Ok(())
}

fn before_fill(award: &AwardReceipt) -> AwardReceipt {
    AwardReceipt { market_terminal: None, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0, ..award.clone() }
}

// Forward deltas are checked in the same direction before undo and after
// redo. A later BFT release cannot replace a filled award or reopen it.
fn follows(mut prior: AwardReceipt, next: &AwardReceipt) -> bool {
    if prior.bft_paid && !next.bft_paid {
        return false;
    }
    prior.bft_paid = next.bft_paid;
    if prior.gross_atoms == 0 {
        prior == before_fill(next)
    } else {
        &prior == next
    }
}

fn reopen_for(route: &Route, award: &AwardReceipt, raw: &[u8], wallet: Option<WalletCredit>) -> io::Result<Fill> {
    let (before, binding): Opening = borsh::from_slice(raw)?;
    let block = award.market_terminal.ok_or(InvalidData)?;
    if award.gross_atoms == 0 || award.unallocated_cash != 0 {
        return Err(InvalidData.into());
    }
    let after = MarketAmounts {
        real_cash: before
            .real_cash
            .checked_add(award.purchase.into())
            .and_then(|cash| cash.checked_add(award.lp_cash.into()))
            .ok_or(InvalidData)?,
        inventory: before.inventory.checked_sub(award.miner_atoms).ok_or(InvalidData)?,
        holders: before.holders.checked_add(award.miner_atoms).ok_or(InvalidData)?,
        ..before
    };
    let quote = MarketQuote { gross_atoms: award.gross_atoms, lp_atoms: award.lp_atoms, miner_atoms: award.miner_atoms, after };
    let opening = before_fill(award);
    let (filled, _) = opening.checked_fill(block, before, 0, &quote).map_err(|_| InvalidData)?;
    if &filled != award || digest(route, award, before, after, wallet)? != binding {
        return Err(InvalidData.into());
    }
    Ok(Fill { before, after, binding, wallet })
}

fn owner(route: &Route, source: Hash64) -> io::Result<(Hash64, AwardReceipt)> {
    let claim: Hash64 = route.aux_row(TABLE, &row(b's', source.as_byte_slice())).ok_or(InvalidData)?;
    let award: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or(InvalidData)?;
    if award.source != source {
        return Err(InvalidData.into());
    }
    Ok((claim, award))
}

// A standalone route knows neither the network's original activation
// contract nor the current height. Validate every present row in this pass.
pub(crate) fn snapshot(route: &Route) -> io::Result<()> {
    for ((table, key), value) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !key.starts_with(PREFIX) {
            break;
        }
        let source = Hash64::from_bytes(key[PREFIX.len()..].try_into().map_err(|_| InvalidData)?);
        let (claim, award) = owner(route, source)?;
        reopen(route, claim, &award, value)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn check_permanent_lp_history(&self, params: &Params) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        check_history(route, params.records_permanent_lp())
    }

    pub fn permanent_lp_observation(&self, claim: Hash64, params: &Params) -> io::Result<Option<serde_json::Value>> {
        let Some(award) = self.confirmation_award(claim)? else { return Ok(None) };
        let route = self.kernel_route.as_ref().ok_or(InvalidData)?;
        let raw = route.aux.get(&(TABLE, id(award.source)));
        if raw.is_some() != (params.records_permanent_lp() && award.gross_atoms > 0) {
            return Err(InvalidData.into());
        }
        let Some(raw) = raw else { return Ok(None) };
        if owner(route, award.source)?.0 != claim {
            return Err(InvalidData.into());
        }
        let fill = reopen(route, claim, &award, raw)?;
        let market = |m: MarketAmounts| {
            serde_json::json!({
                "realSompi": m.real_cash.to_string(), "virtualSompi": m.virtual_cash.to_string(),
                "seedLockedSompi": m.seed_floor.to_string(), "inventoryAtoms": m.inventory.to_string(),
                "holderAtoms": m.holders.to_string(), "retiredAtoms": m.retired.to_string(), "issuedAtoms": m.issued.to_string()
            })
        };
        Ok(Some(serde_json::json!({
            "version": 1, "redeemable": false, "positionDecimals": 8, "binding": fill.binding,
            "model": award.model, "source": award.source, "settlement": award.market_terminal,
            "purchaseSompi": award.purchase.to_string(), "lpCashSompi": award.lp_cash.to_string(),
            "lpPurchaseSompi": award.lp_cash.to_string(), "minerPurchaseSompi": award.purchase.checked_sub(award.lp_cash).ok_or(InvalidData)?.to_string(),
            "lpAtoms": award.lp_atoms.to_string(), "minerAtoms": award.miner_atoms.to_string(),
            "grossAtoms": award.gross_atoms.to_string(), "before": market(fill.before), "after": market(fill.after)
        })))
    }
}

pub(super) fn check_history(route: &Route, required: bool) -> io::Result<()> {
    if !required {
        if route
            .aux
            .range((TABLE, PREFIX.to_vec())..)
            .next()
            .is_some_and(|((table, key), _)| *table == TABLE && key.starts_with(PREFIX))
        {
            return Err(InvalidData.into());
        }
        return Ok(());
    }
    snapshot(route)?;
    for ((table, key), raw) in route.aux.range((TABLE, b"MOE3r".to_vec())..) {
        if *table != TABLE || !key.starts_with(b"MOE3r") {
            break;
        }
        let award: AwardReceipt = borsh::from_slice(raw)?;
        let present = route.aux.contains_key(&(TABLE, id(award.source)));
        if present != (award.gross_atoms > 0) || (present && owner(route, award.source)?.0.as_byte_slice() != &key[5..]) {
            return Err(InvalidData.into());
        }
    }
    Ok(())
}

// At the LP row both directions see the pre-purchase market and Wallet:
// redo has yet to write the two following rows, undo has restored both.
// Use only the supplied prefix. The child-level check_credit separately
// authenticates this account against the accepted contract and Final.
#[inline]
pub(in crate::palw_state_v2) fn check_fill_backing(
    state: &PalwChainStateV2,
    tail: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. }) = tail.first() else { return Ok(()) };
    if !key.starts_with(PREFIX) {
        return Ok(());
    }
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. }) = tail.get(2) else { return Ok(()) };
    let Some(data) = key.strip_prefix(b"MOE3h") else { return Ok(()) };
    if data.len() != 128 {
        return Err(BAD);
    }
    let model = Hash64::from_bytes(data[..64].try_into().map_err(|_| BAD)?);
    let recipient = Hash64::from_bytes(data[64..].try_into().map_err(|_| BAD)?);
    let (present, _) = state.moe3_wallet_status(model, recipient)?;
    present.then_some(()).ok_or(BAD)
}

// The same forward entries are available before undo and after redo. Check
// the *intermediate* balances, even when another swap touches this pool in
// the same block. No traversal of earlier awards or balances.
pub(crate) fn check_replay(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    // Every writer records LP, pool and beneficiary before completing
    // the receipt. MDC and service rows can intervene. Keep the consumed
    // source in this one index so a repeated pair cannot reopen it.
    let mut credits = std::collections::BTreeMap::new();
    for (i, entry) in entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if k.starts_with(b"MOE3r") && k.len() == 69 {
            // A BFT-only payment can rewrite an already filled award. Pair
            // only the transition from unfilled to filled with an LP row.
            let prior = old.as_deref().map(borsh::from_slice::<AwardReceipt>).transpose().map_err(|_| BAD)?;
            let next = new.as_deref().map(borsh::from_slice::<AwardReceipt>).transpose().map_err(|_| BAD)?;
            let claim = Hash64::from_bytes(k[5..].try_into().map_err(|_| BAD)?);
            if let Some(previous) = prior.as_ref().filter(|r| r.gross_atoms > 0) {
                let route = state.kernel_route.as_ref().ok_or(BAD)?;
                let wallet = destination(route, claim, previous).map_err(|_| BAD)?;
                if let Some(selected) = check_destination(route, claim, previous, wallet).map_err(|_| BAD)? {
                    let award = next.ok_or(BAD)?;
                    if !follows(previous.clone(), &award) || !follows(award, &selected) {
                        return Err(BAD);
                    }
                } else if next.as_ref().is_some_and(|r| route.aux.contains_key(&(TABLE, id(r.source)))) {
                    return Err(BAD);
                }
                continue;
            }
            if let Some(award) = next.filter(|r| r.gross_atoms > 0) {
                let route = state.kernel_route.as_ref().ok_or(BAD)?;
                if route.aux.contains_key(&(TABLE, id(award.source))) {
                    // Only a purchase at issuance can create the receipt. A
                    // deferred fill must consume its original unfilled image
                    // so undo restores the pending award, including its Bond.
                    let (actual, selected) = owner(route, award.source).map_err(|_| BAD)?;
                    if actual != claim || award.market_terminal != Some(point.block)
                        || prior.map_or(award.block != point.block, |r| !follows(r, &award))
                        || !follows(award.clone(), &selected) || credits.insert(award.source, true) != Some(false) {
                        return Err(BAD);
                    }
                } else if destination(route, claim, &award).map_err(|_| BAD)?.is_some() {
                    return Err(BAD);
                }
            }
            continue;
        }
        let Some(bytes) = k.strip_prefix(PREFIX) else { continue };
        let source = Hash64::from_bytes(bytes.try_into().map_err(|_| BAD)?);
        let route = state.kernel_route.as_ref().ok_or(BAD)?;
        let (claim, award) = owner(route, source).map_err(|_| BAD)?;
        let raw = new.as_ref().ok_or(BAD)?;
        if credits.insert(source, false).is_some() || old.is_some() || award.market_terminal != Some(point.block) || route.aux.get(&(TABLE, k.clone())) != Some(raw) {
            return Err(BAD);
        }
        let issuance = minimal_review::position_origin(route, claim, &award).map_err(|_| BAD)?;
        let wallet = resolve_at_fill(route, claim, &award, issuance, Some(point.daa_score)).map_err(|_| BAD)?;
        let fill = reopen_for(route, &award, raw, wallet).map_err(|_| BAD)?;
        check_credit(entries, i, &award, fill.before, fill.after, fill.wallet)?;
    }
    if credits.values().any(|&consumed| !consumed) {
        return Err(BAD);
    }
    Ok(())
}

pub(super) fn check_credit(
    entries: &[PalwDeltaEntryV2], i: usize, award: &AwardReceipt,
    before: MarketAmounts, after: MarketAmounts, wallet: Option<WalletCredit>,
) -> Result<(), PalwStateV2Error> {
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: pool, old: Some(prev), new: Some(next) }) = entries.get(i + 1)
    else {
        return Err(BAD);
    };
    let Some(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: account, old: held, new: Some(credited) }) = entries.get(i + 2)
    else {
        return Err(BAD);
    };
    let prior = held.as_deref().map(borsh::from_slice::<u128>).transpose().map_err(|_| BAD)?.unwrap_or(0);
    if pool != &key(b'n', award.model.as_byte_slice())
        || account != &super::account(award, wallet)
        || borsh::from_slice::<MarketAmounts>(prev).map_err(|_| BAD)? != before
        || borsh::from_slice::<MarketAmounts>(next).map_err(|_| BAD)? != after
        || miner_balance_after(prior, before.holders, award.miner_atoms).map_err(|_| BAD)?
            != borsh::from_slice::<u128>(credited).map_err(|_| BAD)?
    {
        return Err(BAD);
    }
    Ok(())
}
