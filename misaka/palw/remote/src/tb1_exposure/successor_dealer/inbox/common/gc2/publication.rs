//! Normal GC2 dealer publications from the original encrypted custody.
//! There is no RPC-preview signing entry point. The native owner reconstructs
//! freeze statements, and the native VSS reader supplies phase openings.
use super::*;
use crate::tb1_exposure::{Tb1CustodyError, binding, stable_import_epoch, worker::ReleaseOutbox};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_native_resource_v1::{NativeDecodeErrorV1, reserve_native_pending_requests_v1},
    palw_tb1::{
        publication::gc2::freeze_consent::{FREEZE_CONSENT_DOMAIN, FreezeConsentStatement, FreezeConsentVote},
        vss_public::{
            VSS_PUBLIC_CONTEXT,
            funding::MAX_PACKET_BYTES,
            gc2::{Gc2VssError, Gc2VssHistory},
        },
    },
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature};

fn phase_error(why: Gc2VssError) -> io::Error {
    match why {
        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    }
}

fn private_scope(profile: Hash64, round: Hash64) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/private-exchange/v2")
            .chain_update(profile.as_byte_slice())
            .chain_update(round.as_byte_slice())
            .finalize()
            .into(),
    )
}

fn current(native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
    if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
        return Err(Tb1CustodyError::ViewChanged { tip }.into());
    }
    Ok(())
}
fn read_packet(path: &Path, size: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(why),
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() != size as u64 {
        return Err(invalid("invalid GC2 original signed packet extent"));
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size + 1).map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 packet allocation unavailable"))?;
    file.take(size as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != size {
        return Err(invalid("GC2 signed packet changed during read"));
    }
    Ok(Some(bytes))
}

impl DealerCustody<'_> {
    /// Emit one holder's actual public complaints/correction/consistency.
    /// A journal reservation omits the fork-specific cut, so a fork cannot
    /// obtain another signed message for the same original destination.
    pub fn with_public_packets(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        history: &Gc2VssHistory,
        dealer: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        mut emit: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<usize> {
        current(native, tip, epoch)?;
        if history.parent() != tip
            || history.round_ref() != self.round.as_bytes()
            || key.verification_key.as_slice() != self.holder_key.as_slice()
        {
            return Err(invalid("GC2 public packet differs from original custody"));
        }
        let mut journal = self.resume_release_journal(storage)?;
        journal.observe_branch(native)?;
        let lease = reserve_native_pending_requests_v1((4 * MAX_PACKET_BYTES) as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let count = self.with_holder(dealer, storage, |holder, coefficients| {
            holder
                .with_gc2_messages(history, coefficients, |message| {
                    current(native, tip, epoch)?;
                    let phase = *message.get(144).ok_or_else(|| invalid("short GC2 public phase message"))?;
                    let destination = if phase < 2 {
                        u32::from_be_bytes(
                            message.get(145..149).ok_or_else(|| invalid("short GC2 public destination"))?.try_into().unwrap(),
                        )
                    } else {
                        0
                    };
                    let name = format!("gc2-public-{dealer}-{}-{phase}-{destination}", self.seat);
                    retain_once(&self.directory, &format!("{name}.reserved"), message)?;
                    current(native, tip, epoch)?;
                    let expected = message.len().checked_add(4627).ok_or_else(|| invalid("GC2 phase packet length overflow"))?;
                    let packet = if let Some(saved) = read_packet(&self.directory.join(format!("{name}.signed")), expected)? {
                        saved
                    } else {
                        let signature = ml_dsa_87::sign(&key.signing_key, message, VSS_PUBLIC_CONTEXT, [0; 32])
                            .map_err(|_| invalid("GC2 VSS public signing failed"))?;
                        let mut packet = Vec::with_capacity(expected);
                        packet.extend_from_slice(message);
                        packet.extend_from_slice(signature.as_slice());
                        retain_once(&self.directory, &format!("{name}.signed"), &packet)?;
                        packet
                    };
                    if packet.get(..message.len()) != Some(message) {
                        return Err(invalid("GC2 public outbox changes the originally reserved message"));
                    }
                    let signature = MLDSA87Signature::new(packet[message.len()..].try_into().unwrap());
                    ml_dsa_87::portable::verify(&key.verification_key, message, VSS_PUBLIC_CONTEXT, &signature)
                        .map_err(|_| invalid("invalid retained GC2 VSS signature"))?;
                    if let Some(lease) = &lease {
                        lease.materialized_v1();
                    }
                    current(native, tip, epoch)?;
                    emit(&packet)
                })
                .map_err(phase_error)
        })?;
        current(native, tip, epoch)?;
        Ok(count)
    }

    /// Prepare a real Ready only after all private cross-checks and native
    /// public outcomes agree. The existing encrypted share and signed outbox
    /// survive restart; missing prior custody never manufactures a new share.
    pub fn ready_packet(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        history: &Gc2VssHistory,
        dealer: usize,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<Option<Vec<u8>>> {
        current(native, tip, epoch)?;
        if history.parent() != tip
            || history.round_ref() != self.round.as_bytes()
            || key.verification_key.as_slice() != self.holder_key.as_slice()
        {
            return Err(invalid("GC2 Ready differs from original dealer custody"));
        }
        let mut journal = self.resume_release_journal(storage)?;
        let outbox = ReleaseOutbox::open(&self.directory)?;
        self.with_holder(dealer, storage, |holder, _| {
            journal.publish_gate_c_ready(native, tip, epoch, holder, history, key, storage, &outbox)
        })
    }

    /// A native owner, never a wire statement or operator-supplied selection,
    /// reconstructs the exact assignment lock before each signing attempt.
    pub fn freeze_consent_vote(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        slot: Hash64,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<Option<(FreezeConsentStatement, [u8; 4628])>> {
        current(native, tip, epoch)?;
        let Some(statement) = native.palw_gc2_freeze_statement_v1(tip, slot)? else { return Ok(None) };
        let private_scope = private_scope(statement.protocol_profile, statement.round);
        if statement.round != self.round
            || private_scope != self.private_scope
            || key.verification_key.as_slice() != self.holder_key.as_slice()
        {
            return Err(invalid("GC2 freeze statement differs from original custody scope"));
        }
        let now = native.get_header(tip).map_err(io::Error::other)?.daa_score;
        let message = statement.signing_message_at(now)?;
        let mut journal = self.resume_release_journal(storage)?;
        journal.observe_branch(native)?;
        if journal.id != binding(statement.round.as_byte_slice(), self.holder_key)? {
            return Err(invalid("GC2 freeze journal changed"));
        }
        let keys = self.roster_keys.each_ref().map(|key| key.as_slice().try_into().unwrap());
        let signed = retained_freeze_vote(&self.directory, self.seat, &keys, key, &statement, message)?;
        current(native, tip, epoch)?;
        if native.palw_gc2_freeze_statement_v1(tip, slot)? != Some(statement) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "native GC2 freeze assignment changed"));
        }
        Ok(Some((statement, signed)))
    }
    /// Reopen only the original encrypted shares and sign within the native
    /// publication callback. A preview, a Ready packet, or a local outbox is
    /// never sufficient to authorize release.
    pub fn release_packet(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        slot: Hash64,
        history: &Gc2VssHistory,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::{
            ready_carrier,
            release_batch_carrier::{self, PublishedRelease},
            releases::{Tb1HolderRelease, Tb1ReleaseContext},
        };
        current(native, tip, epoch)?;
        if history.parent() != tip
            || history.round_ref() != self.round.as_bytes()
            || key.verification_key.as_slice() != self.holder_key.as_slice()
        {
            return Err(invalid("GC2 release differs from original dealer custody"));
        }
        let expected = history.with_qualification(|qualified| Ok(qualified.root())).map_err(phase_error)?;
        let Some(expected) = expected else { return Ok(None) };
        let lease = reserve_native_pending_requests_v1(
            (8 * ready_carrier::READY_PACKET_BYTES + 4 * release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES) as u64,
        )
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let mut journal = self.resume_release_journal(storage)?;
        let outbox = ReleaseOutbox::open(&self.directory)?;
        let mut packet = None;
        let found = native.palw_gc2_with_publication_v1(tip, slot, &mut |publication| {
            if packet.is_some() {
                return Err(invalid("native GC2 publication callback repeated"));
            }
            current(native, tip, epoch)?;
            let scope = private_scope(publication.protocol_profile(), self.round);
            let qualified = publication.qualification();
            if scope != self.private_scope
                || qualified.round_ref() != self.round.as_byte_slice()
                || qualified.root() != expected
                || qualified.dealers().len() > 4
            {
                return Err(invalid("native GC2 qualification differs from original custody"));
            }
            let mut shares = Vec::new();
            shares
                .try_reserve_exact(qualified.dealers().len())
                .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 release shares allocation unavailable"))?;
            let round = self.round.as_bytes();
            for &dealer in qualified.dealers() {
                let original = match outbox.read_ready(&round, self.seat as u32, dealer as u32, ready_carrier::READY_PACKET_BYTES) {
                    Ok(original) => original,
                    Err(why) if why.kind() == io::ErrorKind::NotFound => {
                        return Err(io::Error::new(io::ErrorKind::WouldBlock, "original GC2 Ready custody unavailable"));
                    }
                    Err(why) => return Err(why),
                };
                let ready = history
                    .verify_retained_ready(&original, dealer, self.seat)
                    .map_err(phase_error)?
                    .ok_or_else(|| invalid("retained GC2 Ready differs from the native public end"))?;
                shares.push((dealer, journal.recover_ready_share(&ready, storage)?));
            }
            let row = Tb1HolderRelease {
                context: Tb1ReleaseContext { round_ref: &round, qual_root: qualified.root(), freeze_id: publication.freeze_id() },
                holder_slot: self.seat,
                shares: &shares,
            };
            let signature = journal.sign_gate_c_release(
                native,
                publication,
                &row,
                release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES,
                key,
                [0; 32],
            )?;
            let signed = release_batch_carrier::encode_release_batch(
                &[PublishedRelease { row, signature: &signature }],
                1,
                release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES,
            )
            .map_err(|_| invalid("GC2 release packet encoding failed"))?;
            outbox.publish_signed_release(&round, self.seat as u32, self.holder_key, &signed)?;
            let saved = outbox.read(&round, self.seat as u32, signed.len())?;
            if saved != signed {
                return Err(invalid("GC2 release outbox changes the original signed bytes"));
            }
            if let Some(lease) = &lease {
                lease.materialized_v1();
            }
            current(native, tip, epoch)?;
            packet = Some(saved);
            Ok(())
        })?;
        current(native, tip, epoch)?;
        if found != packet.is_some() {
            return Err(invalid("native GC2 publication result differs from its callback"));
        }
        Ok(packet)
    }

    /// Observation is independent of a current signing opportunity and keeps
    /// an already exposed close latched after a native branch withdrawal.
    pub fn observe_release_branch(&self, native: &dyn ConsensusApi, profile: Hash64, storage: &[u8; 32]) -> io::Result<()> {
        if private_scope(profile, self.round) != self.private_scope {
            return Err(invalid("GC2 exposure observation scope differs from original custody"));
        }
        self.resume_release_journal(storage)?.observe_gate_c_branch(native, profile, self.round.as_byte_slice())
    }
}

fn freeze_name(statement: &FreezeConsentStatement) -> String {
    let id = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/freeze-custody-key/v1")
            .chain_update(statement.protocol_profile.as_byte_slice())
            .chain_update(statement.round.as_byte_slice())
            .finalize()
            .into(),
    );
    format!("gc2-freeze-{id}")
}

/// The caller holds the original holder journal's exclusive flock and has
/// reconstructed the statement from native state. This is a local persistence
/// helper; it is not a way to authenticate an operator-supplied assignment.
fn retained_freeze_vote(
    directory: &Path,
    seat: usize,
    keys: &[[u8; 2592]; 4],
    key: &MLDSA87KeyPair,
    statement: &FreezeConsentStatement,
    message: Hash64,
) -> io::Result<[u8; 4628]> {
    if seat >= 4 || keys[seat].as_slice() != key.verification_key.as_slice() || message != statement.message()? {
        return Err(invalid("GC2 freeze local signer or message differs"));
    }
    let lease = reserve_native_pending_requests_v1(4 * (850 + 4628))
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    let bytes = borsh::to_vec(statement)?;
    let name = freeze_name(statement);
    retain_once(directory, &format!("{name}.reserved"), &bytes)?;
    let signed: [u8; 4628] = if let Some(raw) = read_packet(&directory.join(format!("{name}.signed")), 4628)? {
        raw.try_into().map_err(|_| invalid("invalid retained GC2 freeze vote"))?
    } else {
        let signature = ml_dsa_87::sign(&key.signing_key, message.as_byte_slice(), FREEZE_CONSENT_DOMAIN, [0; 32])
            .map_err(|_| invalid("GC2 freeze consent signing failed"))?;
        let mut raw = [0; 4628];
        raw[0] = seat as u8;
        raw[1..].copy_from_slice(signature.as_slice());
        retain_once(directory, &format!("{name}.signed"), &raw)?;
        raw
    };
    if let Some(lease) = &lease {
        lease.materialized_v1();
    }
    statement.check_signature(keys, FreezeConsentVote { seat: signed[0], signature: signed[1..].try_into().unwrap() })?;
    if signed[0] as usize != seat {
        return Err(invalid("retained GC2 freeze signer seat changed"));
    }
    Ok(signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn statement() -> FreezeConsentStatement {
        let h = Hash64::from_u64_word;
        FreezeConsentStatement {
            version: 1,
            protocol_profile: h(1),
            dealer_profile: h(2),
            round: h(3),
            authorization: h(4),
            preparation: h(5),
            qualification: h(6),
            original: h(7),
            g14: h(8),
            frozen_selection: h(9),
            selection_policy: h(10),
            close: h(11),
            security_parent: h(12),
            freeze_id: h(13),
            release_from_daa: 20,
            deadline_exclusive_daa: 40,
        }
    }
    #[test]
    fn gc2_freeze_resume_preserves_signature_and_refuses_another_assignment() {
        let root = tempfile::tempdir().unwrap();
        let pairs = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let keys = pairs.each_ref().map(|key| key.verification_key.as_slice().try_into().unwrap());
        let s = statement();
        let first = retained_freeze_vote(root.path(), 0, &keys, &pairs[0], &s, s.message().unwrap()).unwrap();
        assert_eq!(retained_freeze_vote(root.path(), 0, &keys, &pairs[0], &s, s.message().unwrap()).unwrap(), first);
        let mut other = s;
        other.frozen_selection = Hash64::from_u64_word(90);
        assert!(retained_freeze_vote(root.path(), 0, &keys, &pairs[0], &other, other.message().unwrap()).is_err());
        assert!(retained_freeze_vote(root.path(), 0, &keys, &pairs[1], &s, s.message().unwrap()).is_err());
        let path = root.path().join(format!("{}.signed", freeze_name(&s)));
        let mut changed = first;
        changed[1] ^= 1;
        std::fs::write(&path, changed).unwrap();
        assert!(retained_freeze_vote(root.path(), 0, &keys, &pairs[0], &s, s.message().unwrap()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), changed);
    }
    #[test]
    fn gc2_freeze_resumes_only_the_reserved_preimage_after_interruption() {
        let root = tempfile::tempdir().unwrap();
        let pairs = [5, 6, 7, 8].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let keys = pairs.each_ref().map(|key| key.verification_key.as_slice().try_into().unwrap());
        let s = statement();
        let name = freeze_name(&s);
        assert!(name.len() + 9 < 255);
        retain_once(root.path(), &format!("{name}.reserved"), &borsh::to_vec(&s).unwrap()).unwrap();
        let resumed = retained_freeze_vote(root.path(), 2, &keys, &pairs[2], &s, s.message().unwrap()).unwrap();
        assert_eq!(resumed[0], 2);
        let mut scope = s;
        scope.protocol_profile = Hash64::from_u64_word(91);
        assert_ne!(freeze_name(&scope), name);
        let capacity = NativeDecodeErrorV1::Resource(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<
            Gc2VssHistory,
        >("VSS", "local capacity"));
        assert_eq!(phase_error(capacity).kind(), io::ErrorKind::WouldBlock);
    }
}
