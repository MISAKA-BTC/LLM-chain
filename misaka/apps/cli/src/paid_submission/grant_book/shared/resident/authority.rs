use super::*;
use legacy::continuation::{self, ContinuationTermsV1, SignedContinuationV1};

/// A generation extension is an ordered prefix extension, never a choice
/// between two unrelated authorities with a matching payer.
pub(super) fn fee_plan(
    root: &Path,
    op: Option<&Operation>,
    pay: Option<&Payment>,
) -> io::Result<(Hash64, Hash64, Option<ready::Plan>)> {
    let (genesis, id) = match (op, pay) {
        (None, None) => return Err(bad()),
        (Some(a), _) => {
            a.validate()?;
            if a.network == Hash64::default() || a.payer == Hash64::default() {
                return Err(bad());
            }
            (a.genesis, a.fee_plan)
        }
        (None, Some(b)) => (b.genesis, b.fee_plan),
    };
    if let Some(b) = pay {
        b.check()?;
        if op.is_some_and(|a| {
            (a.network, a.consensus_params, a.consensus_schedule, a.fast_final_profile, a.payer, a.genesis, a.fee_plan)
                != (b.network, b.consensus_params, b.consensus_schedule, Some(b.profile), b.payer, b.genesis, b.fee_plan)
        }) {
            return Err(bad());
        }
    }
    if op.is_some()
        && pay.is_none()
        && let Some(plan) = ready::open(root, genesis, id)?
    {
        return Ok((genesis, id, Some(plan)));
    }
    if read(root, "ready-fees.json", 4096)?.is_some() {
        return Err(bad());
    }
    let base: legacy::CommonFeePlanV1 = serde_json::from_slice(&required(root, "common-fees.json", POLICY_BYTES)?)?;
    if base.genesis != genesis {
        return Err(bad());
    }
    let plan = if !base.entries.is_empty() && base.id()? == id {
        base
    } else {
        let next: legacy::CommonFeePlanV1 = serde_json::from_slice(&required(root, "common-fees-next.json", POLICY_BYTES)?)?;
        if next.genesis != genesis
            || next.maximum_fee_sompi != base.maximum_fee_sompi
            || next.entries.len() <= base.entries.len()
            || !next.entries.starts_with(&base.entries)
            || next.id()? != id
        {
            return Err(bad());
        }
        next
    };
    if plan.entries.iter().any(|e| {
        (e.outpoint == "ordinary-policy" && op.is_none())
            || (e.outpoint == "service-income" && op.is_none_or(|t| t.service_income.is_none()))
    }) {
        return Err(bad());
    }
    Ok((genesis, id, None))
}

fn hex<const N: usize>(raw: &str) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    if raw.len() != N * 2 {
        return Err(bad());
    }
    faster_hex::hex_decode(raw.as_bytes(), &mut bytes).map_err(|_| bad())?;
    Ok(bytes)
}

fn check_signature(key: &Key, raw: &str, domain: &[u8], body: &[u8]) -> io::Result<ml_dsa_87::MLDSA87Signature> {
    let signature = ml_dsa_87::MLDSA87Signature::new(hex(raw)?);
    ml_dsa_87::portable::verify(key, body, domain, &signature).map_err(|_| bad())?;
    Ok(signature)
}
pub(super) fn verify(verification: &str, signature: &str, domain: &[u8], body: &[u8], payer: Hash64) -> io::Result<(Key, Vec<u8>)> {
    let key = Key::new(hex(verification)?);
    if kaspa_hashes::blake2b_512_address_payload(key.as_slice()) != payer {
        return Err(bad());
    }
    let signed = check_signature(&key, signature, domain, body)?;
    Ok((key, [body, signed.as_slice()].concat()))
}

pub(super) fn successors(root: &Path, key: &Key, id: Hash64, t: &Payment, used: bool) -> io::Result<bool> {
    let pin = format!("minimal-payment-successor-authority-{id}");
    let Some(raw) = read(root, "autonomous-minimal-review-payment-successors-v3.json", 32768)? else {
        if read(root, &pin, 32768)?.is_some() {
            return Err(bad());
        }
        return Ok(false);
    };
    let signed: auth::SignedPaymentSuccessorsV3 = serde_json::from_slice(&raw)?;
    let terms = signed.terms;
    terms.scope.validate()?;
    if !matches!(terms.version, 3 | 4) || (terms.genesis, terms.profile, terms.base_policy) != (t.genesis, t.profile, id) {
        return Err(bad());
    }
    let body = borsh::to_vec(&terms)?;
    check_signature(key, &signed.signature_hex, auth::PAYMENT_SUCCESSOR_DOMAIN, &body)?;
    check_pin(root, &pin, &body, used)?;
    Ok(true)
}

pub(super) struct Child(ContinuationTermsV1, Hash64);
impl Child {
    pub(super) fn open(root: &Path, key: &Key, id: Hash64, t: &Operation, used: bool) -> io::Result<Option<Self>> {
        let pin = "tb1-continuation-pinned-v1";
        let Some(raw) = read(root, continuation::FILE, POLICY_BYTES)? else {
            if read(root, pin, POLICY_BYTES)?.is_some() {
                return Err(bad());
            }
            return Ok(None);
        };
        let signed: SignedContinuationV1 = serde_json::from_slice(&raw)?;
        signed.terms.check_parent(id, t)?;
        let body = borsh::to_vec(&signed.terms)?;
        if hex::<2592>(&signed.verification_key_hex)?.as_slice() != key.as_slice() {
            return Err(bad());
        }
        check_signature(key, &signed.signature_hex, continuation::DOMAIN, &body)?;
        check_pin(root, pin, &raw, used)?;
        Ok(Some(Self(signed.terms, authority_id(continuation::DOMAIN, &body))))
    }
    pub(super) fn check(&self, root: &Path, index: usize, row: &ordinary::Row) -> io::Result<()> {
        let [point] = row.sources.as_slice() else { return Err(bad()) };
        if row.class != ordinary::Source::Spendable || !(self.0.not_before_daa..self.0.expires_daa).contains(&row.daa) {
            return Err(bad());
        }
        let source = borsh::to_vec(&(row.action, *point, row.amount))?;
        check_pin(root, &format!("tb1-source-v1-{}-{index}", self.0.operation_policy), &source, true)?;
        let raw = required(root, &format!("tb1-child-{}", row.action), 5 * 64)?;
        let (scope, parent, worker, assignment, action): (Hash64, Hash64, Hash64, Hash64, Hash64) = borsh::from_slice(&raw)?;
        if (scope, parent, worker, action) != (self.1, self.0.operation_policy, self.0.duty_policy, row.action)
            || assignment == Hash64::default()
        {
            return Err(bad());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Pool {
    pub(super) pairs: HashMap<Hash64, Hash64>,
    pub(super) keys: HashMap<Hash64, Point>,
    pub(super) protected: HashSet<Point>,
}
impl Pool {
    pub(super) fn open(root: &Path, key: &Key, id: Hash64, t: &Operation, used: bool) -> io::Result<Self> {
        use auth::{
            duty_keys::{DUTY_KEY_POLICY_FILE, SignedDutyKeyPolicyV1},
            enrollment::{FILE, Mandate, ROLES},
        };
        let pin = "role-intent-key-pool-v1";
        let Some(raw) = read(root, FILE, 65536)? else {
            if read(root, pin, 64)?.is_some() {
                return Err(bad());
            }
            return Ok(Self::default());
        };
        let mandate: Mandate = serde_json::from_slice(&raw)?;
        let duty: SignedDutyKeyPolicyV1 = serde_json::from_slice(&required(root, DUTY_KEY_POLICY_FILE, 65536)?)?;
        duty.verify()?;
        mandate.scope(&duty.terms)?;
        let grant = mandate.id()?;
        if mandate.fee_policy != id
            || mandate.payer != kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key.as_slice())
            || mandate.key_inputs.len() >= t.authorized_sources.len()
        {
            return Err(bad());
        }
        check_pin(root, pin, grant.as_byte_slice(), used)?;
        for role in ROLES {
            mandate.verify(role, &required(root, &format!("role-intent-{role}.approval"), 2592 + 4627)?)?;
        }
        let mut pool = Self::default();
        for (generation, &point) in (mandate.first_successor..=mandate.last_successor).zip(&mandate.key_inputs) {
            let join = digest(&borsh::to_vec(&(
                b"MISAKA/autonomous/funded-action/v1".as_slice(),
                t.genesis,
                grant,
                format!("role-intent-{generation}"),
            ))?);
            let action = authority_id(b"MISAKA/TB1/resident-enrollment/key-payment/v1", &borsh::to_vec(&(grant, generation))?);
            if !t.authorized_sources.contains(&point)
                || !pool.protected.insert(point)
                || pool.pairs.insert(join, action).is_some()
                || pool.keys.insert(action, point).is_some()
            {
                return Err(bad());
            }
        }
        Ok(pool)
    }
}
