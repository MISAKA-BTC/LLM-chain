//! The accepted pool is a source of untrusted bytes, never of authority.
//! A pool hit can populate the durable outbox but cannot initiate a send.
use super::*;

pub(super) struct Candidate {
    pub(super) intent: Intent,
    pub(super) tx: Transaction,
    pub(super) bytes: Vec<u8>,
    seen_in_pool: bool,
}

impl Candidate {
    pub(super) fn select(
        id: Hash64,
        generation: u16,
        point: TransactionOutpoint,
        approved: bool,
        original: Option<&[u8]>,
        incoming: Option<&[u8]>,
        pooled: Option<Transaction>,
        selected: impl FnOnce() -> io::Result<Option<Intent>>,
    ) -> io::Result<Option<Self>> {
        let saved = reconcile(original, incoming)?;
        let seen_in_pool = pooled.is_some();
        let (intent, tx, bytes) = match (saved, pooled) {
            (Some(raw), pool) => {
                let (intent, tx) = decode(raw, id, generation)?;
                if let Some(other) = pool {
                    if other != tx {
                        return Err(invalid("accepted KEY spend differs from saved original"));
                    }
                    if !approved || original.is_some() {
                        return Ok(None);
                    }
                }
                (intent, tx, raw.to_vec())
            }
            (None, Some(tx)) if approved => {
                // Cheap checks before reopening any schedule. The selected
                // predecessor supplies the assignment and the exact schedule.
                if !common_keys::is_binding(&tx.payload)
                    || tx.payload.len() > MAX_RECORD
                    || !tx.id_is_current()
                    || tx.inputs.len() != 1
                    || tx.inputs[0].previous_outpoint != point
                    || tx.outputs.len() != 1
                {
                    return Ok(None);
                }
                let Some(intent) = selected()? else { return Ok(None) };
                if intent.generation != generation {
                    return Err(invalid("pooled KEY generation changed"));
                }
                let (tag, len) = intent.wire_format();
                if tx.payload.len() != len || !tx.payload.starts_with(tag) {
                    return Ok(None);
                }
                let bytes = encode(id, &intent, &tx)?;
                (intent, tx, bytes)
            }
            _ => return Ok(None),
        };
        if tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != point {
            return Err(invalid("KEY relay does not spend the approved input"));
        }
        Ok(Some(Self { intent, tx, bytes, seen_in_pool }))
    }

    /// Recheck after historical and signature verification. Do not replace
    /// an existing spend. If a transaction disappears during capture, retain
    /// its verified bytes but require another full pass before dispatch.
    pub(super) fn can_dispatch(&self, current: Option<&Transaction>) -> io::Result<bool> {
        if let Some(other) = current {
            if other != &self.tx {
                return Err(invalid("KEY input changed during relay verification"));
            }
            return Ok(false);
        }
        Ok(!self.seen_in_pool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{ScriptPublicKey, TransactionInput, TransactionOutput},
    };

    // Shape-only fixtures. Candidate selection cannot certify a signature.
    fn fixture(schedule: bool) -> (Hash64, TransactionOutpoint, Intent, Transaction) {
        let h = Hash64::from_u64_word;
        let point = TransactionOutpoint::new(h(9), 1);
        let intent = Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            generation: 3,
            assignment: h(4),
            seat: 2,
            terms: if schedule { h(5) } else { Hash64::default() },
            proposal: if schedule { vec![3; default_schedule::PROPOSAL_BYTES] } else { vec![] },
        };
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(point, vec![3, 2, 1], 0, 1)],
            vec![TransactionOutput::new(11, ScriptPublicKey::new(0, Default::default()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            intent.quote_packet(),
        );
        (h(8), point, intent, tx)
    }

    #[test]
    fn disabled_relay_never_derives_a_request_from_a_public_spend() {
        let (id, point, intent, tx) = fixture(false);
        let raw = encode(id, &intent, &tx).unwrap();
        for incoming in [None, Some(raw.as_slice())] {
            assert!(
                Candidate::select(id, 3, point, false, None, incoming, Some(tx.clone()), || panic!("unexpected lookup"))
                    .unwrap()
                    .is_none()
            );
        }
        let legacy = Candidate::select(id, 3, point, false, None, Some(&raw), None, || panic!("unexpected lookup")).unwrap().unwrap();
        assert!(legacy.can_dispatch(None).unwrap());
    }

    #[test]
    fn capture_never_sends_in_the_same_pass_and_eviction_requires_full_replay() {
        for scheduled in [false, true] {
            let (id, point, intent, tx) = fixture(scheduled);
            let c = Candidate::select(id, 3, point, true, None, None, Some(tx.clone()), || Ok(Some(intent.clone()))).unwrap().unwrap();
            assert_eq!(c.bytes, encode(id, &intent, &tx).unwrap());
            assert!(!c.can_dispatch(Some(&tx)).unwrap());
            assert!(!c.can_dispatch(None).unwrap());
            let no_lookup = || -> io::Result<Option<Intent>> { panic!("already have the original") };
            assert!(Candidate::select(id, 3, point, true, Some(&c.bytes), None, Some(tx.clone()), no_lookup).unwrap().is_none());
            let retry = Candidate::select(id, 3, point, true, Some(&c.bytes), None, None, no_lookup).unwrap().unwrap();
            assert_eq!(retry.tx, tx);
            assert!(retry.can_dispatch(None).unwrap());
            assert!(!retry.can_dispatch(Some(&tx)).unwrap());
            let fresh = Candidate::select(id, 3, point, true, None, Some(&c.bytes), Some(tx.clone()), no_lookup).unwrap().unwrap();
            assert!(!fresh.can_dispatch(None).unwrap());
        }
    }

    #[test]
    fn matching_transaction_id_cannot_hide_replacement_of_signature_or_mass() {
        let (id, point, intent, tx) = fixture(false);
        let raw = encode(id, &intent, &tx).unwrap();
        let mut changed = tx.clone();
        changed.inputs[0].signature_script[1] ^= 1;
        changed.finalize();
        let mass = tx.clone();
        mass.set_mass(1);
        let no_lookup = || -> io::Result<Option<Intent>> { panic!("must not derive a replacement") };
        let c = Candidate::select(id, 3, point, true, Some(&raw), None, None, no_lookup).unwrap().unwrap();
        for other in [changed, mass] {
            assert_eq!(other.id(), tx.id());
            assert!(Candidate::select(id, 3, point, true, Some(&raw), None, Some(other.clone()), no_lookup).is_err());
            assert!(Candidate::select(id, 3, point, true, None, Some(&raw), Some(other.clone()), no_lookup).is_err());
            assert!(c.can_dispatch(Some(&other)).is_err());
        }
    }

    #[test]
    fn wrong_input_unrelated_spend_or_different_generation_never_enters_the_outbox() {
        let (id, point, intent, tx) = fixture(true);
        let wrong = TransactionOutpoint::new(point.transaction_id, point.index + 1);
        assert!(Candidate::select(id, 3, wrong, true, None, None, Some(tx.clone()), || panic!("wrong input")).unwrap().is_none());
        assert!(Candidate::select(id, 4, point, true, None, None, Some(tx.clone()), || Ok(Some(intent))).is_err());
        assert!(Candidate::select(id, 3, point, true, None, None, Some(tx.clone()), || Ok(None)).unwrap().is_none());
        let mut other = tx;
        other.payload = vec![7; 20];
        other.finalize();
        assert!(Candidate::select(id, 3, point, true, None, None, Some(other), || panic!("unrelated payment")).unwrap().is_none());
    }
}
