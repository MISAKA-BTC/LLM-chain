//! Two separate T12 ROLE mandates may share a daemon, never a
//! signing identity, reservation, or local listener.
use super::*;
use kaspa_consensus_core::tx::TransactionOutpoint;
use std::collections::HashSet;

struct Candidate<'a> {
    chain: (Hash64, Hash64),
    keys: [Hash64; 6],
    routes: &'a CommonPeers,
    sources: HashSet<TransactionOutpoint>,
}

impl Candidate<'_> {
    fn check_pair(&self, other: &Self) -> io::Result<()> {
        for c in [self, other] {
            c.routes.check_standby(c.keys[1])?;
            if c.routes.legacy_journal_slot.is_some()
                || c.routes.endpoints.get(&c.keys[1]) != Some(&c.routes.listen)
                || c.keys.contains(&Hash64::default())
                // The owner may fund its own mandate under a separate fee signature.
                // No other intra-mandate key reuse is valid.
                || c.keys[..5].iter().collect::<HashSet<_>>().len() != 5
                || c.keys[1..5].contains(&c.keys[5])
                || c.sources.is_empty()
            {
                return Err(io::Error::other("incomplete public TB1 candidate"));
            }
        }
        if self.chain != other.chain
            || self.routes.endpoints != other.routes.endpoints
            || self.routes.listen == other.routes.listen
            || self.keys.iter().any(|key| other.keys.contains(key))
            || !self.sources.is_disjoint(&other.sources)
        {
            return Err(io::Error::other("candidate lineage, routing, identities or fee inputs conflict"));
        }
        Ok(())
    }
}
impl Exchange {
    fn candidate(&self) -> io::Result<Candidate<'_>> {
        let Settings::Follow(routes) = &self.settings else {
            return Err(io::Error::other("T12 standby needs rotating peers"));
        };
        if self.deferred_duty.is_some()
            || self.additional_successor.is_some()
            || self.fast_cycle.is_some()
            || self.minimal_review.is_some()
            || self.resident_mining.is_some()
        {
            return Err(io::Error::other("T12 standby requires dedicated common-duty custody"));
        }
        let duty = self.duty_keys.as_ref().ok_or_else(|| io::Error::other("missing T12 mandate"))?;
        let (id, assignment, authority) = duty.initial_fee_scope();
        let [owner, worker, exec, panel, role] = duty.t12_standby_keys()?;
        let (payer, sources) = self.fees.as_ref().ok_or_else(|| io::Error::other("missing T12 fee grant"))?.t12_standby_policy(id)?;
        Ok(Candidate { chain: (assignment, authority), keys: [owner, worker, exec, panel, role, payer], routes, sources })
    }
    pub(in crate::palw_tb1_holder) fn check_pair(&self, other: &Self) -> io::Result<()> {
        self.candidate()?.check_pair(&other.candidate()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn peers(n: u16) -> CommonPeers {
        let address = |i| SocketAddr::from(([127, 0, 0, 1], 18000 + i));
        CommonPeers {
            listen: address(n),
            legacy_journal_slot: None,
            endpoints: (0u16..8).map(|k| (id(u64::from(k) * 6 + 2), address(k))).collect(),
        }
    }
    fn row(n: u64, r: &CommonPeers) -> Candidate<'_> {
        Candidate {
            chain: (id(90), id(91)),
            keys: std::array::from_fn(|i| id(6 * n + 1 + i as u64)),
            routes: r,
            sources: HashSet::from([TransactionOutpoint::new(id(80), n as u32)]),
        }
    }
    #[test]
    fn owner_funding_is_local_to_one_mandate_and_never_shared_across_candidates() {
        let (a, b) = (peers(0), peers(1));
        let mut first = row(0, &a);
        let mut second = row(1, &b);
        first.keys[5] = first.keys[0];
        first.check_pair(&second).unwrap();
        second.keys[5] = second.keys[0];
        first.check_pair(&second).unwrap();
        second.keys[5] = first.keys[0];
        assert!(first.check_pair(&second).is_err());
        for i in 1..5 {
            second.keys[5] = second.keys[i];
            assert!(first.check_pair(&second).is_err());
        }
    }
    #[test]
    fn standby_only_accepts_two_distinct_mandates_and_consistent_routes() {
        let (a, b) = (peers(0), peers(1));
        let first = row(0, &a);
        first.check_pair(&row(1, &b)).unwrap();
        for i in 0..6 {
            let mut second = row(1, &b);
            second.keys[i] = first.keys[(i + 2) % 6];
            assert!(first.check_pair(&second).is_err());
        }
        let mut other = row(1, &b);
        other.sources.extend(&first.sources);
        assert!(first.check_pair(&other).is_err());
        let mut other = row(1, &b);
        other.chain.1 = id(77);
        assert!(first.check_pair(&other).is_err());
        let mut bad = peers(1);
        bad.endpoints.remove(&id(44));
        assert!(first.check_pair(&row(1, &bad)).is_err());
        assert!(first.check_pair(&row(1, &a)).is_err());
    }
}
