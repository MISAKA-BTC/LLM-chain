//! Reopen only the exact pre-activation point audited by this process. The
//! original effective order, signing journals, physical archives and providers
//! remain evidence of the local four-DB audit. None can be supplied by a peer.
use super::*;
use crate::model::stores::utxo_set::UtxoSetStoreReader;
use kaspa_consensus_core::{
    header::{GC2_HEADER_VERSION, Header},
    palw_da_rcore_v1::palw_capture_owed_v1,
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::PalwStateV2Error,
};
use kaspa_database::prelude::StoreResultExt;
use kaspa_muhash::{MuHash, MuHashScheme};

fn check_header(header: &Header, expected: &BootstrapCommitments, activation: u64) -> io::Result<()> {
    header.check_gc2_extension_shape().map_err(invalid)?;
    if header.version == GC2_HEADER_VERSION || header.daa_score >= activation
        || (header.hash, header.blue_score, header.daa_score) != (expected.block, expected.blue_score, expected.daa_score)
        || kaspa_consensus_core::hashing::header::hash(header) != expected.block
        || header.utxo_commitment != expected.utxo_state || header.evm_commitment_root != expected.evm_state
    {
        return Err(invalid("staged header differs from the audited predecessor"));
    }
    Ok(())
}

fn check_execution(
    expected: &BootstrapCommitments, scheme: MuHashScheme, staged: &MuHash,
    active_evm: bool, executed_evm: Option<Hash64>,
) -> io::Result<()> {
    if staged.scheme() != scheme || staged.clone().finalize() != expected.utxo_state {
        return Err(invalid("staged UTXO scheme or full table differs from the audited predecessor"));
    }
    match (active_evm, executed_evm) {
        (true, None) => Err(unavailable("missing executed predecessor EVM state")),
        (true, Some(root)) if root == expected.evm_state => Ok(()),
        (false, None) if expected.evm_state == Hash64::default() => Ok(()),
        _ => Err(invalid("staged EVM execution differs from the audited predecessor")),
    }
}

fn check_native_roots(
    state: &PalwChainStateV2, legacy: &Params, stored: Hash64, audited: Hash64, committed: Hash64,
) -> io::Result<()> {
    // The trusted inner root is an opening of the post-state, not the
    // current header's PALW field (which commits its parent).
    if stored != audited || state.state_root() != stored || palw_committed_state_root_v2(state, legacy) != committed {
        return Err(invalid("staged PALW opening differs from audited and durable roots"));
    }
    Ok(())
}

fn check_maturity(state: &PalwChainStateV2, genesis: Hash64, staged: &DbUtxoSetStore) -> io::Result<()> {
    // Preserve read failures across the historical Option-valued lookup API.
    // In particular, an I/O failure is never evidence of a spent liability.
    let mut fault = None;
    let result = state.check_moe3_maturity_utxos(genesis, |outpoint| {
        if fault.is_some() { return None; }
        match UtxoSetStoreReader::get(staged, &outpoint).optional() {
            Ok(entry) => entry.map(|entry| (*entry).clone()),
            Err(error) => {
                fault = Some(crate::consensus::reader_store_io_error(error));
                None
            }
        }
    });
    if let Some(fault) = fault { return Err(fault); }
    result.map_err(|error| match &error {
        PalwStateV2Error::NativeResource(why) => super::recovery::availability::native(why.clone()),
        PalwStateV2Error::NativeContextUnavailable(_) => unavailable(error),
        _ => invalid(error),
    })
}

/// Reopen live native source bodies with the original deadlines. A compact
/// terminal receipt sharing a close with a live Claim need not retain a body.
fn retained_obligations(db: &Arc<DB>, state: &PalwChainStateV2, legacy: &Params, daa: u64) -> io::Result<(u64, u64)> {
    let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        legacy.net.to_string().as_bytes(), Some(legacy.genesis.hash),
    );
    let mut after = None;
    let mut retained = 0_u64;
    loop {
        let (page, next) = state.qf1_retained_original_page(after)?;
        for (claim, origin) in page {
            state.qf1_retention_end(claim).ok_or_else(|| invalid("missing predecessor material deadline"))?;
            retained = retained.checked_add(1).ok_or_else(|| invalid("retained predecessor count overflow"))?;
            if state.qf1_deadlines(claim).is_none() {
                legacy_close(db, state, claim, origin, legacy)?;
                continue;
            }
            let close = state.qf1_source_close(claim).ok_or_else(|| invalid("missing predecessor EXEC locator"))?;
            if !state.qf1_material_required_at_tip(claim)? { continue; }
            let original = state.qf1_retained_source_body(origin)?.ok_or_else(|| unavailable("staged Original body unavailable"))?;
            let exec = state.qf1_retained_source_body(close)?.ok_or_else(|| unavailable("staged EXEC body unavailable"))?;
            let award = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|e| invalid(e.reason()))?;
            if (award.reference.claim, award.reference.close) != (claim, close) {
                return Err(invalid("staged Original and EXEC retention references differ"));
            }
            HistoryWork::for_retention_audit_v1(chain.as_bytes(), state, claim, &original, &exec)
                .map_err(|e| match e {
                    NativeDecodeErrorV1::Resource(why) => super::recovery::availability::native(why),
                    NativeDecodeErrorV1::Decode(why) => invalid(why),
                })?.ok_or_else(|| unavailable("staged predecessor material opening unavailable"))?;
        }
        match next {
            None => break,
            Some(key) if after.is_none_or(|previous| key > previous) => after = Some(key),
            _ => return Err(invalid("staged predecessor material cursor did not advance")),
        }
    }
    let captures = state.claims_iter().filter(|(id, _)| palw_capture_owed_v1(state, legacy, **id, daa)).count();
    Ok((retained, captures as u64))
}

impl VerifiedBootstrapV1 {
    /// The caller pins the same staging table throughout its full MuHash
    /// scan and this check, before any virtual acceptance diff is applied.
    /// This neither installs a proof nor admits an already active GC2 point.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_staged_predecessor_v1(
        &self, db: &Arc<DB>, params: &Params, header: &Header, state: &PalwChainStateV2, stored_inner_root: Hash64,
        staged_utxos: &DbUtxoSetStore, staged_multiset: &MuHash, executed_evm: Option<Hash64>,
    ) -> io::Result<()> {
        let profile = params.isolated_gc2_profile().ok_or_else(|| invalid("missing installed GC2 profile"))?;
        let expected = self.commitments();
        let legacy = self.legacy.as_ref();
        if profile.id() != self.profile || profile.public_activation_id() != self.public_activation
            || &profile.manifest().bootstrap != expected || profile.manifest().genesis != legacy.genesis.hash
            || params.genesis.hash != legacy.genesis.hash || params.net != legacy.net
            || legacy.consensus_identity_id() != expected.legacy_identity || legacy.consensus_schedule_id() != expected.legacy_schedule
        {
            return Err(invalid("staged GC2 profile or original predecessor rules differ from the four-DB audit"));
        }
        check_header(header, expected, profile.manifest().activation_daa)?;
        if state.last_point().map(|p| (p.block, p.daa_score, p.blue_score)) != Some((expected.block, expected.daa_score, expected.blue_score))
            || state.gc2_protocol_manifest()?.is_some()
        {
            return Err(invalid("staged native state differs from the exact pre-activation PALW point"));
        }
        check_native_roots(state, legacy, stored_inner_root, self.inner_root_v1(), expected.palw_state)?;
        if let Some(activation) = profile.public_activation() {
            state.check_public_court(legacy.palw_public_court)?;
            activation.check_bootstrap_state(state)?;
        }
        let evm_active = expected.block != legacy.genesis.hash && legacy.is_evm_active(expected.daa_score);
        check_execution(expected, legacy.utxo_commitment_scheme_at(expected.daa_score), staged_multiset, evm_active, executed_evm)?;
        check_maturity(state, legacy.genesis.hash, staged_utxos)?;
        if liability_stream(state, None)?.0 != expected.pending_liabilities
            || retained_obligations(db, state, legacy, expected.daa_score)? != (self.retained_originals, self.retained_claim_captures)
        {
            return Err(invalid("staged predecessor liabilities or retention obligations differ from the four-DB audit"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::{genesis::DEVNET_GENESIS, params::DEVNET_PARAMS},
        tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
    };

    // Header-only fixture. Does not invoke the trust installer or create a
    // GC2 capability for the synthetic block.
    fn fixture() -> (Header, BootstrapCommitments) {
        let mut header = Header::from(&DEVNET_GENESIS);
        header.daa_score = 175;
        header.blue_score = 192;
        header.utxo_commitment = MuHash::new().finalize();
        header.try_finalize().unwrap();
        let h = Hash64::from_u64_word;
        let bootstrap = BootstrapCommitments {
            block: header.hash, daa_score: header.daa_score, blue_score: header.blue_score,
            utxo_state: header.utxo_commitment, evm_state: header.evm_commitment_root,
            palw_state: h(2), effective_order: h(3), certified_index: h(4), pending_liabilities: h(5),
            retained_material: h(6), legacy_identity: Default::default(), legacy_schedule: Default::default(),
        };
        (header, bootstrap)
    }

    #[test]
    fn staged_predecessor_needs_four_identical_inner_roots_as_well_as_commitments() {
        let (_, pinned) = fixture();
        let inner = Hash64::from_u64_word(81);
        let first = Some((pinned, inner));
        assert!(checkpoint_matches(None, pinned, inner));
        assert!(checkpoint_matches(first, pinned, inner));
        assert!(!checkpoint_matches(first, pinned, Hash64::from_u64_word(82)));
        assert!(!checkpoint_matches(first, BootstrapCommitments { block: inner, ..pinned }, inner));
        assert!(!complete_inventory(0, 3, true, true));
        assert!(!complete_inventory(1, 4, true, true));
        assert!(complete_inventory(0, 4, true, true));
    }

    #[test]
    fn staged_predecessor_rejects_equal_daa_fork_stale_header_and_activation() {
        let (mut header, pinned) = fixture();
        check_header(&header, &pinned, 176).unwrap();
        assert!(check_header(&header, &pinned, 175).is_err());
        assert!(check_header(&header, &BootstrapCommitments { blue_score: 191, ..pinned }, 176).is_err());
        header.timestamp += 1;
        assert!(check_header(&header, &pinned, 176).is_err());
        header.try_finalize().unwrap();
        assert!(check_header(&header, &pinned, 176).is_err());
    }

    #[test]
    fn staged_predecessor_requires_actual_unmodified_table_and_original_scheme() {
        let (_, mut pinned) = fixture();
        let mut set = MuHash::new();
        let point = TransactionOutpoint::new(Hash64::from_u64_word(8), 3);
        let entry = UtxoEntry::new(37, ScriptPublicKey::new(0, Default::default()), 22, false);
        set.add_utxo(&point, &entry);
        pinned.utxo_state = set.clone().finalize();
        check_execution(&pinned, MuHashScheme::LegacyV1, &set, false, None).unwrap();
        assert!(check_execution(&pinned, MuHashScheme::Shake256V2, &set, false, None).is_err());
        set.remove_utxo(&point, &entry);
        assert!(check_execution(&pinned, MuHashScheme::LegacyV1, &set, false, None).is_err());
    }

    #[test]
    fn staged_predecessor_missing_execution_is_not_an_inactive_evm_or_invalid_root() {
        let (_, mut pinned) = fixture();
        let check = |pin: &BootstrapCommitments, active, actual| check_execution(pin, MuHashScheme::LegacyV1, &MuHash::new(), active, actual);
        check(&pinned, false, None).unwrap();
        assert!(check(&pinned, false, Some(Hash64::default())).is_err());
        pinned.evm_state = Hash64::from_u64_word(11);
        assert_eq!(check(&pinned, true, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(check(&pinned, true, Some(Hash64::default())).unwrap_err().kind(), io::ErrorKind::InvalidData);
        check(&pinned, true, Some(pinned.evm_state)).unwrap();
    }

    #[test]
    fn staged_predecessor_binds_state_to_local_durable_and_audited_roots() {
        let state = PalwChainStateV2::genesis();
        let legacy = &DEVNET_PARAMS;
        let inner = state.state_root();
        let committed = palw_committed_state_root_v2(&state, legacy);
        let other = Hash64::from_u64_word(193);
        check_native_roots(&state, legacy, inner, inner, committed).unwrap();
        for (stored, audited, root) in [(other, inner, committed), (inner, other, committed),
            (other, other, committed), (inner, inner, other)] {
            assert_eq!(check_native_roots(&state, legacy, stored, audited, root).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn staged_predecessor_stream_matches_audit_without_diagnostic_events() {
        let state = PalwChainStateV2::genesis();
        let mut discard = |_| Ok(());
        let mut log = Inventory { database: 1, failures: 0, emit: &mut discard };
        assert_eq!(liability_stream(&state, None).unwrap(), liabilities(&state, &mut log).unwrap());
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().join("db")).build().unwrap();
        assert_eq!(retained_obligations(&db, &state, &DEVNET_PARAMS, 0).unwrap(), (0, 0));
    }
}
