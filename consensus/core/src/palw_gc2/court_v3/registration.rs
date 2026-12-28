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

pub fn release(profile: Gc2Profile, daa: u64) -> io::Result<Option<&'static Release>> {
    let mut matching = RELEASES.iter().filter(|r| r.activation.profile == profile.id() && daa >= r.activation.from_daa);
    let Some(entry) = matching.next() else { return Ok(None) };
    let a = entry.activation;
    let m = profile.manifest();
    if matching.next().is_some()
        || !nonzero(&[a.network, a.genesis, a.profile, a.rules, a.checkpoint])
        || (m.network, m.genesis) != (a.network, a.genesis)
        || m.version != 2
        || !profile.active_at(a.from_daa)
        || profile.minimal_activation_at(daa).is_some()
        || profile.public_minimal_activation_at(daa).is_some()
        || entry.context_limit == 0
        || entry.signer_keys.is_empty()
    {
        return Err(invalid());
    }
    entry.bounds.maximum(a.max_notice_bytes)?;
    Ok(Some(entry))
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
impl Contract {
    pub fn id(&self) -> io::Result<Hash64> {
        hash(TAG, self)
    }
    pub fn check(&self, profile: Gc2Profile, at: u64, row: &ExecRegistration<'_>, entry: &Release) -> io::Result<()> {
        let a = entry.activation;
        let s = self.scope;
        let inner = row.gc2_terms.ok_or_else(invalid)?;
        self.limits.check()?;
        let l = self.limits;
        if row.fast_final.is_some()
            || !row.ticket_qualified_panel
            || row.split_filing_policy != Some(l.parts)
            || row.open_daa < a.from_daa
            || at < a.from_daa
            || profile.id() != a.profile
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
        self.notice.maximum(a.max_notice_bytes)?;
        self.calendar.check(&self.reservations)?;
        let tail = l.publication_ms.checked_add(NOTICE).ok_or_else(invalid)?;
        let end = tail.checked_add(l.upload_span()?).and_then(|n| n.checked_add(JUDGMENT + INCLUSION)).ok_or_else(invalid)?;
        if self.calendar.intervals.first().is_none_or(|w| w.0 > l.exec_ms)
            || self.calendar.intervals.last().is_none_or(|w| w.1 < l.protected_until_ms)
            || self.calendar.total[7] < l.reserved_history
            || self.calendar.total[0] < u64::from(l.parts.cases_per_claim)
            || self.calendar.total[1] < l.cases()?
            || self.calendar.total.contains(&0)
            || [self.g14_publication, self.economic_publication, self.service].into_iter().any(|id| {
                !self.reservations.iter().any(|b| b.id == id && b.start <= l.exec_ms && b.end >= end && !b.remaining[2..].contains(&0))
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
        contract.calendar.check(self.reservations.iter().chain(&contract.reservations))?;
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
    if keys.len() != entry.signer_keys.len() {
        return Err(invalid());
    }
    upload::authorize(&signed.contract, &keys, &signed.approvals)?;
    Ok(Some(signed.contract))
}

#[cfg(test)]
mod tests {
    use super::*;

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
