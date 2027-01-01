//! Local pre-disclosure preparation only. Reopen the exact signed First
//! and witness. A candidate cannot write a filing, a reveal or an award.
use super::*;
use crate::{
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::split_filing::{Manifest, judge_measured_native_v1},
};
use court::accepted::FilingInputs;

pub(super) fn recipient(claimant: Hash64, prover: Hash64, actor: Hash64, payout: Hash64) -> bool {
    claimant == actor && prover == payout
}

// Commit to precisely the bytes consumed by the selected ruling. The
// individual chunk digests, admission envelope and payer are not the proof.
pub(super) fn evidence<'a>(m: &Manifest, parts: impl IntoIterator<Item = &'a [u8]>) -> Hash64 {
    let mut h = m.evidence_hasher();
    for bytes in parts {
        h.update(bytes);
    }
    Hash64::from_bytes(h.finalize().into())
}

fn checked_evidence(m: &Manifest, raw: &[u8], limit: u64, result: Option<(bool, u64)>) -> io::Result<Hash64> {
    if !matches!(result, Some((true, units)) if units > 0 && units <= limit) || !m.witness_matches(raw) {
        return Err(invalid());
    }
    Ok(evidence(m, [raw]))
}

impl State {
    // Client-side only. Never a precondition on notice, completion, or
    // acceptance of a third party's filing by the network.
    pub fn gc2_confirm_local_filing_v3(&self, reservation: Hash64, start: &upload::Start, witness: &[u8]) -> io::Result<Hash64> {
        let claim = start.case.violation.claim;
        let checked = self.court_selection_with_commitment(claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        if checked.row.reservation != reservation
            || checked.row.claim != claim
            || start.bytes > checked.contract.limits.parts.witness_bytes
            || start.bytes as usize != witness.len()
        {
            return Err(invalid());
        }
        self.local_filing_evidence(&checked, start, witness)
    }

    fn local_filing_evidence(&self, checked: &CheckedSelection<'_>, start: &upload::Start, witness: &[u8]) -> io::Result<Hash64> {
        let claim = checked.row.claim;
        let chain = checked.contract.scope.network;
        let clock = self.qf1_deadlines(claim).ok_or_else(invalid)?;
        let original = origin::retained(self, checked.row.original.block, clock.source_body_bytes)?;
        let close = origin::retained(self, checked.registered.block, clock.source_body_bytes)?;
        let manifest = start.manifest(clock.hard_until)?;
        let result =
            judge_measured_native_v1(&chain.as_bytes(), self, &original, &close, manifest, witness).map_err(|err| match err {
                NativeDecodeErrorV1::Resource(_) => io::Error::from(io::ErrorKind::WouldBlock),
                NativeDecodeErrorV1::Decode(_) => invalid(),
            })?;
        checked_evidence(&manifest, witness, start.quote.verification, result)
    }

    /// Prepare ordinary ReporterCommitted targets before publishing part
    /// zero. Only the accepting UTXO pass can prove the proposed inputs live.
    /// Recheck the selected contracts again on reveal, as for direct Court.
    pub fn gc2_filing_reporter_targets_v3(
        &self,
        chain: Hash64,
        claim: Hash64,
        reservation: Hash64,
        daa: u64,
        reporter: PalwBondKeyV2,
        first: &[u8],
        witness: &[u8],
        inputs: FilingInputs<'_>,
    ) -> io::Result<Vec<(Hash64, Hash64)>> {
        let (context, maximum) = self.gc2_court_input_limits_v3(claim, reservation)?;
        if first.len() > context as usize || witness.len() > maximum as usize || self.last_point().is_none_or(|p| p.daa_score > daa) {
            return Err(invalid());
        }
        let Record::First(start, approvals, _) = Record::for_pricing(first)? else { return Err(invalid()) };
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let checked = self.court_selection_with_commitment(claim)?.ok_or_else(invalid)?;
        let row = &checked.row;
        let who = self.bond(&reporter).ok_or_else(invalid)?;
        let actor = kaspa_hashes::blake2b_512_address_payload(&who.pubkey);
        if start.case.violation.claim != claim
            || checked.contract.scope.network != chain
            || row.reservation != reservation
            || row.adverse.is_some()
            || self.qf1_reporter_first_filing(claim)?.is_some()
            || qf1::split_from_route(route, claim)? != CourtSplit::Finder40
            || !recipient(start.claimant, start.prover, actor, who.payout_payload)
            || self.gc2_filing_payload_v3(reservation, &start, witness, inputs, approvals)? != first
        {
            return Err(invalid());
        }

        let digest = self.local_filing_evidence(&checked, &start, witness)?;
        let mut keys = self.gc2_precommit_roles_v3(claim, row.original.block, digest, daa)?;
        if row.certificate.is_some() {
            keys.extend(self.gc2_unsettled_vote_keys(claim, digest, daa)?);
        }
        let mut out = Vec::with_capacity(keys.len());
        let mut seen = BTreeSet::new();
        for id in keys {
            if !seen.insert(id) || self.consumed_offence(&id).is_some() || self.qf1_bmr1_recovery(id).is_some() {
                return Err(invalid());
            }
            if qf1::independent(self, id, claim, reporter).map_err(io::Error::other)? {
                out.push((id, digest));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_commitment_matches_the_selected_split_and_requires_measured_refutation() {
        let (book, tail) = upload::test_filing_prefix();
        let entry = &book.entries[&tail.case];
        let first = entry.parts[0].data.as_slice();
        let raw = [first, tail.data.as_slice()].concat();
        let m = entry.start.manifest(800).unwrap();
        let selected = evidence(&m, [first, tail.data.as_slice()]);
        assert_eq!(checked_evidence(&m, &raw, 10, Some((true, 10))).unwrap(), selected);
        for result in [None, Some((false, 1)), Some((true, 0)), Some((true, 11))] {
            assert!(checked_evidence(&m, &raw, 10, result).is_err());
        }
        assert!(checked_evidence(&m, first, 10, Some((true, 1))).is_err());
        let mut changed = raw;
        *changed.last_mut().unwrap() ^= 1;
        assert!(checked_evidence(&m, &changed, 10, Some((true, 1))).is_err());
    }

    #[test]
    fn paid_commitment_and_reveal_bind_the_claimant_and_signed_prover_when_payment_is_delegated() {
        let (book, tail) = upload::test_filing_prefix();
        let s = &book.entries[&tail.case].start;
        assert!(recipient(s.claimant, s.prover, s.claimant, s.prover));
        assert!(!recipient(s.claimant, s.prover, s.payer, s.prover));
        assert!(!recipient(s.claimant, s.prover, s.claimant, s.refund));
    }
}
