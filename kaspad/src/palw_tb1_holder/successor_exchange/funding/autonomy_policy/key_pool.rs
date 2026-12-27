//! Dedicated preexisting payer roots for elected seat keys. Reserving a root
//! never authorizes a spend. Only the ordinary native KEY path can open it.
use super::*;
use kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id;
use misaka_palw_remote::tb1_exposure::resident_authority::{
    authority_id,
    duty_keys::{DUTY_KEY_POLICY_FILE, SignedDutyKeyPolicyV1},
    enrollment::{FILE, Mandate, ROLES},
};

const PIN: &str = "role-intent-key-pool-v1";
#[derive(Default)]
pub(super) struct Pool {
    authority: Option<(Hash64, Hash64)>,
    relay: bool,
    pub(super) enrollments: BTreeMap<Hash64, Hash64>,
    entries: Vec<(u16, Hash64, TransactionOutpoint)>,
}

impl Pool {
    #[cfg(test)]
    pub(super) fn fixture(root: &Path, join: Hash64, key: Hash64, point: TransactionOutpoint) -> Self {
        let grant = Hash64::from_u64_word(101);
        super::super::super::retain_once(root, PIN, grant.as_byte_slice()).unwrap();
        Self {
            authority: Some((grant, Hash64::from_u64_word(102))),
            relay: false,
            entries: vec![(1, key, point)],
            enrollments: BTreeMap::from([(join, key)]),
        }
    }

    pub(super) fn open(
        root: &Path,
        id: Hash64,
        payer: &ml_dsa_87::MLDSA87VerificationKey,
        terms: &AutonomousOperationPolicyV1,
        continuation: Option<&continuation::Grant>,
    ) -> io::Result<Self> {
        let pin = bounded_packet(&root.join(PIN), 64)?;
        let Some(raw) = bounded_packet(&root.join(FILE), 65536)? else {
            if pin.is_some() {
                return Err(invalid("missing authority for dedicated ROLE inputs"));
            }
            return Ok(Self::default());
        };
        let grant: Mandate = serde_json::from_slice(&raw)?;
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(
            &bounded_packet(&root.join(DUTY_KEY_POLICY_FILE), 65536)?.ok_or_else(|| invalid("missing enrollment duty authority"))?,
        )?;
        signed.verify()?;
        grant.scope(&signed.terms)?;
        let key = grant.id()?;
        let sources = &terms.authorized_sources;
        let relay = grant.relay_key_fee_cap_sompi.is_some();
        if relay {
            check_relay_terms(&grant, terms, continuation)?;
        }
        if grant.fee_policy != id
            || grant.payer != mldsa87_key_id(payer.as_slice())
            || grant.key_inputs.iter().any(|p| !sources.contains(p))
            || grant.key_inputs.len() >= sources.len()
            || pin.as_ref().is_some_and(|p| p.as_slice() != key.as_byte_slice())
        {
            return Err(invalid("dedicated ROLE inputs must be a strict subset of the original approved payer roots"));
        }
        for role in ROLES {
            grant.verify(
                role,
                &bounded_packet(&root.join(format!("role-intent-{role}.approval")), 2592 + 4627)?
                    .ok_or_else(|| invalid("missing dedicated ROLE source approval"))?,
            )?;
        }
        let entries = (grant.first_successor..=grant.last_successor)
            .zip(&grant.key_inputs)
            .map(|(generation, p)| {
                let action = authority_id(b"MISAKA/TB1/resident-enrollment/key-payment/v1", &borsh::to_vec(&(key, generation))?);
                Ok((generation, action, *p))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut enrollments = BTreeMap::new();
        for &(generation, action, _) in &entries {
            let join = super::super::action_id(terms.genesis, key, &format!("role-intent-{generation}"))?;
            if join == action || enrollments.insert(join, action).is_some() {
                return Err(invalid("ambiguous enrollment payment identity"));
            }
        }
        Ok(Self { authority: Some((key, grant.duty_policy)), relay, entries, enrollments })
    }

    pub(super) fn check_pin(&self, root: &Path) -> io::Result<()> {
        let stored = bounded_packet(&root.join(PIN), 64)?;
        if stored.as_deref() != self.authority.as_ref().map(|(key, _)| key.as_byte_slice().as_slice()) {
            return Err(invalid("dedicated ROLE payer pool changed, reopen the pinned policy"));
        }
        Ok(())
    }
    pub(super) fn is_key_action(&self, action: Hash64) -> bool {
        self.entries.iter().any(|(_, a, _)| *a == action)
    }
    pub(super) fn permits(&self, action: Hash64, point: TransactionOutpoint) -> bool {
        // Both implications matter: a key must not select another input and
        // other payers must not fall through to a protected key input.
        self.entries.iter().all(|(_, a, p)| (*a == action) == (*p == point))
    }
}

fn check_relay_terms(grant: &Mandate, terms: &AutonomousOperationPolicyV1, child: Option<&continuation::Grant>) -> io::Result<()> {
    let cap = grant.relay_key_fee_cap_sompi.ok_or_else(|| invalid("relay not approved"))?;
    if grant.relay_continuation != child.map(|c| c.relay_scope())
        || child.is_some_and(|c| {
            c.terms.duty_policy != grant.duty_policy
                || grant.expires_daa <= c.terms.not_before_daa
                || grant.expires_daa > c.terms.expires_daa
        })
        || grant.expires_daa > terms.expires_daa
        || grant.expires_daa <= terms.not_before_daa
        || cap > terms.maximum_fee_per_action_sompi
        || grant.key_inputs.iter().any(|p| !terms.authorized_sources.contains(p))
    {
        return Err(invalid("relay scope differs from approved payer window, continuation, inputs or fees"));
    }
    Ok(())
}

// Only public, verified payer material. No reservation writer, no payer key.
pub(in crate::palw_tb1_holder) struct RelayPayment {
    parent: Hash64,
    child: Option<continuation::Grant>,
    start: u64,
    end: u64,
}

impl RelayPayment {
    pub(in crate::palw_tb1_holder) fn open(
        root: &Path,
        params: &kaspa_consensus_core::config::params::Params,
        payer: &ml_dsa_87::MLDSA87VerificationKey,
        grant: &Mandate,
    ) -> io::Result<Self> {
        let raw =
            bounded_packet(&root.join(journal::POLICY), MAX_POLICY_BYTES)?.ok_or_else(|| invalid("missing relay payer authority"))?;
        let (terms, id, _) = verified_payer(&raw, params.genesis.hash, payer)?;
        if id != grant.fee_policy {
            return Err(invalid("wrong KEY relay payer mandate"));
        }
        terms.check_params(params)?;
        let child = continuation::Grant::open(root, id, &terms, &raw, payer)?;
        check_relay_terms(grant, &terms, child.as_ref())?;
        Ok(Self { parent: digest(&raw), child, start: terms.not_before_daa, end: terms.expires_daa })
    }
    pub(in crate::palw_tb1_holder) fn enabled(&self, root: &Path, daa: u64) -> io::Result<bool> {
        if !(self.start..self.end).contains(&daa) {
            return Ok(false);
        }
        if let Some(c) = &self.child {
            c.active()?;
            c.window(daa)?;
        } else {
            continuation::Grant::check_absent(root)?;
        }
        Ok(bounded_packet(&root.join(journal::POLICY), MAX_POLICY_BYTES)?.is_some_and(|raw| digest(&raw) == self.parent))
    }
}

impl Policy {
    pub(super) fn restore_relay_projections(&self, root: &Path, payer: &ml_dsa_87::MLDSA87VerificationKey) -> io::Result<()> {
        let pool = &self.journal.key_pool;
        if !pool.relay {
            return Ok(());
        }
        let (grant, worker) = pool.authority.ok_or_else(|| invalid("missing KEY pool authority"))?;
        for &(generation, action, point) in &pool.entries {
            super::super::action_journal::relay::restore(
                root,
                action,
                self.reservations.get(&action),
                payer,
                &self.terms,
                grant,
                worker,
                generation,
                point,
            )?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn relay_reservation(
        &self,
        root: &Path,
        action: Hash64,
        point: TransactionOutpoint,
        binding: &[u8],
        daa: u64,
    ) -> io::Result<Hash64> {
        let pool = &self.journal.key_pool;
        let row = self.reservations.get(&action).ok_or_else(|| invalid("missing KEY relay reservation"))?;
        if !pool.relay
            || !pool.is_key_action(action)
            || !pool.permits(action, point)
            || row.binding != digest(binding)
            || row.sources != [point]
            || row.source_class != SourceClass::SpendableNative
            || !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa)
        {
            return Err(invalid("KEY relay differs from its original payer scope"));
        }
        let _guard = self.journal.acquire(root)?;
        self.journal.check(root, self.id, std::slice::from_ref(row))?;
        self.check_continuation_action(action, daa)?;
        if let Some(child) = &self.continuation {
            child.recheck(row)?
        } else {
            continuation::Grant::check_absent(root)?
        }
        pool.authority.map(|a| a.0).ok_or_else(|| invalid("missing KEY relay approval"))
    }

    // A preapproved root remains dedicated before JOIN, after an election
    // and across restoration. Relay permission only controls retransmission.
    pub(in crate::palw_tb1_holder) fn dedicated_key_inputs(&self) -> impl Iterator<Item = TransactionOutpoint> + '_ {
        self.journal.key_pool.entries.iter().map(|(_, _, point)| *point)
    }

    pub(in crate::palw_tb1_holder) fn dedicated_key_input(&self, point: TransactionOutpoint) -> bool {
        self.dedicated_key_inputs().any(|p| p == point)
    }

    pub(in crate::palw_tb1_holder) fn relay_input(&self, point: TransactionOutpoint) -> bool {
        self.journal.key_pool.relay && self.dedicated_key_input(point)
    }

    pub(in crate::palw_tb1_holder) fn check_key_pool(
        &self,
        root: &Path,
        split: bool,
        named: &HashSet<TransactionOutpoint>,
        duties: &HashSet<Hash64>,
    ) -> io::Result<()> {
        let pool = &self.journal.key_pool;
        if pool.authority.is_some_and(|(_, worker)| !duties.contains(&worker))
            || pool.entries.iter().any(|(_, _, point)| named.contains(point))
        {
            return Err(invalid("enrollment inputs overlap named duties or lack a resident duty token"));
        }
        if let Some((key, _)) = pool.authority {
            for (_, _, point) in &pool.entries {
                if !self.key_root_allowed(*point, split)? {
                    return Err(invalid("dedicated ROLE input is outside the successor lane"));
                }
            }
            // Finish validating the existing reservation journal and payer
            // layout before pinning a new authority. Reject a raced append.
            let _guard = self.journal.acquire(root)?;
            if root.join(format!("autonomous-reservation-{}-{}", self.id, self.reservations.len())).try_exists()? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.check_pending_pin(root)?;
            super::super::super::retain_once(root, PIN, key.as_byte_slice())?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn check_enrollment_send(
        &self,
        root: &Path,
        tx: &kaspa_consensus_core::tx::Transaction,
        daa: u64,
    ) -> io::Result<bool> {
        let Some((id, _)) = self.journal.key_pool.authority else { return Ok(false) };
        let [input] = tx.inputs.as_slice() else { return Err(invalid("unexpected enrollment inputs")) };
        let Some(row) = self.reservations.values().find(|r| r.sources == [input.previous_outpoint]) else { return Ok(false) };
        self.journal.check(root, self.id, std::slice::from_ref(row))?;
        let grant: Mandate = serde_json::from_slice(
            &bounded_packet(&root.join(FILE), 65536)?.ok_or_else(|| invalid("missing enrollment authority at dispatch"))?,
        )?;
        if grant.id()? != id
            || grant.fee_policy != self.id
            || row.fee_sompi > grant.maximum_fee_per_join_sompi
            || daa >= grant.expires_daa
            || daa < self.terms.not_before_daa
            || daa >= self.terms.expires_daa
            || root.join("role-intent.stop").try_exists()?
        {
            return Err(invalid("enrollment authority changed, stopped or expired"));
        }
        if !self.journal.key_pool.enrollments.contains_key(&row.action) {
            return Err(invalid("unrecognized enrollment reservation"));
        }
        super::super::action_journal::require_original(root, row.action, row.binding, tx)?;
        Ok(true)
    }
    pub(in crate::palw_tb1_holder) fn key_payment(&self, worker: Hash64, generation: u16) -> Option<Hash64> {
        let pool = &self.journal.key_pool;
        if pool.authority?.1 != worker {
            return None;
        }
        pool.entries.iter().find(|(n, _, _)| *n == generation).map(|(_, id, _)| *id)
    }
    pub(in crate::palw_tb1_holder) fn enrollment_key_payment(
        &self,
        grant: Hash64,
        worker: Hash64,
        generation: u16,
    ) -> io::Result<Hash64> {
        if self.journal.key_pool.authority != Some((grant, worker)) {
            return Err(invalid("ROLE enrollment differs from the signed payer pool"));
        }
        self.key_payment(worker, generation).ok_or_else(|| invalid("missing ROLE key fee root for successor"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_dedicated_key_source_is_bijective_even_after_an_unrelated_retry() {
        let h = Hash64::from_u64_word;
        let point = |index| TransactionOutpoint::new(h(4), index);
        let p = Pool {
            enrollments: BTreeMap::new(),
            relay: true,
            authority: Some((h(5), h(6))),
            entries: vec![(2, h(1), point(0)), (3, h(2), point(1))],
        };
        assert!(p.permits(h(1), point(0)));
        assert!(!p.permits(h(1), point(1)));
        assert!(!p.permits(h(1), point(2)));
        assert!(!p.permits(h(3), point(1)));
        assert!(p.permits(h(3), point(2)));
        assert!(Pool::default().permits(h(3), point(1)));
    }
}
