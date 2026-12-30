//! Read only frame zero of one assignment, independent of a Case, a
//! remaining obligation or the current funding cursor. Pages are not a
//! capability. Recheck the committed frame and literal op8 carrier.
use super::*;
use kaspa_consensus_core::palw_positive_assignment_material_v2::AssignmentRelayOpenV2;
use kaspa_rpc_core::positive_source::open::{OpenQuery, VIEW_OPEN, append};
use misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2;

#[derive(Debug, PartialEq, Eq)]
enum Page {
    Absent,
    More,
    Complete,
}

// The first unavailable page can mean a pre-view node or missing archive.
// Once a page has arrived, never splice in a different read path.
fn progress(expected: usize, before: usize, after: usize, result: io::Result<usize>) -> io::Result<Page> {
    match result {
        Err(e) if before == 0 && after == 0 && matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::NotFound) => {
            Ok(Page::Absent)
        }
        Ok(n) if n == expected && before < after && after <= n => Ok(if after == n { Page::Complete } else { Page::More }),
        _ => Err(unavailable()),
    }
}

pub(super) async fn selected(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    frame: &AssignmentJournalFrameRow,
) -> io::Result<Option<Vec<u8>>> {
    let header = frame.header;
    if header.ordinal != 0 || header.kind != AssignmentJournalEventKindV2::Open || header.payload_bytes == 0 {
        return Err(unavailable());
    }
    let expected = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2.checked_add(header.payload_bytes as usize).ok_or_else(unavailable)?;
    let daa = publication.selected_daa().ok_or_else(unavailable)?;
    let mut query = OpenQuery {
        selected_parent: publication.selected_block(),
        import_epoch: publication.import_epoch().ok_or_else(unavailable)?,
        generation: publication.virtual_generation().ok_or_else(unavailable)?,
        assignment: Hash64::from_bytes(header.assignment.0.0),
        frame: Hash64::from_bytes(header.id().0),
        offset: 0,
    };
    let genesis = params.genesis.hash;
    let mut bytes = Vec::new();
    loop {
        let request = GetPalwFenceScheduleRequest { view: VIEW_OPEN.into(), key: query.key()? };
        let reply = protected_read(client, genesis, query.selected_parent, request).await;
        let total = (query.offset != 0).then_some(expected);
        let result = match reply {
            Ok(r) if !r.available && !r.found && r.view_json.is_empty() => Err(io::ErrorKind::Unsupported.into()),
            Ok(r) => append(&r, genesis, daa, query, total, &mut bytes),
            Err(e) => Err(e),
        };
        match progress(expected, query.offset, bytes.len(), result)? {
            Page::Absent => return Ok(None),
            Page::Complete => return Ok(Some(bytes)),
            Page::More => query.offset = bytes.len(),
        }
    }
}

fn matches_open(payload: &[u8], raw: Option<&[u8]>) -> bool {
    let Some(body) = payload.strip_prefix(&[1, 0, 176]) else { return false };
    body.starts_with(&[2, 0, 1, 0, 8]) && raw.is_none_or(|expected| body == expected)
}

#[derive(Clone, Copy)]
pub(super) struct Original {
    pub relay: AssignmentRelayOpenV2,
    pub check_window_daa: u64,
    pub refund_window_daa: u64,
}

// The A reader can retain its legacy carrier/output checks if Open is
// unavailable. Such an observation has no verified liability horizon.
pub(super) async fn accepted(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    a: &AssignmentRow,
    frame: &AssignmentJournalFrameRow,
    raw: Option<&[u8]>,
    additional: impl FnOnce(&Transaction) -> bool,
) -> io::Result<Option<Original>> {
    let decoded = raw
        .map(|bytes| {
            let record = AssignmentJournalRecordViewV2::decode(bytes, bytes.len() as u64).map_err(|_| unavailable())?;
            let (open, inventory) =
                AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, frame, &record).map_err(|_| unavailable())?;
            if inventory.record_bytes != bytes.len() as u64
                || inventory.record_bytes > open.material.native_assignment_journal_storage_limit_v2()
            {
                return Err(unavailable());
            }
            let relay = open.relay_open().ok_or_else(unavailable)?;
            let policy = &open.material.assignment_policy;
            let original = Original { relay, check_window_daa: policy.check_window_daa, refund_window_daa: policy.refund_window_daa };
            Ok((original, open.open.native_body()))
        })
        .transpose()?;
    reopen(client, params, publication, a.origin, |tx| matches_open(&tx.payload, decoded.map(|(_, body)| body)) && additional(tx))
        .await?;
    Ok(decoded.map(|(original, _)| original))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_open_requires_the_complete_original_op8_when_obtained() {
        let payload = [1, 0, 176, 2, 0, 1, 0, 8, 11, 19];
        assert!(matches_open(&payload, Some(&payload[3..])));
        assert!(matches_open(&payload, None)); // Legacy output comparison only.
        assert!(!matches_open(&payload, Some(&payload[3..9])));
        let mut changed = payload;
        changed[9] = 18;
        assert!(!matches_open(&changed, Some(&payload[3..])));
        changed[7] = 13;
        assert!(!matches_open(&changed, None));
        assert!(!matches_open(&changed, Some(&changed[3..])));
    }

    #[test]
    fn optional_assignment_open_does_not_mix_a_partial_page_with_another_source() {
        for kind in [io::ErrorKind::Unsupported, io::ErrorKind::NotFound] {
            assert_eq!(progress(100, 0, 0, Err(kind.into())).unwrap(), Page::Absent);
            assert!(progress(100, 50, 50, Err(kind.into())).is_err());
            assert!(progress(100, 0, 1, Err(kind.into())).is_err());
        }
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::Other] {
            assert!(progress(100, 0, 0, Err(kind.into())).is_err());
        }
    }

    #[test]
    fn assignment_open_total_tracks_exactly_the_committed_frame_extent() {
        assert_eq!(progress(100, 0, 60, Ok(100)).unwrap(), Page::More);
        assert_eq!(progress(100, 60, 100, Ok(100)).unwrap(), Page::Complete);
        assert!(progress(100, 0, 90, Ok(90)).is_err());
        assert!(progress(100, 60, 60, Ok(100)).is_err());
        assert!(progress(100, 60, 101, Ok(100)).is_err());
        assert!(progress(100, 60, 100, Ok(110)).is_err());
    }
}
