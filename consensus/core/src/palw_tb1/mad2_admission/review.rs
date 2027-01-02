//! Isolated BMR1 review authorization. The active genesis assignment opens the
//! ordered BFT roster. Signatures are specific to case opening or rejection.
use super::super::{mad2_authority::AdmissionAuthorityReceipt, mad2_quorum::Witness};
use crate::{Hash64, tx::Transaction};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"BMR1RV01";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Action {
    Open,
    Reject { opening: Hash64 },
}

impl Action {
    pub fn domain(self) -> &'static [u8] {
        match self {
            Self::Open => b"MISAKA/private/BMR1/case-open/v1",
            Self::Reject { .. } => b"MISAKA/private/BMR1/case-reject/v1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Terms {
    pub action: Action,
    pub case_id: Hash64,
    pub model: Hash64,
    pub artifact: Hash64,
    pub parent: Hash64,
    pub predecessor: Option<Hash64>,
    pub sequence: u64,
    pub deadline: u64,
}

impl Terms {
    pub fn message(self, network: [u8; 64], authority: AdmissionAuthorityReceipt) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(self.action.domain())
            .chain_update(network)
            .chain_update(borsh::to_vec(&authority).expect("fixed BFT authority"))
            .chain_update(borsh::to_vec(&self).expect("fixed case control"))
            .finalize()
            .into()
    }

    fn follows(self, previous: Option<Record>, daa: u64) -> bool {
        if self.case_id == Hash64::default()
            || daa >= self.deadline
            || self.predecessor != previous.map(|r| r.block)
            || previous.map_or(0, |r| r.terms.sequence).checked_add(1) != Some(self.sequence)
        {
            return false;
        }
        if previous.is_some_and(|r| r.terms.model != self.model || r.terms.artifact != self.artifact) {
            return false;
        }
        match self.action {
            Action::Open => previous.is_none_or(|r| !r.active(daa) && r.terms.case_id != self.case_id),
            Action::Reject { opening } => previous.is_some_and(|r| {
                r.active(daa) && r.block == opening && r.terms.case_id == self.case_id && r.terms.deadline == self.deadline
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Record {
    pub terms: Terms,
    pub block: Hash64,
}

impl Record {
    pub fn active(self, daa: u64) -> bool {
        self.terms.action == Action::Open && daa < self.terms.deadline
    }
}

/// Selected-parent facts supplied by the native model and case owners. An
/// opening ID stays consumed on this branch after rejection or timeout.
pub struct Context {
    pub model: Hash64,
    pub artifact: Hash64,
    pub retired: bool,
    pub previous: Option<Record>,
    pub case_opening: Option<Hash64>,
    pub max_review_daa: u64,
}

impl Context {
    pub(crate) fn admits(&self, terms: Terms, daa: u64) -> bool {
        if self.retired || (self.model, self.artifact) != (terms.model, terms.artifact) || !terms.follows(self.previous, daa) {
            return false;
        }
        match terms.action {
            Action::Open => self.case_opening.is_none() && terms.deadline - daa <= self.max_review_daa,
            Action::Reject { opening } => self.case_opening == Some(opening),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizedReview {
    authority: AdmissionAuthorityReceipt,
    terms: Terms,
    marker: [u8; 64],
    pub(crate) witness: Vec<u8>,
}

impl AuthorizedReview {
    pub fn opening_model(&self) -> Option<Hash64> {
        (self.terms.action == Action::Open).then_some(self.terms.model)
    }

    pub(crate) fn authority(&self) -> AdmissionAuthorityReceipt {
        self.authority
    }

    pub(crate) fn deadline(&self) -> u64 {
        self.terms.deadline
    }

    pub fn marker(&self) -> [u8; 64] {
        self.marker
    }
    pub fn record(&self, block: Hash64) -> Record {
        Record { terms: self.terms, block }
    }
}

pub(crate) fn carrier_terms(txs: &[Transaction]) -> Option<Terms> {
    let mut bytes = super::carrier(txs, TAG)?;
    Terms::deserialize(&mut bytes).ok()
}

pub fn verify(
    txs: &[Transaction],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    parent: Hash64,
    daa: u64,
    context: impl FnOnce(&Terms) -> Option<Context>,
) -> Option<AuthorizedReview> {
    let mut bytes = super::carrier(txs, TAG)?;
    let terms = Terms::deserialize(&mut bytes).ok()?;
    if terms.parent != parent || !context(&terms)?.admits(terms, daa) {
        return None;
    }
    let witness = Witness::decode(bytes)?;
    let frozen = witness.frozen_ballot(network, authority)?;
    let (anchor, approve) = (frozen.anchor, frozen.decision);
    if anchor != parent || approve != 1 {
        return None;
    }
    let marker = frozen.accept_frozen_ballot(
        terms.message(network, authority),
        terms.action.domain(),
        b"MISAKA/private/BMR1/review-quorum/v1",
    )?;
    Some(AuthorizedReview { authority, terms, marker, witness: bytes.to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_tb1::mad2_authority::roster_marker, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn bmr1_case_open_and_reject_need_separate_quorums_and_keep_the_original_deadline() {
        let id = Hash64::from_u64_word;
        let network = [8; 64];
        let keys = (1..=4).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect::<Vec<_>>();
        let auth = AdmissionAuthorityReceipt {
            block: id(1),
            policy: id(2),
            version: 7,
            marker: roster_marker(network, 9, 1, keys.iter().map(|k| k.verification_key.as_slice())),
        };
        let open = Terms {
            action: Action::Open,
            case_id: id(3),
            model: id(4),
            artifact: id(5),
            parent: id(6),
            predecessor: None,
            sequence: 1,
            deadline: 55,
        };
        let make_tx = |terms: Terms, signed: Terms, domain: &[u8], n: usize| {
            let mut wire = TAG.to_vec();
            borsh::to_writer(&mut wire, &terms).unwrap();
            wire.extend_from_slice(&9u64.to_be_bytes());
            wire.extend_from_slice(&1u32.to_be_bytes());
            for k in &keys {
                wire.extend_from_slice(k.verification_key.as_slice());
            }
            wire.extend_from_slice(terms.parent.as_byte_slice());
            wire.push(1);
            for (slot, k) in keys.iter().take(n).enumerate() {
                let sig = ml_dsa_87::sign(&k.signing_key, &signed.message(network, auth), domain, [19; 32]).unwrap();
                wire.extend_from_slice(&(slot as u32).to_be_bytes());
                wire.extend_from_slice(sig.as_slice());
            }
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, wire)
        };
        let initial = || Context {
            model: open.model,
            artifact: open.artifact,
            retired: false,
            previous: None,
            case_opening: None,
            max_review_daa: 10,
        };
        let tx = make_tx(open, open, open.action.domain(), 3);
        let test = |c, now| verify(std::slice::from_ref(&tx), network, auth, open.parent, now, |_| Some(c));
        let first = test(initial(), 45).unwrap().record(id(7));
        assert!(first.active(54));
        assert!(!first.active(55));
        assert!(test(initial(), 44).is_none());
        assert!(test(Context { retired: true, ..initial() }, 45).is_none());
        assert!(test(Context { artifact: id(99), ..initial() }, 45).is_none());
        assert!(test(Context { case_opening: Some(id(98)), ..initial() }, 45).is_none());
        for (domain, n) in [(open.action.domain(), 2), (super::super::control::SIGN_DOMAIN, 3)] {
            let bad = make_tx(open, open, domain, n);
            assert!(verify(&[bad], network, auth, open.parent, 45, |_| Some(initial())).is_none());
        }
        let reject = Terms {
            action: Action::Reject { opening: first.block },
            parent: id(8),
            predecessor: Some(first.block),
            sequence: 2,
            ..open
        };
        let context = || Context { previous: Some(first), case_opening: Some(first.block), ..initial() };
        let verify_reject = |terms: Terms, signed: Terms, daa| {
            let tx = make_tx(terms, signed, signed.action.domain(), 3);
            verify(&[tx], network, auth, reject.parent, daa, |_| Some(context()))
        };
        assert!(verify_reject(reject, open, 54).is_none());
        assert!(verify_reject(reject, reject, 55).is_none());
        let extended = Terms { deadline: 56, ..reject };
        assert!(verify_reject(extended, extended, 54).is_none());
        let closed = verify_reject(reject, reject, 54).unwrap().record(id(9));
        assert!(!closed.active(54));
        let next = Terms {
            action: Action::Open,
            case_id: id(10),
            parent: closed.block,
            predecessor: Some(closed.block),
            sequence: 3,
            deadline: 63,
            ..open
        };
        assert!(Context { previous: Some(closed), ..initial() }.admits(next, 54));
        assert!(!Context { previous: Some(first), ..initial() }.admits(next, 54));
    }
}
