//! Locally retained child scopes for a pre-authorized, isolated TB1 cohort.
//! Lifetime accounting remains in the original Policy reservation journal.
use super::*;
use misaka_palw_remote::tb1_exposure::resident_authority::legacy::continuation::{
    ContinuationTermsV1, DOMAIN as SCOPE_DOMAIN, FILE, SignedContinuationV1,
};
use std::path::PathBuf;

const PIN: &str = "tb1-continuation-pinned-v1";
const STOP: &str = "tb1-continuation-stop-v1";
const REVOKED: &str = "tb1-continuation-revoked-v1";

pub(super) struct Grant {
    pub(super) terms: ContinuationTermsV1,
    root: PathBuf,
    original: Vec<u8>,
    parent_digest: Hash64,
    id: Hash64,
    // A prepared action never survives a restart. Rebind against selected state.
    current: Option<(Hash64, Hash64)>,
    // Derived from the original append order, never the sorted action ids.
    indices: BTreeMap<Hash64, usize>,
}

impl Grant {
    pub(super) fn open(
        root: &Path,
        id: Hash64,
        parent: &AutonomousOperationPolicyV1,
        parent_raw: &[u8],
        payer: &ml_dsa_87::MLDSA87VerificationKey,
    ) -> io::Result<Option<Self>> {
        let Some(original) = bounded_packet(&root.join(FILE), MAX_POLICY_BYTES)? else {
            Self::check_absent(root)?;
            return Ok(None);
        };
        let signed: SignedContinuationV1 = serde_json::from_slice(&original)?;
        signed.terms.check_parent(id, parent)?;
        let key = decode_hex::<2592>(&signed.verification_key_hex)?;
        let signature = ml_dsa_87::MLDSA87Signature::new(decode_hex::<4627>(&signed.signature_hex)?);
        let body = borsh::to_vec(&signed.terms)?;
        if key.as_slice() != payer.as_slice() || kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(payer, &body, SCOPE_DOMAIN, &signature).is_err() {
            return Err(invalid("TB1 continuation requires the exact payer signature"));
        }
        // Never switch a running finite assignment to new payer selection.
        if bounded_packet(&root.join(PIN), MAX_POLICY_BYTES)?.is_none()
            && bounded_packet(&root.join(format!("autonomous-reservation-{id}-0")), MAX_RESERVATION_BYTES)?.is_some()
        {
            return Err(invalid("TB1 continuation must precede the first payment reservation"));
        }
        super::super::super::retain_once(root, PIN, &original)?;
        let grant = Self {
            terms: signed.terms,
            id: digest(&[SCOPE_DOMAIN, body.as_slice()].concat()),
            root: root.to_owned(),
            original,
            parent_digest: digest(parent_raw),
            current: None,
            indices: BTreeMap::new(),
        };
        // An unelected standby might not have a payment to check for many
        // generations. Remember a stop even if no action arrives this boot.
        grant.latch_stop()?;
        Ok(Some(grant))
    }

    pub(super) fn check_absent(root: &Path) -> io::Result<()> {
        for name in [FILE, PIN, STOP, REVOKED] {
            if bounded_packet(&root.join(name), MAX_POLICY_BYTES)?.is_some() {
                return Err(invalid("SigningStateUncertain: missing TB1 continuation or parent policy"));
            }
        }
        Ok(())
    }

    fn latch_stop(&self) -> io::Result<()> {
        // A local stop can only remove authority. Latch it before returning,
        // including across restart or removal of the request file.
        if bounded_packet(&self.root.join(STOP), MAX_POLICY_BYTES)?.is_some() {
            super::super::super::retain_once(&self.root, REVOKED, &self.id.as_bytes())?;
        }
        Ok(())
    }

    pub(super) fn relay_scope(&self) -> Hash64 { self.id }

    pub(super) fn active(&self) -> io::Result<()> {
        self.latch_stop()?;
        if bounded_packet(&self.root.join(REVOKED), 64)?.is_some()
            || bounded_packet(&self.root.join("autonomous-operation-policy-v1.json"), MAX_POLICY_BYTES)?
                .is_none_or(|raw| digest(&raw) != self.parent_digest)
            || bounded_packet(&self.root.join(FILE), MAX_POLICY_BYTES)?.as_ref() != Some(&self.original)
            || bounded_packet(&self.root.join(PIN), MAX_POLICY_BYTES)?.as_ref() != Some(&self.original)
        {
            return Err(invalid("TB1 continuation revoked or original authority unavailable"));
        }
        Ok(())
    }

    pub(super) fn window(&self, daa: u64) -> io::Result<()> {
        if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa) {
            return Err(invalid("PolicyExpired: outside TB1 continuation window"));
        }
        Ok(())
    }

    pub(super) fn remember(&mut self, action: Hash64, index: usize) {
        self.indices.insert(action, index);
    }

    pub(super) fn check_source(&self, index: usize, record: &Reservation) -> io::Result<()> {
        let [point] = record.sources.as_slice() else {
            return Err(invalid("SigningStateUncertain: TB1 continuation requires one original input"));
        };
        let name = format!("tb1-source-v1-{}-{index}", self.terms.operation_policy);
        let expected = borsh::to_vec(&(record.action, *point, record.input_sompi))?;
        if record.source_class != SourceClass::SpendableNative
            || bounded_packet(&self.root.join(name), 256)?.as_deref() != Some(expected.as_slice())
        {
            return Err(invalid("SigningStateUncertain: missing or changed TB1 source reservation"));
        }
        Ok(())
    }

    pub(super) fn recheck(&self, record: &Reservation) -> io::Result<()> {
        let index = self.indices.get(&record.action).ok_or_else(|| invalid("SigningStateUncertain: missing TB1 action index"))?;
        self.restore(*index, record)
    }

    pub(super) fn restore(&self, index: usize, record: &Reservation) -> io::Result<()> {
        let bytes = bounded_packet(&self.root.join(format!("tb1-child-{}", record.action)), 5 * 64)?
            .ok_or_else(|| invalid("SigningStateUncertain: missing TB1 child mandate"))?;
        self.check_child(index,record,&bytes)
    }

    pub(super) fn check_child(&self,index:usize,record:&Reservation,bytes:&[u8])->io::Result<()> {
        self.window(record.admitted_daa)?;
        self.check_source(index,record)?;
        let (scope, parent, worker, assignment, action): (Hash64, Hash64, Hash64, Hash64, Hash64) = borsh::from_slice(&bytes)?;
        if (scope, parent, worker, action) != (self.id, self.terms.operation_policy, self.terms.duty_policy, record.action)
            || assignment == Hash64::default()
        {
            return Err(invalid("SigningStateUncertain: different TB1 child mandate"));
        }
        Ok(())
    }

    pub(super) fn child_image(&self, action: Hash64) -> io::Result<Vec<u8>> {
        let Some((current, assignment)) = self.current else {
            return Err(invalid("missing TB1 duty"));
        };
        if current != action {
            return Err(invalid("different TB1 action"));
        }
        let binding = borsh::to_vec(&(self.id, self.terms.operation_policy, self.terms.duty_policy, assignment, action))?;
        Ok(binding)
    }

    pub(super) fn retain(&self, action: Hash64) -> io::Result<()> {
        let binding=self.child_image(action)?;
        let name = format!("tb1-child-{action}");
        if let Some(old) = bounded_packet(&self.root.join(&name), binding.len())? {
            if old != binding {
                return Err(invalid("different TB1 child mandate"));
            }
            return Ok(());
        }
        super::super::super::retain_once(&self.root, &name, &binding)
    }
}

impl Policy {
    pub(in crate::palw_tb1_holder) fn has_continuation(&self) -> bool {
        self.continuation.is_some()
    }

    pub(in crate::palw_tb1_holder) fn check_continuation(&self) -> io::Result<()> {
        if let Some(g) = &self.continuation {
            g.active()?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn check_continuation_send(&self, daa: u64) -> io::Result<()> {
        self.check_continuation()?;
        if let Some(g) = &self.continuation {
            g.window(daa)?;
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn bind_continuation(
        &mut self,
        worker: Hash64,
        assignment: Hash64,
        action: Hash64,
        daa: u64,
    ) -> io::Result<()> {
        if let Some(g) = &mut self.continuation {
            g.current = None;
            g.active()?;
            g.window(daa)?;
            if worker != g.terms.duty_policy || assignment == Hash64::default() || action == Hash64::default() {
                return Err(invalid("different TB1 duty or empty assignment"));
            }
            g.current = Some((action, assignment));
        }
        Ok(())
    }

    pub(super) fn check_continuation_action(&self, action: Hash64, daa: u64) -> io::Result<()> {
        if let Some(g) = &self.continuation {
            g.active()?;
            g.window(daa)?;
            if g.current.map(|(id, _)| id) != Some(action) {
                return Err(invalid("missing selected TB1 action binding"));
            }
        }
        Ok(())
    }
}
