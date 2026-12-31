//! Allocation-free codecs and whole-snapshot namespace validation.
use super::maturity_progress::{ANCHOR_BYTES, CURSOR, MaturitySearch, SEARCH};
use super::maturity_receipt::*;
use super::*;
use crate::palw_native_resource_v1::typed::BTreeNodeEnvelopeV1;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use std::io::{self, Read};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid maturity row codec")
}
fn anchors<R: Read>(frame: &mut NativeWireReaderV1<R>, limit: Option<u64>) -> io::Result<NativeWireShapeV1> {
    let count = u64::from(frame.word()?);
    if limit.is_some_and(|limit| count > limit) || count.checked_mul(ANCHOR_BYTES as u64) != Some(frame.remaining()) {
        return Err(invalid());
    }
    frame.skip(frame.remaining())?;
    // Borsh Vec geometric growth plus the two identity sets in strict restore.
    let unit = 2 * std::mem::size_of::<super::super::qf1_terminal_court::EconomicAnchorRow>()
        + 2 * std::mem::size_of::<BTreeNodeEnvelopeV1<Hash64, ()>>();
    NativeWireShapeV1 { outer_entries: count, collection_entries: count, ..Default::default() }.allocation(count, unit)
}

pub(crate) fn scan_maturity_row<R: Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(result) = super::worker_forfeiture::scan_row(key, frame) {
        return Some(result);
    }
    if !key.starts_with(b"MOE3/v5/maturity") {
        return None;
    }
    Some((|| {
        frame.step()?;
        if key == CURSOR {
            if frame.remaining() != 64 {
                return Err(invalid());
            }
            return Hash64::scan_native_wire_v1(frame);
        }
        if key.strip_prefix(SEARCH).is_some_and(|id| id.len() == 64) {
            match frame.byte()? {
                1 => {}
                2 => return super::gc2_discovery::Gc2Search::scan(frame),
                _ => return Err(invalid()),
            }
            frame.skip(128)?;
            let mut word = [0; 8];
            frame.read_exact(&mut word)?;
            let depth = u64::from_le_bytes(word);
            if depth == 0 {
                return Err(invalid());
            }
            frame.skip(8)?;
            bool::scan_native_wire_v1(frame)?;
            return anchors(frame, Some(depth));
        }
        if key.strip_prefix(MATURE).is_some_and(|id| id.len() == 64) {
            match frame.byte()? {
                2 => return super::gc2_settlement::scan(frame),
                1 => {}
                _ => return Err(invalid()),
            }
            frame.skip(356)?;
            bool::scan_native_wire_v1(frame)?;
            frame.skip(144)?;
            return anchors(frame, None);
        }
        if let Some(id) = key.strip_prefix(DEBIT) {
            if id.len() != 65 || id[64] > 2 || frame.byte()? != 1 || frame.byte()? != id[64] {
                return Err(invalid());
            }
            frame.skip(228)?;
            let shape = <Option<(crate::tx::TransactionOutpoint, u64)>>::scan_native_wire_v1(frame)?;
            if frame.remaining() != 0 {
                return Err(invalid());
            }
            return Ok(shape);
        }
        if key.strip_prefix(TERMINAL).is_some_and(|id| id.len() == 64) {
            if frame.remaining() != TERMINAL_BYTES as u64 || frame.byte()? != 1 || !(1..=3).contains(&frame.byte()?) {
                return Err(invalid());
            }
            frame.skip(72)?;
            return Ok(NativeWireShapeV1::default());
        }
        if key.strip_prefix(PRICE).is_some_and(|id| id.len() == 64) {
            if frame.remaining() != PRICE_BYTES as u64 {
                return Err(invalid());
            }
            return <(Hash64, u64)>::scan_native_wire_v1(frame);
        }
        Err(invalid())
    })())
}

/// Validate every new namespace row, including records not reached from an
/// AwardReceipt. This rejects orphan effects and unknown future dispositions.
pub(crate) fn check_maturity_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<()> {
    let prefix = b"MOE3/v5/maturity";
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
    {
        let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
        scan_maturity_row(key, &mut reader).ok_or_else(invalid)??;
        if reader.remaining() != 0 {
            return Err(invalid());
        }
        if key == CURSOR {
            let claim = Hash64::from_bytes(raw.as_slice().try_into().map_err(|_| invalid())?);
            if !route.aux.contains_key(&(TABLE, row(b'L', claim.as_byte_slice()))) {
                return Err(invalid());
            }
            continue;
        }
        let suffix = [SEARCH, MATURE, TERMINAL, PRICE]
            .into_iter()
            .find_map(|prefix| key.strip_prefix(prefix))
            .or_else(|| key.strip_prefix(DEBIT).and_then(|id| id.get(..64)))
            .ok_or_else(invalid)?;
        let claim = Hash64::from_bytes(suffix.try_into().map_err(|_| invalid())?);
        let raw_lock = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))).ok_or_else(invalid)?;
        let locked =
            LockedAward::decode_bounded(raw_lock, raw_lock.len()).map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why))?;
        let receipt: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or_else(invalid)?;
        let funding: IssuedFunding = route.aux_row(TABLE, &row(b'U', claim.as_byte_slice())).ok_or_else(invalid)?;
        let opening = custody_opening(route, claim, &locked, &receipt, &funding)
            .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why))?;
        if key.starts_with(SEARCH) {
            if opening.maturity.is_some() || receipt.market_terminal.is_some() {
                return Err(invalid());
            }
            let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim).ok_or_else(invalid)?;
            if raw.first() == Some(&2) {
                let original = super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(invalid)?;
                if !crate::palw_gc2::registration::funds_court_fault(original.version) {
                    return Err(invalid());
                }
                let profile = super::super::gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
                let rules = profile.manifest.maturity.ok_or_else(invalid)?;
                let budget = super::DeferredMaturityBudget {
                    max_original_depth: rules.max_original_depth,
                    max_custody_bytes: usize::try_from(rules.max_custody_bytes).map_err(|_| invalid())?,
                    max_progress_bytes: usize::try_from(rules.max_progress_bytes).map_err(|_| invalid())?,
                };
                let (_, _, progress) = budget.bounds(terms.economic_depth).map_err(|_| invalid())?;
                let maximum = super::gc2_discovery::Gc2Search::max_refs(progress, budget.max_custody_bytes);
                let search =
                    super::gc2_discovery::Gc2Search::open(route, claim, receipt.block, original.work.protocol_profile, maximum)?;
                for &key in search.keys() {
                    if key == original.subject.work_key || super::super::gc2_certification::checked_work(route, key)?.is_none() {
                        return Err(invalid());
                    }
                }
            } else {
                MaturitySearch::decode(raw, receipt.block, locked.policy, terms.economic_depth, raw.len())
                    .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, why))?;
            }
        }
    }
    super::worker_forfeiture::check_snapshot(route)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maturity_scanner_rejects_unknown_kind_truncation_and_forged_count() {
        let h = Hash64::from_u64_word;
        let search = MaturitySearch::new(h(1), h(2), 30);
        let bytes = borsh::to_vec(&search).unwrap();
        let key = MaturitySearch::key(h(3));
        let scan = |key: &[u8], bytes: &[u8]| {
            let mut reader = NativeWireReaderV1::new(bytes, bytes.len() as u64);
            scan_maturity_row(key, &mut reader).unwrap().is_ok() && reader.remaining() == 0
        };
        assert!(scan(&key, &bytes));
        assert!(!scan(&key, &bytes[..bytes.len() - 1]));
        let mut over = bytes.clone();
        over[146..150].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(!scan(&key, &over));
        assert!(!scan(&debit_key(h(3), 3), &[]));
        assert!(!scan(b"MOE3/v5/maturity-future", &[]));
    }
}

impl PalwChainStateV2 {
    /// Profile adoption/restore preflight. Inspect all original v5 contracts,
    /// including Originals that have not yet obtained an L row. No source
    /// contract is rewritten or silently omitted when a profile cap is too low.
    pub fn check_moe3_maturity_bounds(&self, budget: DeferredMaturityBudget) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let prefix = super::super::qf1_terminal_court::DEFERRED_AWARD_CONTRACT;
        for ((_, key), _) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
        {
            let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| bad("invalid original maturity contract key"))?);
            let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim)
                .ok_or(bad("invalid original maturity terms"))?;
            budget.check_original_contract(terms.economic_depth).map_err(bad)?;
            if super::super::gc2_original_receipt::read_source(route, claim)
                .map_err(|_| bad("invalid original GC2 custody contract"))?
                .is_some_and(|s| crate::palw_gc2::registration::funds_court_fault(s.version))
            {
                let profile = super::super::gc2_protocol_profile::read(route)
                    .map_err(|_| bad("invalid original GC2 custody profile"))?
                    .ok_or(bad("missing GC2 custody profile"))?;
                budget.check_gc2_depth(terms.economic_depth, profile.manifest.confirmation_depth).map_err(bad)?;
            }
            if MaturityReceipt::max_bytes(terms.economic_depth).map_err(bad)? > budget.max_custody_bytes {
                return Err(bad("maturity profile cannot retain an original contract receipt"));
            }
        }
        let prefix = row(b'L', &[]);
        for ((_, key), raw) in
            route.aux.range((TABLE, prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
        {
            let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| bad("invalid maturity custody key"))?);
            let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim)
                .ok_or(bad("missing original custody maturity terms"))?;
            let (_, _, search_bytes) = budget.bounds(terms.economic_depth).map_err(bad)?;
            if raw.len() > budget.max_custody_bytes {
                return Err(bad("original custody exceeds pinned maturity profile"));
            }
            for key in [row(b'r', claim.as_byte_slice()), row(b'U', claim.as_byte_slice())] {
                let value = route.aux.get(&(TABLE, key)).ok_or(bad("missing original custody record"))?;
                if value.len() > budget.max_custody_bytes {
                    return Err(bad("original custody record exceeds pinned profile"));
                }
            }
            if route.aux.get(&(TABLE, MaturitySearch::key(claim))).is_some_and(|raw| raw.len() > search_bytes)
                || route.aux.get(&(TABLE, claim_key(MATURE, claim))).is_some_and(|raw| raw.len() > budget.max_custody_bytes)
            {
                return Err(bad("restored maturity state exceeds pinned profile"));
            }
        }
        Ok(())
    }

    /// A historical state before the independent cut must contain no new
    /// maturity records. Authenticated pruned clocks remain usable afterwards.
    pub fn check_moe3_maturity_cut(&self, from_daa: Option<u64>) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let prefix = b"MOE3/v5/maturity";
        for ((_, key), raw) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
        {
            let from = from_daa
                .filter(|from| self.last_point().is_some_and(|point| point.daa_score >= *from))
                .ok_or(bad("maturity records predate their separately pinned cut"))?;
            if let Some(id) = key.strip_prefix(MATURE) {
                let claim = Hash64::from_bytes(id.try_into().map_err(|_| bad("invalid maturity cut Claim"))?);
                let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim)
                    .ok_or(bad("missing maturity cut terms"))?;
                let receipt = MaturityReceipt::read(route, claim, terms.economic_depth)
                    .map_err(bad)?
                    .ok_or(bad("missing maturity cut receipt"))?;
                if receipt.matured_daa < from {
                    return Err(bad("maturity receipt predates pinned cut"));
                }
            } else if key.starts_with(PRICE) {
                let (_, daa): (Hash64, u64) = borsh::from_slice(raw).map_err(|_| bad("invalid maturity cut pricing clock"))?;
                if daa < from {
                    return Err(bad("maturity price attempt predates pinned cut"));
                }
            }
        }
        let prefix = super::worker_forfeiture::PREFIX;
        for ((_, key), _) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
        {
            let from = from_daa
                .filter(|from| self.last_point().is_some_and(|point| point.daa_score >= *from))
                .ok_or(bad("worker forfeiture records predate the maturity cut"))?;
            if let Some(id) = key.strip_prefix(super::worker_forfeiture::RECEIPT) {
                let claim = Hash64::from_bytes(id.try_into().map_err(|_| bad("invalid forfeiture cut Claim"))?);
                let loss = super::worker_forfeiture::ForfeitureReceipt::read(route, claim)
                    .map_err(bad)?
                    .ok_or(bad("missing worker forfeiture cut receipt"))?;
                if loss.daa < from {
                    return Err(bad("worker forfeiture predates independent maturity cut"));
                }
            }
        }
        Ok(())
    }

    /// Stream the immutable maturity namespace without building a Claim list.
    /// The caller supplies the UTXO view for this exact state point.
    pub fn check_moe3_maturity_utxos(
        &self,
        genesis: Hash64,
        mut lookup: impl FnMut(crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(route) = &self.kernel_route else { return Ok(()) };
        for ((_, key), _) in
            route.aux.range((TABLE, MATURE.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(MATURE))
        {
            let claim = Hash64::from_bytes(key[MATURE.len()..].try_into().map_err(|_| bad("invalid maturity UTXO Claim key"))?);
            self.check_moe3_maturity_utxo(claim, genesis, &mut lookup)?;
        }
        let prefix = super::worker_forfeiture::RECEIPT;
        for ((_, key), _) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(prefix))
        {
            let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| bad("invalid forfeiture UTXO Claim key"))?);
            self.check_moe3_maturity_utxo(claim, genesis, &mut lookup)?;
        }
        Ok(())
    }
}
