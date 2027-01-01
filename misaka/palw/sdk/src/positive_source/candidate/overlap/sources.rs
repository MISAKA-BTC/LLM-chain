//! A declaration can lock its carrier's output even when that transaction
//! was not accepted. Read every source once, including empty groups. Keep
//! only the target's inputs and its directly referenced Full witnesses.
use super::*;
use kaspa_rpc_core::market_action::sources::Locations;

pub(in crate::positive_source::candidate) struct Scope {
    blocks: Vec<Hash64>,
    locations: Option<Locations>,
}

impl Scope {
    // These are the same verified GC2 groups and locations used to
    // establish the debit ordinal. Never substitute the raw merge list.
    pub(in crate::positive_source::candidate) fn ordered(blocks: Vec<Hash64>, locations: Locations) -> Self {
        Self { blocks, locations: Some(locations) }
    }

    // GHOSTDAG blues begin with the selected parent. The raw red/blue
    // lists are local node observations, not a committed order proof.
    pub(in crate::positive_source::candidate) fn legacy(
        params: &Params,
        parent: Hash64,
        accepting: Hash64,
        blues: &[Hash64],
        reds: &[Hash64],
        rows: &[Row],
    ) -> io::Result<Self> {
        let n = blues.len().checked_add(reds.len()).ok_or_else(held)?;
        // Reuse the bound for both source lanes, including the parent.
        let cap = params.tokenizer_registration_source_blocks_bound_v1().map_err(|_| held())?;
        if blues.first() != Some(&parent) {
            return Err(missing_history());
        }
        if u64::try_from(n).map_err(|_| held())? > cap {
            return Err(held());
        }
        let mut blocks = Vec::new();
        blocks.try_reserve_exact(n).map_err(|_| held())?;
        blocks.extend(blues.iter().chain(reds).copied());
        blocks.sort_unstable();
        if blocks.windows(2).any(|w| w[0] == w[1]) || blocks.contains(&Hash64::default()) || blocks.contains(&accepting) {
            return Err(held());
        }
        for (index, row) in rows.iter().enumerate() {
            let id = row.verbose_data.as_ref().and_then(|v| v.block_hash).ok_or_else(missing_history)?;
            if (index == 0 && id != parent) || blocks.binary_search(&id).is_err() {
                return Err(missing_history());
            }
        }
        Ok(Self { blocks, locations: None })
    }

    pub(in crate::positive_source::candidate) async fn siblings(
        self,
        client: &(impl RpcApi + ?Sized),
        carrier: Hash64,
        row: Row,
        origins: Vec<Origin>,
    ) -> io::Result<Full> {
        let (blocks, mut full) = self.bind(carrier, row, origins)?;
        for source in blocks {
            if source != carrier {
                let body = Box::pin(load(client, source)).await?;
                full.check(source, &body.transactions, None)?;
            }
        }
        Ok(full)
    }

    fn bind(self, carrier: Hash64, row: Row, mut origins: Vec<Origin>) -> io::Result<(Vec<Hash64>, Full)> {
        if !self.blocks.contains(&carrier) {
            return Err(missing_history());
        }
        if let Some(locations) = self.locations {
            for origin in &mut origins {
                let &(source, index) = locations.get(&origin.tx).ok_or_else(missing_history)?;
                if origin.source != source {
                    return Err(held());
                }
                origin.index = Some(index);
            }
        }
        // Full input bounds and uniqueness have already been checked.
        let mut points = Vec::new();
        points.try_reserve_exact(row.inputs.len()).map_err(|_| held())?;
        for input in &row.inputs {
            points.push(point(input)?);
        }
        points.sort_unstable_by_key(|p| (p.transaction_id, p.index));
        origins.sort_unstable_by_key(|o| o.tx);
        Ok((self.blocks, Full { row, points, origins }))
    }
}

// Shared with the final carrier read. Header-only history is not proof
// of a source free of raw declarations, even for an empty acceptance.
pub(in crate::positive_source::candidate) async fn load(client: &(impl RpcApi + ?Sized), source: Hash64) -> io::Result<Block> {
    let raw = client.get_block(source, true).await.map_err(|_| missing_history())?;
    if raw.header.hash != source {
        return Err(held());
    }
    if raw.transactions.is_empty() || raw.verbose_data.as_ref().is_some_and(|v| v.is_header_only) {
        return Err(missing_history());
    }
    let block = Block::try_from(raw).map_err(|_| held())?;
    verify_accepted_body(&block, source).map_err(|_| held())?;
    Ok(block)
}

#[derive(Debug)]
pub(in crate::positive_source::candidate) struct Origin {
    pub(super) source: Hash64,
    pub(super) tx: Hash64,
    pub(super) signed: Hash64,
    pub(super) index: Option<u32>,
    pub(super) seen: bool,
}

pub(in crate::positive_source::candidate) struct Full {
    row: Row,
    points: Vec<TransactionOutpoint>,
    origins: Vec<Origin>,
}

impl Full {
    fn check(&mut self, source: Hash64, body: &[Transaction], target: Option<usize>) -> io::Result<()> {
        check_declarations(&self.points, body)?;
        for (index, tx) in body.iter().enumerate() {
            let Ok(i) = self.origins.binary_search_by_key(&tx.id(), |o| o.tx) else { continue };
            let origin = &mut self.origins[i];
            if origin.source != source {
                continue;
            }
            if origin.seen
                || origin.index.is_some_and(|n| n as usize != index)
                || target.is_some_and(|n| n <= index)
                || hash(tx) != origin.signed
            {
                return Err(held());
            }
            origin.seen = true;
        }
        Ok(())
    }

    pub(in crate::positive_source::candidate) fn finish(
        mut self,
        carrier: Hash64,
        body: &[Transaction],
        index: usize,
    ) -> io::Result<Row> {
        self.check(carrier, body, Some(index))?;
        if self.origins.iter().any(|o| !o.seen) {
            return Err(missing_history());
        }
        Ok(self.row)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{declaration, receipt, row, tx};
    use super::*;
    use kaspa_consensus_core::config::params::SIMNET_PARAMS;

    #[test]
    fn sibling_coin_requires_its_signed_body_and_selected_location() {
        let h = Hash64::from_u64_word;
        let (carrier, sibling) = (h(12), h(16));
        let first = tx(TransactionOutpoint::new(h(7), 2), 2);
        let source = tx(TransactionOutpoint::new(h(9), 0), 5);
        let target = tx(TransactionOutpoint::new(source.id(), 1), 3);
        let scope = |block, index| {
            let (slot, mut pay) = receipt(&source, 1);
            pay.verbose_data.as_mut().unwrap().block_hash = Some(carrier);
            let (pay, created) = payment(&SIMNET_PARAMS, &slot, vec![row(&first), row(&source), pay]).unwrap();
            let locations = Locations::from([(source.id(), (block, index))]);
            Scope::ordered(vec![sibling, carrier], locations).bind(carrier, pay, created.origins)
        };
        let carrier_body = [first.clone(), target];
        let body = [first.clone(), source.clone()];
        let (_, mut full) = scope(sibling, 1).unwrap();
        full.check(sibling, &body, None).unwrap();
        full.finish(carrier, &carrier_body, 1).unwrap();

        let (_, full) = scope(sibling, 1).unwrap();
        assert!(source_history_unavailable(&full.finish(carrier, &carrier_body, 1).err().unwrap()));
        assert!(scope(carrier, 1).is_err());
        let (_, mut wrong_slot) = scope(sibling, 0).unwrap();
        assert!(wrong_slot.check(sibling, &body, None).is_err());
        let (_, mut changed) = scope(sibling, 1).unwrap();
        let mut replaced = body.clone();
        replaced[1].inputs[0].signature_script = vec![8];
        replaced[1].finalize();
        assert_eq!(replaced[1].id(), body[1].id());
        assert!(changed.check(sibling, &replaced, None).is_err());
    }

    #[test]
    fn empty_acceptance_group_still_locks_repeated_bond_but_not_its_change() {
        let h = Hash64::from_u64_word;
        let source = declaration(7, 0);
        let inspect = |index| {
            let (_, pay) = receipt(&source, index);
            let (blocks, mut full) = Scope::ordered(vec![h(16), h(22)], Locations::new()).bind(h(16), pay, vec![])?;
            assert_eq!(blocks, [h(16), h(22)]);
            full.check(h(22), std::slice::from_ref(&source), None)
        };
        assert!(inspect(0).is_err());
        inspect(1).unwrap();
    }

    #[test]
    fn own_node_scope_requires_parent_unique_sources_and_every_full_carrier() {
        let h = Hash64::from_u64_word;
        let first = row(&tx(TransactionOutpoint::new(h(5), 0), 6));
        let mut other = row(&tx(TransactionOutpoint::new(h(5), 1), 7));
        other.verbose_data.as_mut().unwrap().block_hash = Some(h(10));
        let rows = [first, other];
        let scope = |blues: &[Hash64], reds: &[Hash64]| Scope::legacy(&SIMNET_PARAMS, h(16), h(27), blues, reds, &rows);
        scope(&[h(16)], &[h(10)]).unwrap();
        assert!(source_history_unavailable(&scope(&[h(16)], &[]).err().unwrap()));
        assert!(scope(&[h(10), h(16)], &[]).is_err());
        assert!(scope(&[h(16), h(10)], &[h(10)]).is_err());
        assert!(scope(&[h(16)], &[h(10), h(27)]).is_err());
    }
}
