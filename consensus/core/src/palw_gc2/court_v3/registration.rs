//! A signed version marker wraps the *unchanged* historical registration.
//! A marker by itself never grants permission to make a conventional Job.
use super::{
    settlement::{Plan, Source},
    upload::Approval,
    *,
};
use crate::{palw_gc2::profile::Gc2Profile, palw_tb1::exec_registration::ExecRegistration};

#[derive(Clone, Copy)]
pub struct Release {
    pub activation: Activation,
    pub bounds: notice::Bounds,
    pub context_limit: u32,
    pub signer_keys: &'static [(Hash64, &'static [u8])],
}
// Populated only with the separately authenticated activation manifest.
// A public P2 or Minimal profile does not implicitly provide this permission.
const RELEASES: &[Release] = &[];

pub(crate) fn has_releases() -> bool {
    !RELEASES.is_empty()
}

pub(crate) fn by_id(id: Hash64, daa: u64) -> io::Result<Option<&'static Release>> {
    let mut matches = RELEASES.iter().filter(|r| r.activation.profile == id && daa >= r.activation.from_daa);
    let first = matches.next();
    if matches.next().is_some() {
        return Err(invalid());
    }
    Ok(first)
}

pub fn release(profile: Gc2Profile, daa: u64) -> io::Result<Option<&'static Release>> {
    let Some(entry) = by_id(profile.id(), daa)? else { return Ok(None) };
    check_profile(profile, daa, entry)?;
    Ok(Some(entry))
}

/// Only a frame filter for a peer on the exact negotiated profile. This
/// cannot admit a notice: the selected DAA, checkpoint and full history
/// are checked again by the native receiver before any local stop.
pub fn notice_frame_contract(profile: Gc2Profile) -> Option<(Activation, notice::Bounds)> {
    let mut rows = RELEASES.iter().filter(|row| row.activation.profile == profile.id());
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    check_profile(profile, row.activation.from_daa, row).ok()?;
    Some((row.activation, row.bounds))
}

// Only admission owns a live Gc2Profile. Reopen the same activation
// order against the original manifest when restoring a signed booking.
// The serving pruning point is not the authenticated bootstrap.
pub(crate) fn check_activation_order(bootstrap: u64, activation: u64, release: u64, accepted: u64) -> io::Result<()> {
    if bootstrap >= activation || activation > release || release > accepted {
        return Err(invalid());
    }
    Ok(())
}

fn check_profile(profile: Gc2Profile, daa: u64, entry: &Release) -> io::Result<()> {
    let a = entry.activation;
    let m = profile.manifest();
    check_activation_order(m.bootstrap.daa_score, m.activation_daa, a.from_daa, daa)?;
    if profile.id() != a.profile
        || !nonzero(&[a.network, a.genesis, a.profile, a.rules, a.checkpoint])
        || (m.network, m.genesis) != (a.network, a.genesis)
        || m.version != 2
        || profile.minimal_activation_at(daa).is_some()
        || profile.public_minimal_activation_at(daa).is_some()
        || entry.context_limit == 0
        || entry.signer_keys.is_empty()
    {
        return Err(invalid());
    }
    entry.bounds.maximum(a.max_notice_bytes)?;
    Ok(())
}

/// Preflight an externally nominated, still inactive profile and signed
/// registration. This returns no accepted object and never updates RELEASES.
pub fn check_candidate(profile: Gc2Profile, daa: u64, entry: &Release, row: &ExecRegistration<'_>) -> io::Result<()> {
    check_profile(profile, daa, entry)?;
    open_signed(profile.id(), row, daa, entry, None).map(|_| ())
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Contract {
    pub scope: Scope,
    pub limits: Limits,
    pub calendar: Calendar,
    pub reservations: Vec<Booking>,
    pub sources: Vec<Source>,
    pub failure: Plan,
    pub notice: notice::Bounds,
    pub g14_publication: Hash64,
    pub economic_publication: Hash64,
    pub service: Hash64,
}
// One immutable native Original mirror (key + frozen response pair) and
// its forward/undo delta. The envelope and signatures do not change.
pub(crate) const RESPONSE_RECORD_BYTES: u64 = 64
    + crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN as u64
    + (crate::palw_tb1::material_supplier::FUNDED_PAYLOAD_BYTES - 8 - crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN) as u64;
pub(crate) const RESPONSE_HISTORY_BYTES: u64 =
    (1 + 4 + 73 + 4 + RESPONSE_RECORD_BYTES) + (1 + 1 + 4 + 73 + 1 + 1 + 4 + RESPONSE_RECORD_BYTES);

// RFC-0009 §15.5(2). GC2CRT03 carries a source id and a RateClock
// reservation, but no authenticated Assignment purpose/outpoint, DAA
// settlement start or profile progress bound joining the two clocks.
// A signed amount alone must not authorize that combined contract.
// Generic accounting can still read and itemize Assignment receivables.
fn check_settlement_bindings(sources: &[Source]) -> io::Result<()> {
    if sources.iter().any(|s| s.asset == settlement::Asset::Assignment) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "GC2CRT03 lacks a bound from the Court lock to the Assignment settlement start",
        ));
    }
    // The EXEC reservation has its own one-time allowance return. It
    // cannot authenticate an external issued coin. GC2CRT03 has no
    // opening for the original outpoint, success lock and maturity cut,
    // so a signed arithmetic split cannot be accepted as a real burn.
    if sources.iter().any(|s| s.asset == settlement::Asset::IssuedSuccess) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "GC2CRT03 lacks the original issued reward outpoint and maturity binding",
        ));
    }
    Ok(())
}

fn response_room(l: Limits) -> io::Result<()> {
    if l.history_bytes()?.checked_add(RESPONSE_HISTORY_BYTES).is_none_or(|n| n > l.reserved_history) {
        return Err(invalid());
    }
    Ok(())
}

// Called after Calendar::check. A calendar ceiling is not a reservation.
// Count the same signed booking once, including at both endpoints. A
// handoff may change the booking set without reducing retained bytes.
fn history_cover(l: Limits, bookings: &[Booking]) -> io::Result<()> {
    let mut seen = BTreeSet::new();
    let mut changes = BTreeMap::<u64, i128>::new();
    changes.insert(l.exec_ms, 0);
    let last = l.custody_until_ms();
    for b in bookings {
        if b.end < l.exec_ms || b.start > last || !seen.insert(b.id) {
            continue;
        }
        let bytes = i128::from(b.remaining[7]);
        *changes.entry(b.start.max(l.exec_ms)).or_default() += bytes;
        if b.end < last {
            *changes.entry(b.end + 1).or_default() -= bytes;
        }
    }
    let mut held = 0i128;
    for delta in changes.into_values() {
        held += delta;
        if held < i128::from(l.reserved_history) {
            return Err(invalid());
        }
    }
    Ok(())
}

impl Contract {
    pub fn id(&self) -> io::Result<Hash64> {
        hash(TAG, self)
    }
    fn check(&self, profile: Hash64, at: u64, row: &ExecRegistration<'_>, entry: &Release) -> io::Result<()> {
        let a = entry.activation;
        let s = self.scope;
        let inner = row.gc2_terms.ok_or_else(invalid)?;
        self.limits.check()?;
        let l = self.limits;
        response_room(l)?;
        if row.fast_final.is_some()
            // The ordinary fault fold cannot collect signer positions or
            // retain a fault receipt without the original fault stock.
            || !crate::palw_gc2::registration::funds_court_fault(inner.version)
            || !row.ticket_qualified_panel
            || row.local_evidence_policy.is_none_or(|p| !p.valid())
            || row.split_filing_policy != Some(l.parts)
            || row.open_daa < a.from_daa
            || at < a.from_daa
            || profile != a.profile
            || !nonzero(&[
                s.input,
                s.violations,
                s.verifier,
                s.manifest,
                s.suppliers,
                self.service,
                self.g14_publication,
                self.economic_publication,
            ])
            || (s.network, s.genesis, s.profile, s.rules) != (a.network, a.genesis, a.profile, a.rules)
            || s.contract != inner.original_contract
            || s.input != inner.input_generator
            || s.job != row.job
            || self.notice != entry.bounds
            || hash(TAG, &self.failure)? != s.failure_plan
            || hash(TAG, &self.sources)? != s.funding
            || hash(TAG, &(&self.calendar, &self.reservations))? != s.reservation
            || self.g14_publication == self.economic_publication
        {
            return Err(invalid());
        }
        self.failure.check(&self.sources)?;
        check_settlement_bindings(&self.sources)?;
        self.notice.maximum(a.max_notice_bytes)?;
        self.calendar.check(&self.reservations)?;
        history_cover(l, &self.reservations)?;
        let tail = l.publication_ms.checked_add(NOTICE).ok_or_else(invalid)?;
        let end = tail.checked_add(l.upload_span()?).and_then(|n| n.checked_add(JUDGMENT + INCLUSION)).ok_or_else(invalid)?;
        if self.calendar.intervals.first().is_none_or(|w| w.0 > l.exec_ms)
            || self.calendar.intervals.last().is_none_or(|w| w.1 < l.custody_until_ms())
            || self.calendar.total[7] < l.reserved_history
            || self.calendar.total[0] < u64::from(l.parts.cases_per_claim)
            || self.calendar.total[1] < l.cases()?
            || self.calendar.total.contains(&0)
            || [self.g14_publication, self.economic_publication, self.service].into_iter().any(|id| {
                let through = if id == self.service { l.lease_until_ms } else { end };
                !self.reservations.iter().any(|b| b.id == id && b.start <= l.exec_ms && b.end >= through && !b.remaining[2..].contains(&0))
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}
#[derive(BorshDeserialize, BorshSerialize)]
pub struct Signed {
    pub contract: Contract,
    pub approvals: Vec<Approval>,
}

pub fn split(bytes: &[u8]) -> io::Result<Option<(&[u8], &[u8])>> {
    let Some(mut data) = bytes.strip_prefix(TAG) else { return Ok(None) };
    let len = u32::deserialize(&mut data)? as usize;
    let (inner, body) = data.split_at_checked(len).ok_or_else(invalid)?;
    if !inner.starts_with(super::super::registration::CONTEXT_DOMAIN) || body.is_empty() {
        return Err(invalid());
    }
    Ok(Some((inner, body)))
}
pub fn envelope(inner: &[u8], body: &Signed) -> io::Result<Vec<u8>> {
    if !inner.starts_with(super::super::registration::CONTEXT_DOMAIN)
        || super::super::registration::split_wrapper(inner).map_err(|_| invalid())?.is_none()
    {
        return Err(invalid());
    }
    // The enclosing TB1 close retains its original u16 context width.
    let size =
        (TAG.len() + 4).checked_add(inner.len()).and_then(|n| n.checked_add(borsh::object_length(body).ok()?)).ok_or_else(invalid)?;
    u16::try_from(size).map_err(|_| invalid())?;
    let n = u32::try_from(inner.len()).map_err(|_| invalid())?;
    Ok([TAG.as_slice(), &n.to_le_bytes(), inner, &borsh::to_vec(body)?].concat())
}
/// All proposed EXEC registrations share the actual parent clock and calendar.
/// Existing funded obligations remain independent of signer ordering in a close.
#[derive(Default)]
pub(crate) struct Close {
    calendar: Option<Calendar>,
    reservations: Vec<Booking>,
    sources: BTreeSet<Hash64>,
}
impl Close {
    pub(crate) fn has_registrations(&self) -> bool {
        self.calendar.is_some()
    }
    pub(crate) fn include(
        &mut self,
        parent: &crate::palw_state_v2::PalwChainStateV2,
        parent_hash: Hash64,
        profile: Gc2Profile,
        daa: u64,
        row: &ExecRegistration<'_>,
    ) -> io::Result<()> {
        let Some(contract) = admit(profile, row, daa)? else {
            return Ok(());
        };
        let at = parent.last_point().ok_or_else(invalid)?;
        let clock = parent.selected_rate_clock_ms()?.ok_or_else(invalid)?;
        if at.block != parent_hash
            || at.daa_score > daa
            || clock > contract.limits.exec_ms
            || self.calendar.as_ref().is_some_and(|old| old != &contract.calendar)
            || contract.sources.iter().any(|s| self.sources.contains(&s.id))
            || contract.reservations.iter().any(|b| self.reservations.iter().any(|old| b.id == old.id))
        {
            return Err(invalid());
        }
        parent.check_gc2_court_capacity_v3(&self.reservations, &contract)?;
        self.sources.extend(contract.sources.iter().map(|s| s.id));
        self.reservations.extend(contract.reservations);
        self.calendar = Some(contract.calendar);
        Ok(())
    }
}

pub fn admit(profile: Gc2Profile, row: &ExecRegistration<'_>, daa: u64) -> io::Result<Option<Contract>> {
    if row.fast_final.is_some() {
        return if row.court_v3.is_none() { Ok(None) } else { Err(invalid()) };
    }
    let Some(entry) = release(profile, daa)? else {
        return if row.court_v3.is_none() { Ok(None) } else { Err(invalid()) };
    };
    open_signed(profile.id(), row, daa, entry, None).map(Some)
}

fn open_signed(
    profile: Hash64,
    row: &ExecRegistration<'_>,
    daa: u64,
    entry: &Release,
    reservation: Option<crate::pq_accounts::auth_limits::rechecks::ReservedGrant>,
) -> io::Result<Contract> {
    let raw = row.court_v3.ok_or_else(invalid)?;
    if raw.len() > entry.context_limit as usize {
        return Err(invalid());
    }
    let signed: Signed = borsh::from_slice(raw)?;
    if borsh::to_vec(&signed)?.as_slice() != raw {
        return Err(invalid());
    }
    signed.contract.check(profile, daa, row, entry)?;
    let keys: BTreeMap<_, _> = entry.signer_keys.iter().map(|(id, key)| (*id, key.to_vec())).collect();
    if keys.len() != entry.signer_keys.len() || signed.contract.sources.iter().any(|source| !keys.contains_key(&source.owner)) {
        return Err(invalid());
    }
    upload::authorize_grant(&signed.contract, &keys, &signed.approvals, reservation)?;
    Ok(signed.contract)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_admission_and_reopen_require_release_after_bootstrap_even_at_equal_clocks() {
        check_activation_order(40, 41, 41, 41).unwrap();
        check_activation_order(40, 41, 45, 52).unwrap();
        for (activation, release, registered) in [(40, 41, 42), (41, 40, 42), (42, 41, 50), (41, 43, 42)] {
            assert!(check_activation_order(40, activation, release, registered).is_err());
        }
    }

    #[test]
    fn stored_grant_rechecks_bound_every_vector_before_decode() {
        use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN as KEY, MLDSA87_SIGNATURE_LEN as SIG};
        let grant = Registered {
            block: Hash64::from_u64_word(2),
            parent: Hash64::from_u64_word(1),
            accepted_daa: 42,
            slot: 5,
            context: vec![7; 21],
            owner: vec![0; SIG],
            funder: vec![0; KEY],
            consent: vec![0; SIG],
        };
        let raw = borsh::to_vec(&grant).unwrap();
        assert_eq!(Registered::stored_context(&raw).unwrap(), grant.context.as_slice());
        let mut offset = 2 * 64 + 2 * 8;
        for field in [&grant.context, &grant.owner, &grant.funder, &grant.consent] {
            assert!(Registered::stored_context(&raw[..offset + 3]).is_err());
            let mut changed = raw.clone();
            changed[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(Registered::stored_context(&changed).is_err());
            offset += 4 + field.len();
        }
        let mut tail = raw.clone();
        tail.push(1);
        assert!(Registered::stored_context(&tail).is_err());
        assert!(Registered::stored_context(&raw[..raw.len() - 1]).is_err());
    }

    #[test]
    fn original_response_room_reserves_the_exact_native_row_and_undo_before_admission() {
        let mut limits = Limits {
            exec_ms: 100,
            latest_g14_ms: 200,
            publication_ms: 300,
            lock_ms: 30_000_000,
            protected_until_ms: 31_000_000,
            lease_until_ms: 31_000_000,
            retained_until_ms: 31_000_000,
            parts: SplitFilingPolicy { from_daa: 5, cases_per_claim: 1, witness_bytes: 60, chunk_bytes: 20, min_fee_per_part: 5 },
            case_receipt_bytes: 100,
            live_case_bytes: 200,
            body_and_undo_bytes: 100,
            reserved_history: 0,
        };
        limits.reserved_history = limits.history_bytes().unwrap() + RESPONSE_HISTORY_BYTES;
        response_room(limits).unwrap();
        check_history_handoffs(limits);
        limits.reserved_history -= 1;
        assert!(response_room(limits).is_err());
        limits.case_receipt_bytes = u64::MAX;
        assert!(response_room(limits).is_err());
    }

    fn check_history_handoffs(mut limits: Limits) {
        limits.retained_until_ms = u64::MAX;
        let bound = limits.reserved_history;
        let booking = |id, start, end, bytes| Booking { id: Hash64::from_u64_word(id), start, end, remaining: [bytes; 9] };
        let old = booking(1, limits.exec_ms, limits.protected_until_ms, bound);
        let mut next = booking(2, old.end + 1, u64::MAX, bound);
        history_cover(limits, &[old.clone(), next.clone()]).unwrap();
        next.start += 1;
        assert!(history_cover(limits, &[old.clone(), next.clone()]).is_err());
        next.start -= 1;
        next.remaining[7] -= 1;
        assert!(history_cover(limits, &[old.clone(), next.clone(), next.clone()]).is_err());
        let extra = booking(3, next.start, next.end, 1);
        history_cover(limits, &[old, next, extra]).unwrap();
    }

    #[test]
    fn signed_assignment_credit_does_not_prove_a_daa_settlement_window() {
        use settlement::{Asset, Prior};
        let h = Hash64::from_u64_word;
        let service = Source {
            id: h(1), owner: h(2), currency: h(3), asset: Asset::Service, opening: 10,
            recipient: h(4), refund: h(5), burn: h(6), cap: 12,
        };
        let assignment = Source { id: h(7), asset: Asset::Assignment, ..service };
        check_settlement_bindings(&[service]).unwrap();
        assert!(check_settlement_bindings(&[service, assignment]).is_err());
        let credit = assignment.close(Prior { paid: 4, ..Default::default() }).unwrap();
        assert_eq!(credit.refund_credit, 6);
        assert_eq!(credit.service_credit, 0);
    }

    #[test]
    fn signed_success_amount_is_not_an_immature_coin_even_beside_an_equal_allowance() {
        use settlement::{Asset, Prior};
        let h = Hash64::from_u64_word;
        let slot = Source {
            id: h(1), owner: h(2), currency: h(3), asset: Asset::Unissued, opening: 10,
            recipient: h(4), refund: h(5), burn: h(6), cap: 12,
        };
        let coin = Source { id: h(7), asset: Asset::IssuedSuccess, ..slot };
        let plan = Plan { variants: std::array::from_fn(|_| vec![slot, coin]) };
        plan.check(&[slot, coin]).unwrap();
        // Keep the historical accounting projection readable. No UTXO
        // permission follows from the source id, amount or owner.
        let release = slot.close(Prior::default()).unwrap();
        assert_eq!((release.release_allowance, release.burn), (10, 0));
        let debit = coin.close(Prior { burned: 3, ..Default::default() }).unwrap();
        assert_eq!((debit.release_allowance, debit.burn), (0, 7));
        check_settlement_bindings(&[slot]).unwrap();
        for variant in &plan.variants {
            assert!(check_settlement_bindings(variant).is_err());
        }
        assert!(check_settlement_bindings(&[coin]).is_err());
    }

    #[test]
    fn historical_registration_cannot_supply_a_missing_or_nested_court_signature() {
        let inner = super::super::super::registration::CONTEXT_DOMAIN;
        assert!(split(inner).unwrap().is_none());
        assert!(split(TAG).is_err());
        let len = (inner.len() as u32).to_le_bytes();
        assert!(split(&[TAG.as_slice(), &len, inner].concat()).is_err());
        let raw = [TAG.as_slice(), &len, inner, &[1]].concat();
        let (original, body) = split(&raw).unwrap().unwrap();
        assert_eq!(original, inner);
        assert!(borsh::from_slice::<Signed>(body).is_err());
        let wrapped = [TAG.as_slice(), &(raw.len() as u32).to_le_bytes(), &raw, &[1]].concat();
        assert!(split(&wrapped).is_err());
    }
}

/// Retained selected input, never consumed as a peer instruction. Both
/// signatures refer to the same authenticated key and numbered close slot.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Registered {
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) accepted_daa: u64,
    pub(crate) slot: u64,
    pub(crate) context: Vec<u8>,
    pub(crate) owner: Vec<u8>,
    pub(crate) funder: Vec<u8>,
    pub(crate) consent: Vec<u8>,
}

crate::palw_native_resource_v1::native_struct!(Registered; block, parent, accepted_daa, slot, context, owner, funder, consent);
impl Registered {
    pub(crate) fn capture(
        block: &crate::block::Block,
        receipt: &crate::palw_tb1::moe2_exec_close::Moe2ExecCloseReceipt,
        preparation: &crate::palw_state_v2::PalwChainStateV2,
    ) -> io::Result<BTreeMap<u64, Self>> {
        let mut out = BTreeMap::new();
        crate::palw_tb1::exec_close_carrier::ExecCloseCarrier::visit_accepted_registration_bytes_v1(
            block,
            receipt,
            |slot, _, row, context, owner, consent| {
                if row.court_v3.is_none() {
                    return Ok(());
                }
                let funder = &preparation.bond(&row.quote.ok_or_else(invalid)?.funding_bond).ok_or_else(invalid)?.pubkey;
                let item = Self {
                    block: block.hash(),
                    parent: receipt.selected_parent(),
                    accepted_daa: block.header.daa_score,
                    slot,
                    context: context.to_vec(),
                    owner: owner.to_vec(),
                    funder: funder.to_vec(),
                    consent: consent.ok_or_else(invalid)?.to_vec(),
                };
                if out.insert(slot, item).is_some() {
                    return Err(invalid());
                }
                Ok(())
            },
        )?;
        if out.is_empty() {
            return Err(invalid());
        }
        Ok(out)
    }
    // Borrow the existing Borsh row. Never let an untrusted vector length
    // drive allocation before all lengths and the approval count are known.
    pub(crate) fn stored_context(mut raw: &[u8]) -> io::Result<&[u8]> {
        use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN as KEY, MLDSA87_SIGNATURE_LEN as SIG};
        fn field<'a>(raw: &mut &'a [u8]) -> io::Result<&'a [u8]> {
            let length = u32::deserialize(raw)? as usize;
            let (bytes, tail) = (*raw).split_at_checked(length).ok_or_else(invalid)?;
            *raw = tail;
            Ok(bytes)
        }
        <(Hash64, Hash64, u64, u64)>::deserialize(&mut raw)?;
        let context = field(&mut raw)?;
        if context.len() > usize::from(u16::MAX)
            || field(&mut raw)?.len() != SIG
            || field(&mut raw)?.len() != KEY
            || field(&mut raw)?.len() != SIG
            || !raw.is_empty()
        {
            return Err(invalid());
        }
        Ok(context)
    }

    pub(crate) fn reopen_stored(
        raw: &[u8],
    ) -> io::Result<(Self, crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot, Contract, Hash64)> {
        let context = Self::stored_context(raw)?;
        let reservation = crate::pq_accounts::auth_limits::rechecks::registered(context)?;
        let reg: Self = borsh::from_slice(raw)?;
        if reg.context.as_slice() != context {
            return Err(invalid());
        }
        let (slot, contract, preparation) = reg.reopen_reserved(reservation)?;
        Ok((reg, slot, contract, preparation))
    }

    pub(crate) fn reopen(&self) -> io::Result<(crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot, Contract, Hash64)> {
        self.reopen_reserved(crate::pq_accounts::auth_limits::rechecks::registered(&self.context)?)
    }

    fn reopen_reserved(
        &self,
        reservation: crate::pq_accounts::auth_limits::rechecks::ReservedGrant,
    ) -> io::Result<(crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot, Contract, Hash64)> {
        use crate::{palw_model_market_v1::moe2::settlement::Moe2ExecSlot, palw_tb1::exec_registration::verify_quote_consent};
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
        let signature =
            |bytes: &[u8]| -> io::Result<MLDSA87Signature> { Ok(MLDSA87Signature::new(bytes.try_into().map_err(|_| invalid())?)) };
        if self.context.len() > usize::from(u16::MAX) || !nonzero(&[self.parent, self.block]) || self.parent == self.block {
            return Err(invalid());
        }
        let (row, key) = ExecRegistration::verify(&self.context, &signature(&self.owner)?).map_err(|_| invalid())?;
        let terms = row.gc2_terms.ok_or_else(invalid)?;
        let release = by_id(terms.protocol_profile, self.accepted_daa)?.ok_or_else(invalid)?;
        let contract = open_signed(terms.protocol_profile, &row, self.accepted_daa, release, Some(reservation))?;
        let slot = Moe2ExecSlot {
            registration: key,
            slot: self.slot,
            close: self.block,
            close_daa: self.accepted_daa,
            quote: row.quote.ok_or_else(invalid)?,
        };
        verify_quote_consent(key, self.slot, Moe2ExecSlot::consent_ref(key, self.slot), &self.funder, &signature(&self.consent)?)
            .map_err(|_| invalid())?;
        Ok((slot, contract, row.preparation))
    }
}
