//! Verify retained Court admissions against the restored acceptance fold.
//! Only the accepting block belongs to the selected path. A contributor
//! can be a different block of the actual mergeset.
use super::super::round_restore;
use super::{VirtualStateProcessor, check_event, check_history_header_v1, invalid, reader_store_io_error};
use crate::model::stores::headers::HeaderStoreReader;
use kaspa_consensus_core::{
    Hash64,
    palw_gc2::court_v3::{MaterialCharge, accepted::Carrier},
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{CourtPointV3, PalwChainStateV2, SelectedCourtV3},
    palw_tb1::panel_material::{PUBLIC_END_REQUEST_TAG, REPLY_TAG, REQUEST_TAG},
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy as Clock,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::io;

pub(super) struct History<'a> {
    vp: &'a VirtualStateProcessor,
    selected: round_restore::History<'a>,
    tip: Hash64,
    clock: u64,
}

fn absolute(clock: Clock, ms: u64) -> io::Result<u64> {
    clock.origin_ms().checked_add(ms).ok_or_else(|| invalid("Court schedule clock overflow"))
}

fn next_group(last: u64, blue: u64) -> io::Result<u64> {
    if blue <= last {
        return Err(invalid("Court carrier order differs from selected blocks"));
    }
    Ok(blue)
}

fn check_material_fee(expected: Moe2AwardReference, transactions: &[Transaction], id: Hash64, fee: &MaterialCharge) -> io::Result<()> {
    let mut records = transactions.iter().filter(|tx| {
        tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && [REQUEST_TAG, PUBLIC_END_REQUEST_TAG, REPLY_TAG].iter().any(|tag| tx.payload.starts_with(tag.as_slice()))
    });
    let main = records.next().ok_or_else(|| invalid("missing Court material transaction"))?;
    let (source, reference) = Moe2AwardSource::from_transactions_with_carrier(transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if records.next().is_some() || main.payload.starts_with(REPLY_TAG) != fee.response || source.reference != expected {
        return Err(invalid("Court material request or response differs from claim"));
    }
    fee.check_signed_debit(if fee.reference { reference } else { main }, id)
}

impl<'a> History<'a> {
    pub(super) fn new(vp: &'a VirtualStateProcessor, state: &PalwChainStateV2) -> io::Result<Self> {
        let tip = state.last_point().ok_or_else(|| invalid("Court restore missing selected tip"))?;
        let policy = vp.exec_schedule_policy_at(tip.daa_score).ok_or_else(|| invalid("Court restore missing selected schedule"))?;
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("Court restore missing selected cursor"))?;
        let clock = absolute(policy.rate_clock, elapsed)?;
        Ok(Self { vp, selected: round_restore::History::new(vp)?, tip: tip.block, clock })
    }

    pub(super) fn finish(self) -> io::Result<()> {
        self.selected.finish(self.tip, self.clock)
    }

    fn position(&mut self, at: CourtPointV3, from: u64, through: u64) -> io::Result<u64> {
        let header = self.vp.headers_store.get_header(at.block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, at.block)?;
        check_event(from, through, at.daa, None, header.daa_score, header.blue_score)?;
        let policy = self.vp.exec_schedule_policy_at(at.daa).ok_or_else(|| invalid("Court position precedes its schedule"))?;
        let when = match policy.rate_clock {
            Clock::SelectedPrefixMonotonicV2 { .. } => Some(absolute(policy.rate_clock, at.ms)?),
            Clock::SelectedParentTimestampV1 { .. } => {
                let parent = self.selected.court_parent(at.block)?;
                let prior = self.vp.headers_store.get_header(parent).map_err(reader_store_io_error)?;
                check_history_header_v1(&prior, parent)?;
                if policy.rate_clock.fold_elapsed_ms(None, prior.timestamp) != Some(at.ms) {
                    return Err(invalid("Court event differs from parent timestamp"));
                }
                None
            }
        };
        self.selected.court_event(at.block, at.daa, when)
    }

    pub(super) fn claim(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        reference: Moe2AwardReference,
        from: u64,
        through: u64,
    ) -> io::Result<()> {
        let origin = self.position(row.original, from, through)?;
        let close = reference.close;
        let exec_daa = self.vp.headers_store.get_daa_score(close).map_err(reader_store_io_error)?;
        let exec = self.selected.court_event(close, exec_daa, None)?;
        let receipt = state.tb1_exec_close_receipt(close).ok_or_else(|| invalid("Court lost its selected EXEC receipt"))?;
        if exec >= origin || exec_daa > from || self.selected.court_parent(close)? != receipt.selected_parent() {
            return Err(invalid("Court EXEC receipt differs from Original ancestry"));
        }
        for at in [row.g14.map(|p| p.0), row.certificate.map(|p| p.0), row.adverse.map(|p| p.0), row.missed.map(|p| p.0), row.locked]
            .into_iter()
            .flatten()
        {
            if self.position(at, from, through)? < origin {
                return Err(invalid("Court decision precedes Original on the selected branch"));
            }
        }
        let account = state
            .gc2_court_material_account_v3(row.claim)?
            .ok_or_else(|| invalid("retained GC2 Court lost its paid material account"))?;
        // Primary and reference charges may share an acceptance. A late
        // reply may still share the DAA of a different request block.
        for (&id, fee) in &account.charges {
            let at = CourtPointV3 { block: fee.block, daa: fee.daa, ms: fee.ms };
            if self.position(at, from, through)? < origin {
                return Err(invalid("Court charge precedes Original"));
            }
            let body = self.vp.restored_body_v1(at.block)?;
            check_material_fee(reference, &body.transactions, id, fee)?;
        }
        for duty in account.duties.values() {
            let request = self.position(duty.requested, from, through)?;
            if request < origin
                || duty.reply.map(|at| self.position(at, from, through)).transpose()?.is_some_and(|b| b <= request)
                || duty.inconclusive.map(|at| self.position(at, from, through)).transpose()?.is_some_and(|b| b <= request)
            {
                return Err(invalid("Court duty precedes its selected request"));
            }
        }
        state.visit_gc2_court_history_v3(row.claim, |book, records| {
            let mut last = origin;
            for group in records.chunk_by(|a, b| a.position().block == b.position().block) {
                let at = group[0].position();
                let daa = self.vp.headers_store.get_daa_score(at.block).map_err(reader_store_io_error)?;
                let blue = self.position(CourtPointV3 { block: at.block, daa, ms: at.ms }, from, through)?;
                last = next_group(last, blue)?;
                self.carriers(at.block, group)?;
            }
            for release in book.releases.values() {
                let at = release.accepted;
                let daa = self.vp.headers_store.get_daa_score(at.block).map_err(reader_store_io_error)?;
                let blue = self.position(CourtPointV3 { block: at.block, daa, ms: at.ms }, from, through)?;
                let part = book
                    .entries
                    .get(&release.case)
                    .and_then(|e| e.parts.last())
                    .ok_or_else(|| invalid("Court release missing paid prefix"))?;
                let head = self.vp.headers_store.get_header(part.accepted.block).map_err(reader_store_io_error)?;
                if blue < head.blue_score {
                    return Err(invalid("Court release precedes last paid part"));
                }
            }
            Ok(())
        })
    }

    fn carriers(&self, block: Hash64, records: &[Carrier]) -> io::Result<()> {
        let accepting = self.vp.restored_body_v1(block)?;
        let coinbase = accepting
            .transactions
            .first()
            .filter(|tx| tx.is_coinbase() && tx.id_is_current())
            .ok_or_else(|| invalid("Court accepting block has no valid coinbase"))?;
        let _lease = self.vp.coinbase_manager.reserve_coinbase_payload_decode_v2(&coinbase.payload).map_err(|e| match e {
            NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
            NativeDecodeErrorV1::Decode(_) => invalid("Court accepting coinbase malformed"),
        })?;
        let data = self
            .vp
            .coinbase_manager
            .deserialize_coinbase_payload(&coinbase.payload)
            .map_err(|_| invalid("Court accepting payee malformed"))?;
        self.vp.with_accepted_link_inner_v1(block, |link, accepted| {
            for group in records.chunk_by(|a, b| a.position().group == b.position().group) {
                let source = group[0].accepted_source(link.profile(), block, accepted)?;
                let body = self.vp.restored_body_v1(source)?;
                check_history_header_v1(&body.header, source)?;
                for record in group {
                    if record.accepted_source(link.profile(), block, accepted)? != source {
                        return Err(invalid("Court contributor changed within acceptance group"));
                    }
                    let tx = body
                        .transactions
                        .get(record.position().order as usize)
                        .ok_or_else(|| invalid("Court transaction outside contributor body"))?;
                    record.check_retained_transaction(source, body.header.daa_score, tx, &data.miner_data.script_public_key)?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn court_keeps_original_clock_origin_and_separates_repeated_accepting_blocks() {
        let v2 = Clock::SelectedPrefixMonotonicV2 { origin_ms: 400 };
        assert_eq!(absolute(v2, 100).unwrap(), 500);
        assert!(absolute(v2, u64::MAX).is_err());
        assert_eq!(next_group(10, 17).unwrap(), 17);
        assert!(next_group(17, 17).is_err());
        assert!(next_group(17, 10).is_err());
    }
}
