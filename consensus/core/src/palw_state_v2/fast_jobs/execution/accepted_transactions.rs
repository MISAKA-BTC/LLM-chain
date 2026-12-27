//! Read the native registration costs of a selected FFEXE002. A close receipt
//! alone does not assert acceptance of its fee transactions by a child.
use super::{
    AcceptedExecCloseV2, BALLOT_PROGRAM_TAG, Block, Hash64, PalwChainStateV2, SUBNETWORK_ID_PALW_LIFECYCLE, TAG, invalid,
    validate_close,
};
use crate::{acceptance_data::AcceptedTxEntry, palw_native_resource_v1::NativeDecodeErrorV1, palw_tb1::verify_accepted_body};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

fn missing(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, reason)
}

impl PalwChainStateV2 {
    /// Return the original body indices and IDs to match in the selected
    /// child's acceptance data *for this close block*. A matching ID from
    /// another mergeset block cannot authenticate the same native witness.
    pub fn fast_exec_required_transactions_v2(&self, block: &Block) -> io::Result<Vec<AcceptedTxEntry>> {
        let receipt = self.fast_exec_close(block.hash())?.ok_or_else(|| missing("missing selected FFEXE002 receipt"))?;
        let cycle = self.fast_vss_cycle(receipt.close.cycle)?.ok_or_else(|| missing("missing selected FFEXE002 cycle"))?;
        let freeze = self.fast_vss_freeze_by_close(block.hash())?.ok_or_else(|| missing("missing selected FFEXE002 freeze"))?;
        if cycle.round_refs(self)?[0].id() != receipt.close.round
            || freeze.round != receipt.close.round
            || freeze.cycle != receipt.close.cycle
            || freeze.purpose != 0
            || freeze.preparation != receipt.ready
            || freeze.close.clock_ms != receipt.clock_ms
            || freeze.close.daa_score != receipt.accepted.daa_score
            || freeze.close.blue_score != receipt.accepted.blue_score
            || !block.header.direct_parents().contains(&receipt.close.parent)
        {
            return Err(invalid("FFEXE002 differs from its selected parent, freeze or original position"));
        }
        // Use the restoration check, including the frozen queue, source rows,
        // original leases and ExecBound slots. build() checks a pre-close
        // Queued state and current permissions, which would reject a later tip.
        validate_close(self, &receipt)?;
        let mut body = indexed_body(block, &receipt)?;
        let mut verified = BTreeSet::new();
        for row in &receipt.close.rows {
            let offer = self.fast_cycle_offer(row.offer)?.ok_or_else(|| missing("missing original FFEXE002 Job"))?;
            self.fast_job_public_contract(row.offer)?;
            let job = &offer.offer.job;
            if verified.insert((job.class_id, job.accepted_model, job.descriptor)) {
                let (_, opening) = self.retained_model_work(job.class_id, job.accepted_model, &cycle.profile)?;
                body.match_opening(job.descriptor, opening.disclosure())?;
            }
        }
        body.finish()
    }
}

struct IndexedBody<'a> {
    entries: Vec<AcceptedTxEntry>,
    programs: BTreeMap<Hash64, &'a [u8]>,
    matched: BTreeSet<Hash64>,
}

impl IndexedBody<'_> {
    fn match_opening(&mut self, descriptor: Hash64, disclosure: &[u8]) -> io::Result<()> {
        if self.programs.get(&descriptor).copied() != Some(disclosure) {
            return Err(invalid("FFEXE002 disclosure differs from the retained Job opening"));
        }
        self.matched.insert(descriptor);
        Ok(())
    }

    fn finish(self) -> io::Result<Vec<AcceptedTxEntry>> {
        if self.matched.is_empty() || self.matched.len() != self.programs.len() {
            return Err(invalid("FFEXE002 program set differs from the frozen Jobs"));
        }
        Ok(self.entries)
    }
}

fn indexed_body<'a>(block: &'a Block, receipt: &AcceptedExecCloseV2) -> io::Result<IndexedBody<'a>> {
    verify_accepted_body(block, receipt.accepted.block).map_err(|error| match error {
        NativeDecodeErrorV1::Decode(()) => invalid("FFEXE002 body differs from the selected header"),
        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why.to_string()),
    })?;
    if block.header.daa_score != receipt.accepted.daa_score || block.header.blue_score != receipt.accepted.blue_score {
        return Err(invalid("FFEXE002 body changed its original placement"));
    }
    let mut close = false;
    let mut programs = BTreeMap::new();
    let mut ids = BTreeSet::new();
    let mut entries = Vec::new();
    // Mirror verify(): this native close owns the complete lifecycle set.
    // Unrelated transactions still contribute to the absolute body index.
    for (index, tx) in block.transactions.iter().enumerate() {
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            continue;
        }
        if !tx.id_is_current() || !ids.insert(tx.id()) {
            return Err(invalid("FFEXE002 stale or duplicate native transaction ID"));
        }
        if tx.payload.starts_with(TAG) {
            if close || tx.payload != receipt.close.encode()? {
                return Err(invalid("duplicate or altered FFEXE002 carrier"));
            }
            close = true;
        } else {
            let (descriptor, bytes) = tx
                .payload
                .strip_prefix(BALLOT_PROGRAM_TAG)
                .and_then(|p| p.split_first_chunk::<64>())
                .ok_or_else(|| invalid("unexpected FFEXE002 lifecycle carrier"))?;
            if programs.len() >= receipt.close.rows.len() || programs.insert(Hash64::from_bytes(*descriptor), bytes).is_some() {
                return Err(invalid("duplicate or excess FFEXE002 disclosure"));
            }
        }
        entries.push(AcceptedTxEntry {
            index_within_block: u32::try_from(index).map_err(|_| invalid("FFEXE002 body index overflow"))?,
            transaction_id: tx.id(),
        });
    }
    if !close || programs.is_empty() {
        return Err(invalid("missing native EXEC carrier or disclosure"));
    }
    Ok(IndexedBody { entries, programs, matched: BTreeSet::new() })
}

#[cfg(test)]
mod tests;
