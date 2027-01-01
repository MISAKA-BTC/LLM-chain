//! One bounded page of the selected native Court inventory. Cursors name
//! the exact ledger tip. The counts describe retained rows, not successful
//! remote retrievals or authority to release, sign, or settle.
use super::Consensus;
use kaspa_consensus_core::Hash64;
use serde_json::{Value, json};
use std::io::{self, Error, ErrorKind};

fn changed() -> io::Error {
    use kaspa_consensus_core::errors::consensus::{ConsensusError, HistoryReadV1};
    ConsensusError::History(HistoryReadV1::GenerationChanged, "restart GC2 material pagination".into()).into_history_io_v1()
}

fn parse_cursor(input: &str, tip: Hash64) -> io::Result<Option<Hash64>> {
    if input.is_empty() {
        return Ok(None);
    }
    let bad = || Error::new(ErrorKind::InvalidInput, "invalid GC2 material cursor");
    if input.len() != 257 {
        return Err(bad());
    }
    let (at, after) = input.split_once('/').ok_or_else(bad)?;
    let parse = |s: &str| -> io::Result<Hash64> {
        if s.len() != 128 || !s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(bad());
        }
        s.parse().map_err(|_| bad())
    };
    if parse(at)? != tip {
        return Err(changed());
    }
    parse(after).map(Some)
}

impl Consensus {
    pub(super) fn material_status_page(&self, cursor: &str) -> io::Result<(u64, Value)> {
        let profile = self.config.params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let pending = || Error::new(ErrorKind::WouldBlock, "GC2 ledger unavailable or changing; restart material pagination");
        let (version, virtual_state, publication) = self.lkg_virtual_state.load_gc2_versioned();
        let publication = publication.ok_or_else(pending)?;
        publication.check_view(profile, &virtual_state).map_err(super::reader_store_io_error)?;
        let tip = publication.ledger_tip;
        let after = parse_cursor(cursor, tip)?;
        let epoch = || -> io::Result<u64> {
            let (session, stable, synced) = self.gc2_import_observation_v1()?;
            if session.active.is_some()
                || session.utxos_started
                || session.utxos_imported
                || !stable
                || !synced
            {
                return Err(pending());
            }
            Ok(session.epoch)
        };
        // Serialize external body reads independently of the IBD scan.
        let _reader = self.material_gate.reader.try_lock().ok_or_else(pending)?;
        let before = epoch()?;
        let mut gap = None;
        let mut invalid_native = false;
        let result = self.read_holder_state(tip, |state, _| {
            let at = state.last_point().filter(|p| p.block == tip).ok_or_else(pending)?;
            let (page, mut next) = state.qf1_source_inventory_page(after)?;
            if next.is_some_and(|key| after.is_some_and(|last| key <= last)) {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut rows = Vec::with_capacity(page.len());
            let mut missing = 0u64;
            let extent = |id| -> io::Result<Option<Value>> {
                Ok(state.qf1_source_extent_v1(id)?.map(|(bytes, owners)| json!({"bytes":bytes,"owners":owners})))
            };
            let total = page.len();
            for (claim, origin) in page {
                let close = state.qf1_source_close(claim);
                let court = state.qf1_material_required_at_tip(claim)?;
                let award = state.qf1_award_source_pending(claim)?;
                let required = court || award;
                let original = extent(origin)?;
                let exec = close.map(extent).transpose()?.flatten();
                let clock = state.qf1_deadlines(claim);
                if close.is_some() != clock.is_some() {
                    return Err(ErrorKind::InvalidData.into());
                }
                let (close, legacy_missing) =
                    if required && clock.is_none() { self.legacy_court_inventory(state, claim, origin)? } else { (close, Vec::new()) };
                let reads = match (required, clock, close) {
                    (true, Some(terms), Some(id)) => Some([
                        self.clocked_source_read(state, origin, court)?.check_limit(terms.source_body_bytes)?,
                        self.clocked_source_read(state, id, court)?.check_limit(terms.source_body_bytes)?,
                    ]),
                    _ => None,
                };
                let incomplete = !legacy_missing.is_empty()
                    || reads.is_some_and(|pair| pair.iter().any(|v| !matches!(v, super::legacy_court::SourceRead::Available(_))));
                if incomplete {
                    // An earlier owner on this page can invalidate the
                    // contiguous refill prefix even if a later one cannot.
                    gap.get_or_insert(claim);
                    invalid_native |= reads.is_some_and(|pair| pair.contains(&super::legacy_court::SourceRead::MissingNative));
                }
                missing += u64::from(incomplete);
                let fast = state.fast_court_window(claim)?;
                let trace = state.gc2_trace_retention(claim, at.daa_score)?;
                rows.push(json!({
                    "claim":claim,"original":origin,"exec":close,"required":required,
                    "courtMaterialRequired":court,"awardSourcePending":award,
                    "originalExtent":original,"execExtent":exec,"missingRequiredExtent":incomplete,
                    "legacyMissingSources":legacy_missing,
                    "originalRead":reads.map(|v|v[0].label()),"execRead":reads.map(|v|v[1].label()),
                    "execLocator":if clock.is_some() {"native"} else {"originalBody"},
                    "clocked":clock.is_some(),"originalRetentionEndExclusiveDaa":state.qf1_retention_end(claim),
                    "filingEndExclusiveDaa":state.qf1_filing_end(claim),"courtBlock":state.qf1_court_deciding_block(claim),
                    "refutationRecorded":state.qf1_first_refutation(claim).is_some(),
                    "fastWindow":fast.map(|w|json!({"openedMs":w.opened_ms,"selectedMs":w.selected_ms,
                        "noticeEndMs":w.notice_end_ms,"filingEndMs":w.filing_end_ms,"terminal":w.terminal,"unresolved":w.unresolved})),
                    "trace":trace.map(|t|json!({"clockHolds":t.clock_holds,"untilExclusiveDaa":t.until_exclusive_daa,
                        "originalDeadlineExclusiveDaa":t.original_deadline_exclusive_daa}))
                }));
                // Validate at most one required pair per RPC. The cursor
                // resumes immediately after the last emitted claim.
                if required && rows.len() < total {
                    next = Some(claim);
                    break;
                }
            }
            Ok(json!({"kind":"gc2MaterialRetention","version":1,"tip":tip,"daa":at.daa_score,"generation":publication.generation,
                "importEpoch":before,"rows":rows,"missingRequiredExtentsOnPage":missing,
                "next":next.map(|key|format!("{tip}/{key}")),"providerAvailability":"notProbed","scope":"nativeRetentionMetadata"}))
        });
        if epoch()? != before || self.lkg_virtual_state.load_versioned().0 != version {
            return Err(changed());
        }
        if gap.is_some() || result.as_ref().is_err_and(|e| e.kind() == ErrorKind::InvalidData) {
            let mut progress = self.material_gate.progress.lock();
            if self.lkg_virtual_state.load_versioned().0 != version {
                return Err(changed());
            }
            if invalid_native || result.as_ref().is_err_and(|e| e.kind() == ErrorKind::InvalidData) {
                progress.report_invalid();
            } else {
                progress.report_gap(before, version, tip, gap);
            }
        }
        Ok((virtual_state.daa_score, result?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn material_cursor_never_crosses_a_reorg_or_accepts_a_partial_key() {
        let tip = Hash64::from_u64_word(23);
        let claim = Hash64::from_u64_word(24);
        let cursor = format!("{tip}/{claim}");
        assert_eq!(parse_cursor("", tip).unwrap(), None);
        assert_eq!(parse_cursor(&cursor, tip).unwrap(), Some(claim));
        let stale = parse_cursor(&cursor, claim).unwrap_err();
        assert_eq!(stale.kind(), ErrorKind::WouldBlock);
        assert_eq!(super::super::VirtualStateProcessor::history_read_kind_v1(&stale),
            kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        for bad in [&cursor[1..], &cursor[0..256], "invalid"] {
            assert_eq!(parse_cursor(bad, tip).unwrap_err().kind(), ErrorKind::InvalidInput);
        }
    }
}
