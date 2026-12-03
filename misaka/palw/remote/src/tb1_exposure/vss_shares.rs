//! Holder-local VSS output. Only the matching terminal transcript can reopen
//! a dealer's share. The operator retains a separate 32-byte storage key.
use super::{Tb1CustodyError, Tb1ExposureJournal, binding, invalid, options, stable_import_epoch};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{
        Tb1Field,
        bootstrap::Tb1BootstrapPlan,
        freeze::Tb1MiningPurpose,
        qualification::{Tb1Ready, Tb1VssEnd},
        vss_holder::VssHolder,
        vss_public::VssPublicWindow,
    },
};
use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::PathBuf,
};

const SHARE_BYTES: usize = 66;
const SALT_BYTES: usize = 32;
const END_BYTES: usize = 128;
const RECORD_BYTES: usize = END_BYTES + SALT_BYTES + SHARE_BYTES + 16;

// Each encryption derives a single-use AEAD key with a fresh random salt.
pub(super) fn record_key(storage_key: &[u8; 32], salt: &[u8], context: &[u8]) -> io::Result<aead::LessSafeKey> {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(storage_key);
    let info = [context];
    let okm = prk.expand(&info, &aead::CHACHA20_POLY1305).map_err(|_| invalid("VSS share key derivation failed"))?;
    Ok(aead::LessSafeKey::new(okm.into()))
}

impl Tb1ExposureJournal {
    fn share_path(&self, round: &[u8], dealer: usize) -> io::Result<PathBuf> {
        self.check_halt()?;
        self.check_journal_path()?;
        if binding(round, &self.key)? != self.id {
            return Err(invalid("VSS share differs from holder enrollment"));
        }
        let dealer = u32::try_from(dealer).map_err(|_| invalid("VSS dealer slot overflow"))?;
        Ok(self.path.with_extension(format!("tb1-dealer-{dealer}")))
    }

    fn share_context(&self, dealer: usize, end: Tb1VssEnd) -> Vec<u8> {
        let mut context = b"MISAKA/private/TB1/local-share/v1".to_vec();
        context.extend_from_slice(&self.id);
        context.extend_from_slice(&self.slot.to_be_bytes());
        context.extend_from_slice(&(dealer as u32).to_be_bytes());
        context.extend_from_slice(&end.transcript_root);
        context.extend_from_slice(&end.end_anchor);
        context
    }

    /// Recover the local field element for the authenticated Ready context.
    /// The caller must still pass ordinary selected-close custody to release it.
    pub fn recover_ready_share(&self, ready: &Tb1Ready<'_>, storage_key: &[u8; 32]) -> io::Result<Tb1Field> {
        if ready.holder_slot != self.slot as usize {
            return Err(invalid("VSS share differs from enrolled slot"));
        }
        let (end, share) = self.read_share(ready.round_ref, ready.dealer_slot, storage_key)?;
        if end != ready.end {
            return Err(invalid("stored VSS terminal record differs"));
        }
        Ok(share)
    }

    fn read_share(&self, round: &[u8], dealer: usize, storage_key: &[u8; 32]) -> io::Result<(Tb1VssEnd, Tb1Field)> {
        let path = self.share_path(round, dealer)?;
        let mut file = options().open(&path)?;
        let held = file.metadata()?;
        if !held.is_file() || held.len() != RECORD_BYTES as u64 {
            return Err(invalid("invalid stored VSS share length"));
        }
        let mut record = [0; RECORD_BYTES];
        file.read_exact(&mut record)?;
        let (encoded, body) = record.split_at_mut(END_BYTES);
        let end = Tb1VssEnd { transcript_root: encoded[..64].try_into().unwrap(), end_anchor: encoded[64..].try_into().unwrap() };
        let context = self.share_context(dealer, end);
        let (salt, sealed) = body.split_at_mut(SALT_BYTES);
        let plain = record_key(storage_key, salt, &context)?
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&context), sealed)
            .map_err(|_| invalid("stored VSS share authentication failed"))?;
        let share = Tb1Field::from_bytes((&*plain).try_into().map_err(|_| invalid("invalid stored VSS share"))?)
            .ok_or_else(|| invalid("noncanonical stored VSS share"))?;
        file.sync_all()?;
        self.directory.sync_all()?;
        let named = std::fs::symlink_metadata(&path)?;
        if (named.dev(), named.ino()) != (held.dev(), held.ino()) {
            return Err(invalid("stored VSS share path changed"));
        }
        self.check_journal_path()?;
        Ok((end, share))
    }

    fn retain_ready_share(&self, share: Tb1Field, ready: &Tb1Ready<'_>, storage_key: &[u8; 32]) -> io::Result<()> {
        let path = self.share_path(ready.round_ref, ready.dealer_slot)?;
        let context = self.share_context(ready.dealer_slot, ready.end);
        // All writers hold the round journal's exclusive lease. A killed
        // writer can leave at most one unpublished staging name per dealer.
        let pending = self.path.with_extension(format!("tb1-dealer-{}.pending", ready.dealer_slot));
        let clear_pending = || -> io::Result<()> {
            match std::fs::remove_file(&pending) {
                Ok(()) => self.directory.sync_all(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        };
        match self.recover_ready_share(ready, storage_key) {
            Ok(saved) if saved == share => return clear_pending(),
            Ok(_) => return Err(invalid("conflicting stored VSS share")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => clear_pending()?,
            Err(e) => return Err(e),
        }
        let mut salt = [0; SALT_BYTES];
        SystemRandom::new().fill(&mut salt).map_err(|_| io::Error::other("VSS share entropy unavailable"))?;
        let mut sealed = share.to_bytes().to_vec();
        record_key(storage_key, &salt, &context)?
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(&context), &mut sealed)
            .map_err(|_| invalid("VSS share encryption failed"))?;
        let mut temp = options().create_new(true).open(&pending)?;
        temp.write_all(&ready.end.transcript_root)?;
        temp.write_all(&ready.end.end_anchor)?;
        temp.write_all(&salt)?;
        temp.write_all(&sealed)?;
        temp.sync_all()?;
        std::fs::hard_link(&pending, &path)?;
        if self.recover_ready_share(ready, storage_key)? != share {
            return Err(invalid("conflicting stored VSS share"));
        }
        clear_pending()
    }

    /// Reopen the qualified dealers' local shares against the original
    /// bootstrap schedule and their selected native VSS terminal records.
    pub fn sign_stored_bootstrap_release(
        &mut self,
        native: &dyn ConsensusApi,
        close: Hash64,
        purpose: Tb1MiningPurpose,
        plan: &Tb1BootstrapPlan,
        storage_key: &[u8; 32],
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<Vec<u8>> {
        self.observe_branch(native)?;
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let selected = native.palw_tb1_holder_freeze(tip, close, purpose)?;
        let round = selected.prepared.round();
        let id = round.id();
        if !plan.rounds(round.chain_id)?.iter().any(|r| r.id() == id) {
            return Err(invalid("stored TB1 release differs from native bootstrap schedule"));
        }
        let qualification = selected.prepared.bootstrap()?;
        let mut shares = Vec::with_capacity(qualification.dealers().len());
        for &dealer in qualification.dealers() {
            let (terminal, value) = self.read_share(&id, dealer, storage_key)?;
            let anchor = Hash64::from_bytes(terminal.end_anchor);
            if native.get_header(anchor).map_err(io::Error::other)?.blue_score != plan.consistent_blue
                || !native.is_chain_ancestor_of(anchor, close).map_err(io::Error::other)?
            {
                return Err(invalid("stored TB1 share belongs to a different VSS end"));
            }
            shares.push((dealer, value));
        }
        self.sign_resolved_release_packet(native, tip, epoch, close, &selected, &shares, key, randomness)
    }

    /// Produce a SCHEDULE Ready packet only after a durable, authenticated local share exists.
    pub fn sign_schedule_ready(
        &mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, holder: &VssHolder<'_>,
        round: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleRound,
        timing: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleTimingPlan,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair, storage: &[u8; 32], max_span: u64, max_entries: usize,
    ) -> io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::{ready_carrier, signatures};
        let check = || -> io::Result<()> {
            if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
                return Err(Tb1CustodyError::ViewChanged { tip }.into());
            }
            Ok(())
        };
        check()?;
        self.observe_branch(native)?;
        let id = round.round_ref().as_bytes();
        if self.key.as_slice() != key.verification_key.as_slice() || self.id != binding(&id, &self.key)? {
            return Err(invalid("SCHEDULE Ready differs from the enrolled journal"));
        }
        let result = holder.schedule_ready(native, tip, round, timing, self.slot, &self.key, max_span, max_entries)?;
        check()?;
        let Some((share, ready)) = result else { return Ok(None) };
        self.retain_ready_share(share, &ready, storage)?;
        check()?;
        let message = signatures::ready_message(&ready, ready_carrier::READY_MESSAGE_BYTES).ok_or_else(|| invalid("invalid SCHEDULE Ready message"))?;
        let sig = libcrux_ml_dsa::ml_dsa_87::sign(&key.signing_key, &message, signatures::READY_CONTEXT, [0; 32])
            .map_err(|_| invalid("SCHEDULE Ready signing failed"))?;
        let packet = ready_carrier::encode_ready(&Tb1Ready { signature: sig.as_slice(), ..ready })
            .ok_or_else(|| invalid("invalid SCHEDULE Ready packet"))?;
        ready_carrier::verify_ready_packet(&packet, &id, self.slot, holder.dealer_slot(), &self.key)
            .ok_or_else(|| invalid("SCHEDULE Ready signature mismatch"))?;
        check()?;
        Ok(Some(packet))
    }

    /// Return an unsigned Ready only after VSS verification and durable local
    /// retention of the exact (possibly dealer-corrected) share.
    pub fn retain_vss_ready<'a>(
        &mut self,
        native: &dyn ConsensusApi,
        holder: &'a VssHolder<'_>,
        round: &kaspa_consensus_core::palw_tb1::freeze::Tb1MiningRound,
        end: Hash64,
        plan: &Tb1BootstrapPlan,
        exchange_end: Hash64,
        storage_key: &[u8; 32],
    ) -> io::Result<Option<Tb1Ready<'a>>> {
        self.observe_branch(native)?;
        if !holder.matches_enrollment(round, self.slot, &self.key) || binding(&round.id(), &self.key)? != self.id {
            return Err(invalid("VSS holder differs from enrolled round or roster"));
        }
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        if !native.is_chain_ancestor_of(end, tip).map_err(io::Error::other)? {
            return Err(Tb1CustodyError::DifferentBranch.into());
        }
        if !plan.rounds(round.chain_id)?.iter().any(|r| r.id() == round.id())
            || native.get_header(exchange_end).map_err(io::Error::other)?.blue_score != plan.exchange_blue
            || native.get_header(end).map_err(io::Error::other)?.blue_score != plan.consistent_blue
        {
            return Err(invalid("VSS exchange differs from enrolled schedule"));
        }
        let window = VssPublicWindow {
            exchange_end,
            complaints_end: plan.complaint_blue,
            reveals_end: plan.reveal_blue,
            consistent_end: plan.consistent_blue,
        };
        if native.get_header(tip).map_err(io::Error::other)?.blue_score >= plan.ready_blue {
            return Err(Tb1CustodyError::DeadlineElapsed.into());
        }
        let output = holder.ready(native, end, window, plan.consistent_blue - plan.exchange_blue)?;
        let check = || -> io::Result<()> {
            if stable_import_epoch(native)? != epoch || native.get_sink() != tip {
                return Err(Tb1CustodyError::ViewChanged { tip }.into());
            }
            Ok(())
        };
        check()?;
        let Some((share, ready)) = output else { return Ok(None) };
        self.retain_ready_share(share, &ready, storage_key)?;
        check()?;
        Ok(Some(ready))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::qualification::Tb1VssEnd;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn reopen_requires_matching_enrollment_terminal_context_and_storage_key() {
        let public = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([9; 32]).verification_key;
        let ready = Tb1Ready {
            round_ref: &[7; 64],
            dealer_slot: 1,
            holder_slot: 2,
            signature: &[],
            position: 0,
            end: Tb1VssEnd { transcript_root: [3; 64], end_anchor: [4; 64] },
        };
        let key = [11; 32];
        let share = Tb1Field::from_bytes(&[1; SHARE_BYTES]).unwrap();
        const CHILD: &str = "MISAKA_TB1_TEST_RECOVER_SHARE";
        if let Some(path) = std::env::var_os(CHILD) {
            let journal = Tb1ExposureJournal::resume(std::path::Path::new(&path), ready.round_ref, &public, 2).unwrap();
            assert_eq!(journal.recover_ready_share(&ready, &key).unwrap(), share);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        Tb1ExposureJournal::provision(dir.path(), ready.round_ref, &public, 2).unwrap();
        let open = || Tb1ExposureJournal::resume(dir.path(), ready.round_ref, &public, 2).unwrap();
        let journal = open();
        let pending = journal.path.with_extension("tb1-dealer-1.pending");
        std::fs::write(&pending, b"torn staging record").unwrap();
        journal.retain_ready_share(share, &ready, &key).unwrap();
        assert!(!pending.exists());
        let path = journal.share_path(ready.round_ref, ready.dealer_slot).unwrap();
        let record = std::fs::read(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        assert!(!record.windows(SHARE_BYTES).any(|chunk| chunk == share.to_bytes()));
        drop(journal);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tb1_exposure::vss_shares::tests::reopen_requires_matching_enrollment_terminal_context_and_storage_key"])
            .env(CHILD, dir.path())
            .output()
            .unwrap();
        assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stderr));
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        let reopened = open();
        assert_eq!(reopened.recover_ready_share(&ready, &key).unwrap(), share);
        // Crash after publication but before unlinking the staging name.
        std::fs::hard_link(&path, &pending).unwrap();
        reopened.retain_ready_share(share, &ready, &key).unwrap();
        assert!(!pending.exists());
        for other in [
            Tb1Ready { end: Tb1VssEnd { end_anchor: [8; 64], ..ready.end }, ..ready },
            Tb1Ready { end: Tb1VssEnd { transcript_root: [8; 64], ..ready.end }, ..ready },
            Tb1Ready { holder_slot: 1, ..ready },
            Tb1Ready { round_ref: &[8; 64], ..ready },
        ] {
            assert!(reopened.retain_ready_share(share, &other, &key).is_err());
        }
        assert!(reopened.recover_ready_share(&ready, &[12; 32]).is_err());
        assert!(reopened.retain_ready_share(Tb1Field::from_bytes(&[0; SHARE_BYTES]).unwrap(), &ready, &key).is_err());
        assert_eq!(record, std::fs::read(&path).unwrap());
        let mut changed = record;
        changed[RECORD_BYTES - 1] ^= 1;
        std::fs::write(&path, &changed).unwrap();
        assert!(reopened.retain_ready_share(share, &ready, &key).is_err());
        std::fs::write(&path, &changed[..10]).unwrap();
        assert!(reopened.recover_ready_share(&ready, &key).is_err());
    }
}
