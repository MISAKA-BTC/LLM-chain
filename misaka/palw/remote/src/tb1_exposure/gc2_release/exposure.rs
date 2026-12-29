//! Exposure custody for the explicitly consented GC2 publication gate.
//! It shares the enrolled holder's exclusive journal lock and atomic/fsync
//! writer, but never records a GC2 grant as legacy branch finality.
use super::*;
use crate::tb1_exposure::{binding, signed_original, stable_import_epoch};
use crate::tb1_exposure::successor_dealer::common::retain_once;
use kaspa_consensus_core::{Hash64, palw_native_resource_v1::reserve_native_pending_requests_v1};
use sha3::{Digest, Sha3_512};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}};

const MAGIC: &[u8; 8] = b"GC2EXP01";
const HEADER: usize = 348;
const RECORD_OVERHEAD: usize = HEADER + 64;
const MESSAGE_LIMIT: usize = 4 + 64 + 2 * 64 + 2 * 4 + 4 * (4 + 66);

fn invalid(reason: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, reason) }
fn name(profile: Hash64, round: &[u8]) -> String {
    let id = Hash64::from_bytes(Sha3_512::new()
        .chain_update(b"MISAKA/PALW/GC2/TB1/exposure-custody-key/v1")
        .chain_update(profile.as_byte_slice()).chain_update(round).finalize().into());
    format!("gc2-exposure-{id}")
}
fn paths(journal: &Tb1ExposureJournal, profile: Hash64, round: &[u8]) -> io::Result<(PathBuf, String)> {
    if round.len() != 64 || profile == Hash64::default() || binding(round, &journal.key)? != journal.id {
        return Err(invalid("GC2 exposure scope differs from the original holder journal"));
    }
    let root = journal.path.parent().ok_or_else(|| invalid("GC2 journal directory is unavailable"))?;
    Ok((root.to_path_buf(), name(profile, round)))
}
fn read(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(why),
    };
    let size = usize::try_from(file.metadata()?.len()).map_err(|_| invalid("GC2 exposure length overflow"))?;
    if !file.metadata()?.is_file() || size > max { return Err(invalid("invalid GC2 retained exposure extent")); }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size + 1).map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 exposure allocation unavailable"))?;
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != size { return Err(invalid("GC2 exposure changed during read")); }
    Ok(Some(bytes))
}
fn original_close(raw: &[u8], profile: Hash64, round: &[u8]) -> io::Result<Hash64> {
    if raw.len() < RECORD_OVERHEAD || !raw.starts_with(MAGIC) || &raw[8..72] != profile.as_byte_slice()
        || &raw[72..136] != round
        || u32::from_le_bytes(raw[344..348].try_into().unwrap()) as usize != raw.len() - RECORD_OVERHEAD
        || Sha3_512::digest(&raw[..raw.len() - 64]).as_slice() != &raw[raw.len() - 64..]
    { return Err(invalid("invalid original GC2 exposure record")); }
    Ok(Hash64::from_bytes(raw[136..200].try_into().unwrap()))
}
fn frame(profile: Hash64, round: &[u8], freeze: Tb1HolderFreeze, message: &[u8]) -> io::Result<Vec<u8>> {
    if round.len() != 64 || message.len() > MESSAGE_LIMIT { return Err(invalid("oversized GC2 exposure message")); }
    let mut bytes = Vec::with_capacity(RECORD_OVERHEAD + message.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(profile.as_byte_slice());
    bytes.extend_from_slice(round);
    bytes.extend_from_slice(freeze.accepting_block.as_byte_slice());
    bytes.extend_from_slice(&freeze.qual_root);
    bytes.extend_from_slice(&freeze.freeze_id);
    bytes.extend_from_slice(&freeze.release_from_daa.to_le_bytes());
    bytes.extend_from_slice(&freeze.deadline_exclusive_daa.to_le_bytes());
    bytes.extend_from_slice(&(message.len() as u32).to_le_bytes());
    bytes.extend_from_slice(message);
    let checksum = Sha3_512::digest(&bytes);
    bytes.extend_from_slice(&checksum);
    Ok(bytes)
}

pub(super) fn observe(journal: &mut Tb1ExposureJournal, native: &dyn ConsensusApi, profile: Hash64, round: &[u8]) -> io::Result<()> {
    journal.check_halt()?;
    journal.check_journal_path()?;
    let lease = reserve_native_pending_requests_v1((3 * (RECORD_OVERHEAD + MESSAGE_LIMIT) + 3 * 4627) as u64)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    let (root, name) = paths(journal, profile, round)?;
    if read(&root.join(format!("{name}.halt")), 64)?.is_some() {
        return Err(invalid("original GC2 exposure is permanently halted after branch detachment"));
    }
    let Some(raw) = read(&root.join(format!("{name}.reserved")), RECORD_OVERHEAD + MESSAGE_LIMIT)? else {
        let orphan = !signed_original::missing(&root.join(format!("{name}.signature")))?;
        return signed_original::unused(&root, &name, orphan);
    };
    let close = original_close(&raw, profile, round)?;
    if let Some(lease) = &lease { lease.materialized_v1(); }
    let epoch = stable_import_epoch(native)?;
    let tip = native.get_sink();
    let selected = native.is_chain_ancestor_of(close, tip).map_err(io::Error::other)?;
    if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
        return Err(Tb1CustodyError::ViewChanged {tip}.into());
    }
    if !selected {
        retain_once(&root, &format!("{name}.halt"), &Sha3_512::digest(&raw))?;
        return Err(Tb1CustodyError::DifferentBranch.into());
    }
    if let Some(saved) = read(&root.join(format!("{name}.signature")), 4627)? {
        let signature = MLDSA87Signature::new(saved.try_into().map_err(|_| invalid("invalid original GC2 signature extent"))?);
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&journal.key, &raw[HEADER..raw.len() - 64],
            kaspa_consensus_core::palw_tb1::signatures::RELEASE_CONTEXT, &signature)
            .map_err(|_| invalid("original GC2 exposure signature differs"))?;
        signed_original::pin(&root, &name, &raw, signature.as_slice())?;
    } else {
        // A pre-upgrade reservation could have had a published signature.
        return Err(invalid("SigningStateUncertain: missing original GC2 exposure signature"));
    }
    Ok(())
}

pub(super) fn sign(
    journal: &mut Tb1ExposureJournal, native: &dyn ConsensusApi,
    publication: &GateCPublication<'_>, row: &Tb1HolderRelease<'_>, byte_limit: usize,
    key: &MLDSA87KeyPair, randomness: [u8; 32],
) -> io::Result<MLDSA87Signature> {
    let qualified = publication.qualification();
    let profile = publication.protocol_profile();
    let round = qualified.round_ref();
    let window = publication.release_window();
    let freeze = Tb1HolderFreeze { accepting_block:publication.close(),qual_root:qualified.root(),
        freeze_id:publication.freeze_id(),release_from_daa:window.start,deadline_exclusive_daa:window.end };
    let lease = reserve_native_pending_requests_v1((8 * (RECORD_OVERHEAD + MESSAGE_LIMIT) + 3 * 4627) as u64)
        .map_err(|why|io::Error::new(io::ErrorKind::WouldBlock,why.to_string()))?;
    journal.check_halt()?;
    if journal.key.as_slice() != key.verification_key.as_slice() || qualified.roster().holder_keys.len() != 4
        || row.holder_slot != journal.slot as usize || row.context.freeze_id != freeze.freeze_id
    { return Err(invalid("GC2 release signer, roster, or freeze differs")); }
    observe(journal,native,profile,round)?;
    let epoch=stable_import_epoch(native)?;
    let tip=native.get_sink();
    let check=||->io::Result<()> {
        if native.get_sink()!=tip || stable_import_epoch(native)?!=epoch {
            return Err(Tb1CustodyError::ViewChanged {tip}.into());
        }
        check_observation(native,publication)?;
        let daa=native.get_header(tip).map_err(io::Error::other)?.daa_score;
        freeze.check_window(daa)?;
        Ok(())
    };
    check()?;
    let message=qualified.holder_release_message(row,&journal.key,byte_limit.min(MESSAGE_LIMIT))
        .map_err(Tb1CustodyError::InvalidRelease)?;
    let original=frame(profile,round,freeze,&message)?;
    let (root,name)=paths(journal,profile,round)?;
    let saved=read(&root.join(format!("{name}.signature")),4627)?;
    let prior=!signed_original::missing(&root.join(format!("{name}.reserved")))?;
    if prior!=saved.is_some(){return Err(invalid("SigningStateUncertain: partial GC2 exposure pair"));}
    retain_once(&root,&format!("{name}.reserved"),&original)?;
    check()?;
    let signature=if let Some(bytes)=saved {
        MLDSA87Signature::new(bytes.try_into().map_err(|_|invalid("invalid retained GC2 release signature"))?)
    } else {
        signed_original::begin(&root,&name,&original)?;
        let signature=kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key,&message,
            kaspa_consensus_core::palw_tb1::signatures::RELEASE_CONTEXT,randomness)
            .map_err(|_|invalid("GC2 release signing failed"))?;
        retain_once(&root,&format!("{name}.signature"),signature.as_slice())?;
        signature
    };
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&journal.key,&message,
        kaspa_consensus_core::palw_tb1::signatures::RELEASE_CONTEXT,&signature)
        .map_err(|_|invalid("invalid original GC2 release signature"))?;
    if let Some(lease)=&lease {lease.materialized_v1();}
    observe(journal,native,profile,round)?;
    check()?;
    journal.check_journal_path()?;
    Ok(signature)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gc2_exposure_retains_the_full_original_scope_and_never_overwrites_it() {
        let h=Hash64::from_u64_word; let root=tempfile::tempdir().unwrap();
        let freeze=Tb1HolderFreeze {accepting_block:h(3),qual_root:[4;64],freeze_id:[5;64],release_from_daa:10,deadline_exclusive_daa:20};
        let round=h(2).as_bytes();let bytes=frame(h(1),&round,freeze,&[9;20]).unwrap();
        assert_eq!(bytes.len(),RECORD_OVERHEAD+20);
        assert_eq!(original_close(&bytes,h(1),&round).unwrap(),h(3));
        assert!(original_close(&bytes,h(6),&round).is_err());
        assert!(original_close(&bytes,h(1),h(7).as_byte_slice()).is_err());
        let label=name(h(1),&round);assert!(label.len()+10<255);
        retain_once(root.path(),&format!("{label}.reserved"),&bytes).unwrap();
        retain_once(root.path(),&format!("{label}.reserved"),&bytes).unwrap();
        let other=frame(h(1),&round,Tb1HolderFreeze {accepting_block:h(8),..freeze},&[9;20]).unwrap();
        assert!(retain_once(root.path(),&format!("{label}.reserved"),&other).is_err());
        assert_eq!(read(&root.path().join(format!("{label}.reserved")),RECORD_OVERHEAD+MESSAGE_LIMIT).unwrap().unwrap(),bytes);
        assert_ne!(name(h(8),&round),label);
        let mut corrupt=bytes.clone();corrupt[140]^=1;
        assert!(original_close(&corrupt,h(1),&round).is_err());
        let mut trailing=bytes.clone();trailing.push(0);
        assert!(original_close(&trailing,h(1),&round).is_err());
    }
}
