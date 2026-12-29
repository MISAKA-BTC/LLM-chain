//! Objective authentication of a contradictory pair of GC2 release rows.
//! A separate native GC2 Court determines timeliness, offence, liability and
//! disposition. This verifier cannot debit a bond or close a duty.

use super::gc2::GateCPublication;
use crate::{
    Hash64,
    palw_tb1::{qualification::Tb1Qualification, releases::Tb1HolderRelease, signatures::RELEASE_CONTEXT},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use sha3::{Digest, Sha3_512};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedReleaseContradiction {
    round: Hash64,
    freeze: Hash64,
    holder: u8,
    evidence: Hash64,
}

impl VerifiedReleaseContradiction {
    pub fn round(&self) -> Hash64 {
        self.round
    }

    pub fn freeze(&self) -> Hash64 {
        self.freeze
    }

    pub fn holder(&self) -> u8 {
        self.holder
    }

    pub fn evidence(&self) -> Hash64 {
        self.evidence
    }
}

/// Verify only contradictions in the same accepted freeze, exact qualified
/// dealer set, and holder KEY. Re-signing the same shares, an absent row, and
/// releases from different freezes do not constitute evidence here.
pub fn verify_release_contradiction(
    publication: &GateCPublication<'_>,
    rows: [&Tb1HolderRelease<'_>; 2],
    signatures: [&MLDSA87Signature; 2],
    message_limit: usize,
) -> io::Result<VerifiedReleaseContradiction> {
    verify_scoped(publication.qualification(), publication.freeze_id(), rows, signatures, message_limit)
}

fn verify_scoped(
    qualification: &Tb1Qualification<'_>,
    freeze: [u8; 64],
    [first, second]: [&Tb1HolderRelease<'_>; 2],
    signatures: [&MLDSA87Signature; 2],
    message_limit: usize,
) -> io::Result<VerifiedReleaseContradiction> {
    if first.context != second.context
        || first.context.freeze_id != freeze
        || first.holder_slot != second.holder_slot
        || first.shares == second.shares
    {
        return Err(invalid("GC2 release rows do not contradict in one original freeze"));
    }
    let round = Hash64::from_bytes(qualification.round_ref().try_into().map_err(|_| invalid("invalid GC2 release RoundRef"))?);
    let key = qualification.roster().holder_keys.get(first.holder_slot).ok_or_else(|| invalid("unknown GC2 release signer"))?;
    let holder = u8::try_from(first.holder_slot).map_err(io::Error::other)?;
    let canonical = |row: &Tb1HolderRelease<'_>| {
        qualification.holder_release_message(row, key, message_limit).map_err(|_| invalid("invalid original GC2 release context"))
    };
    let mut messages = [canonical(first)?, canonical(second)?];
    for (message, signature) in messages.iter().zip(signatures) {
        misaka_pq_auth::ml87::verify_portable(key, message, RELEASE_CONTEXT, signature).map_err(|_| invalid("invalid GC2 release evidence signature"))?;
    }
    messages.sort_unstable();
    let mut digest = Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/TB1/share-release-contradiction/v1");
    for message in &messages {
        let length = u32::try_from(message.len()).map_err(io::Error::other)?;
        digest.update(length.to_be_bytes());
        digest.update(message);
    }
    Ok(VerifiedReleaseContradiction {
        round,
        freeze: Hash64::from_bytes(freeze),
        holder,
        evidence: Hash64::from_bytes(digest.finalize().into()),
    })
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::{Tb1Field, bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster, releases::Tb1ReleaseContext};
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn requires_two_valid_distinct_messages_from_the_original_freeze_and_key() {
        let keys = [1, 2, 3, 4].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
        let roster = keys.each_ref().map(|key| key.verification_key.clone());
        let coords = Tb1BootstrapPlan::coordinates();
        let reference = [10; 64];
        let freeze = [11; 64];
        let qualification = Tb1Qualification {
            round_ref: &reference,
            qual_root: [12; 64],
            roster: Tb1Roster { coordinates: &coords, holder_keys: &roster, f: 1 },
            preparation_deadline: 0,
            dealers: &[0, 1, 2],
        };
        let context = Tb1ReleaseContext { round_ref: &reference, qual_root: qualification.root(), freeze_id: freeze };
        let field = |n| {
            let mut bytes = [0; 66];
            bytes[65] = n;
            Tb1Field::from_bytes(&bytes).unwrap()
        };
        let a = [(0, field(1)), (1, field(2)), (2, field(3))];
        let b = [(0, field(1)), (1, field(2)), (2, field(4))];
        let first = Tb1HolderRelease { context, holder_slot: 0, shares: &a };
        let second = Tb1HolderRelease { shares: &b, ..first };
        let sign = |row| {
            let bytes = qualification.holder_release_message(row, &keys[0].verification_key, 4096).unwrap();
            ml_dsa_87::sign(&keys[0].signing_key, &bytes, RELEASE_CONTEXT, [5; 32]).unwrap()
        };
        let first_sig = sign(&first);
        let second_sig = sign(&second);
        let check = |freeze, rows, signatures| verify_scoped(&qualification, freeze, rows, signatures, 4096);
        let original = check(freeze, [&first, &second], [&first_sig, &second_sig]).unwrap();
        assert_eq!(original, check(freeze, [&second, &first], [&second_sig, &first_sig]).unwrap());
        assert!(check([0; 64], [&first, &second], [&first_sig, &second_sig]).is_err());
        assert!(check(freeze, [&first, &first], [&first_sig, &first_sig]).is_err());
        assert!(check(freeze, [&first, &second], [&second_sig, &first_sig]).is_err());
    }
}
