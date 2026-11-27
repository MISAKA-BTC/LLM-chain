//! Occurrence-major execution of a bounded prompt tile. History extents have distinct occurrence owners.
use super::*;
use misaka_palw_tir::Dim;

pub(crate) fn prefill_carry_quote(plan: &TirPlan, batch: usize) -> Result<u64, String> {
    if plan.instances.iter().any(|s| !matches!(s.kind, StateKind::Hist { .. })) {
        return Err("batched prefill requires occurrence-owned histories and no fixed state".into());
    }
    let mut slot_bytes = Vec::<u64>::new();
    for &(block, _) in plan.occurrences.iter().take(plan.occurrences.len() - 1) {
        let bp = &plan.blocks[block as usize];
        slot_bytes.resize(slot_bytes.len().max(bp.carry_out.len()), 0);
        for (&slot, max_bytes) in bp.carry_out.iter().zip(&mut slot_bytes) {
            let mut n = 1u64;
            for d in &bp.nodes[slot as usize].out.shape {
                let Dim::Fixed(dim) = d else { return Err("batched prefill requires fixed carry shapes".into()) };
                n = n.checked_mul(u64::from(*dim)).ok_or("prefill carry extent overflow")?;
            }
            // Materialized views can use the producer's physical lane width.
            let bytes = n.checked_mul(16).and_then(|n| n.checked_add(64)).ok_or("prefill carry size overflow")?;
            *max_bytes = (*max_bytes).max(bytes);
        }
    }
    // A reusable vector can retain the largest allocation for each individual slot.
    let largest = slot_bytes.into_iter().try_fold(0u64, |sum, n| sum.checked_add(n)).ok_or("prefill carry sum overflow")?;
    let buffers = largest
        .checked_add(64)
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| n.checked_mul(batch as u64))
        .ok_or("prefill batch size overflow")?;
    buffers.checked_add((plan.instances.len() * size_of::<(usize, usize)>()) as u64).ok_or_else(|| "prefill metadata overflow".into())
}

impl KvSpill {
    pub(crate) fn prefill_batch(
        &mut self,
        exec: &mut TirExecutor<'_>,
        tokens: &[u32],
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<()> {
        self.prefill_observed(exec, tokens, check, &mut |_, _| Ok(()))
    }

    pub(crate) fn prefill_observed(
        &mut self,
        exec: &mut TirExecutor<'_>,
        tokens: &[u32],
        check: &dyn Fn() -> TirResult<()>,
        observe: &mut dyn FnMut(u32, &crate::NodeValue<'_>) -> TirResult<()>,
    ) -> TirResult<()> {
        struct Control<'a> {
            pos: u32,
            check: &'a dyn Fn() -> TirResult<()>,
            observe: &'a mut dyn FnMut(u32, &crate::NodeValue<'_>) -> TirResult<()>,
        }
        impl StepSink for Control<'_> {
            fn check_execution(&self) -> TirResult<()> {
                (self.check)()
            }
            fn node(&mut self, _: &crate::NodeValue<'_>) {}
            fn try_node(&mut self, v: &crate::NodeValue<'_>) -> TirResult<()> {
                self.check_execution()?;
                (self.observe)(self.pos, v)
            }
        }
        // drive() quotes carries and checks state eligibility before reserving.
        debug_assert!(exec.plan.instances.iter().all(|s| matches!(s.kind, StateKind::Hist { .. })));
        let start = exec.pos();
        let mut sink = Control { pos: start, check, observe };
        let end = start.checked_add(u32::try_from(tokens.len()).map_err(error)?).ok_or_else(|| error("position overflow"))?;
        if end > exec.plan.program.history_bound
            || tokens.iter().any(|&id| exec.plan.reads_token && id >= exec.plan.program.token_bound)
        {
            return Err(error("prefill batch outside execution bounds"));
        }
        let marks: Vec<_> = exec.run.hist.iter().map(|h| (h.start, h.rows)).collect();
        let mut carries = vec![Vec::new(); tokens.len()];
        let result = (|| {
            for occ in 0..exec.plan.occurrences.len() - 1 {
                exec.run.pos = start;
                self.load_occurrence(exec, occ, tokens.len(), &sink)?;
                for (i, (&token, carry)) in tokens.iter().zip(&mut carries).enumerate() {
                    check()?;
                    exec.run.pos = start + i as u32;
                    sink.pos = exec.run.pos;
                    exec.work.inputs = [token, exec.run.pos];
                    std::mem::swap(carry, &mut exec.work.carry);
                    for &k in &self.by_occurrence[occ] {
                        let h = &mut exec.run.hist[k];
                        if (h.start + h.rows + 1) * h.row > h.data.len() {
                            let offset = h.start * h.row;
                            with_buf_mut!(&mut h.data, v => v.copy_within(offset..offset + h.rows * h.row, 0));
                            h.start = 0;
                        }
                    }
                    exec.run_occurrences(occ, occ + 1, &mut sink)?;
                    self.write_occurrence(exec, occ, i, i + 1 == tokens.len(), &sink)?;
                    for &k in &self.by_occurrence[occ] {
                        exec.run.hist[k].commit();
                    }
                    std::mem::swap(carry, &mut exec.work.carry);
                }
                self.release_occurrence(exec, occ);
            }
            check()
        })();
        self.released_windows.clear();
        exec.work.carry.clear();
        exec.work.logits_shape.clear();
        exec.work.logits = Buf::default();
        if result.is_ok() {
            exec.run.pos = end;
            self.usage.prefill_batches += 1;
            self.usage.batched_positions += tokens.len() as u64;
        } else {
            // All tentative disk writes are at absolute positions >= start.
            // Restore the visible extents so single-position replay sees only
            // previously committed rows and overwrites the tentative suffix.
            exec.run.pos = start;
            for (k, (h, (offset, rows))) in exec.run.hist.iter_mut().zip(marks).enumerate() {
                h.data = Buf::empty(exec.plan.instances[k].dtype);
                h.start = offset;
                h.rows = rows;
                h.pending = 0;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NoSink, TirParams};
    use misaka_palw_tir::{DType, Ref, TensorType, builder::ProgramBuilder, program::HISTORY_BOUND_V1_SMALL};
    use std::cell::Cell;

    #[test]
    fn causal_tiles_restore_before_retry_and_match_sliding_histories() {
        let mut p = ProgramBuilder::new(8, HISTORY_BOUND_V1_SMALL);
        let history = p.hist_state("layer_rows", DType::I32, &[1], 3, true);
        let ty = TensorType::fixed(DType::I32, &[1]);
        let mut pre = p.block("embed", vec![]);
        let token = pre.cast(Ref::Input(0), DType::I32);
        let row = pre.reshape_fixed(token, &[1]);
        let pre = pre.finish(&[row]);
        let mut layer = p.block("causal_sum", vec![ty.clone()]);
        let window = layer.hist_append(history, Ref::CarryIn(0));
        layer.commit(window);
        let sum = layer.reduce_sum(window, 0, DType::I64);
        let narrowed = layer.clamp(sum, i32::MIN as i64, i32::MAX as i64, DType::I32);
        let out = layer.reshape_fixed(narrowed, &[1]);
        let layer = layer.finish(&[out]);
        let mut post = p.block("readout", vec![ty]);
        let value = post.reshape_fixed(Ref::CarryIn(0), &[1]);
        let Ref::Node(logits) = post.commit(value) else { unreachable!() };
        let post = post.finish(&[]);
        let plan = TirPlan::compile(&p.finish(pre, vec![layer, layer], post, logits)).unwrap();
        let params = TirParams::new(&plan);
        let mut serial = TirExecutor::new(&plan, &params).unwrap();
        let cap = super::super::kv_spill_capacity(&plan, 8).unwrap();
        let tokens = [1, 7, 3, 0, 2, 6, 5, 4];
        let mut expected_rows = vec![Vec::new(); plan.instances.len()];
        for (i, &token) in tokens.iter().enumerate() {
            serial.step_opt(token, &mut NoSink, i == 7).unwrap();
            let checkpoint = serial.export_state();
            for (inst, rows) in plan.instances.iter().zip(&mut expected_rows) {
                let row = checkpoint.hist[&(inst.state, inst.layer)].back().unwrap();
                let value = i32::try_from(row.data[0]).unwrap();
                rows.extend_from_slice(&value.to_ne_bytes());
            }
        }
        let check_file = |pager: &mut KvSpill| {
            for (extent, rows) in pager.extents.iter().zip(&expected_rows) {
                pager.file.seek(SeekFrom::Start(extent.offset)).unwrap();
                let mut actual = vec![0; rows.len()];
                pager.file.read_exact(&mut actual).unwrap();
                assert_eq!(&actual, rows);
                let tags: Vec<_> = rows.chunks_exact(extent.row_bytes).map(digest).collect();
                assert_eq!(extent.digests, tags);
            }
        };
        for batch in [1, 2, 6, 7, 32] {
            let quote = super::super::kv_spill_traffic(&plan, 8, 1, batch).unwrap();
            let mut exec = TirExecutor::new(&plan, &params).unwrap();
            let mut pager = KvSpill::open(&mut exec, 8, cap.host_payload_bytes, cap.disk_bytes, &|| Ok(())).unwrap();
            for chunk in tokens[..7].chunks(batch) {
                pager.prefill_batch(&mut exec, chunk, &|| Ok(())).unwrap();
            }
            pager.step(&mut exec, tokens[7], &mut NoSink, true).unwrap();
            assert_eq!((quote.read_bytes, quote.written_bytes), (pager.usage.read_bytes, pager.usage.written_bytes));
            check_file(&mut pager);
            assert_eq!(quote.verified_rows, pager.usage.verified_rows);
            assert_eq!(pager.usage.reused_host_windows, 7usize.div_ceil(batch) as u64 + 1);
            assert!(pager.released_windows.is_empty());
            assert_eq!(exec.logits().1.to_i128s(), serial.logits().1.to_i128s());
            assert_eq!((quote.read_pages, quote.written_pages), (pager.usage.read_pages, pager.usage.written_pages));
        }
        let expected = serial.logits().1.to_i128s();
        // Reject an observation in the second occurrence, after the first
        // occurrence already wrote all tentative positions to the page file.
        let mut exec = TirExecutor::new(&plan, &params).unwrap();
        let mut pager = KvSpill::open(&mut exec, 8, cap.host_payload_bytes, cap.disk_bytes, &|| Ok(())).unwrap();
        pager.step(&mut exec, tokens[0], &mut NoSink, false).unwrap();
        let mut observed = Vec::new();
        let result = pager.prefill_observed(&mut exec, &tokens[1..7], &|| Ok(()), &mut |pos, value| {
            observed.push((value.layer, pos));
            if value.layer == Some(1) && pos == 3 { Err(error("stage rejected")) } else { Ok(()) }
        });
        assert!(result.is_err());
        assert!(observed.contains(&(Some(0), 6)));
        assert!(pager.released_windows.is_empty());
        assert_eq!(exec.pos(), 1);
        for (i, &token) in tokens[1..].iter().enumerate() {
            pager.step(&mut exec, token, &mut NoSink, i == 6).unwrap();
        }
        assert_eq!(exec.logits().1.to_i128s(), expected);
        check_file(&mut pager);
        let mut polls = 0;
        for fail_at in 0.. {
            let mut exec = TirExecutor::new(&plan, &params).unwrap();
            let mut pager = KvSpill::open(&mut exec, 8, cap.host_payload_bytes, cap.disk_bytes, &|| Ok(())).unwrap();
            pager.step(&mut exec, tokens[0], &mut NoSink, false).unwrap();
            let checks = Cell::new(0);
            // Different tentative rows make stale suffix reuse visible after a retry.
            let trial = if fail_at == 0 { &tokens[1..7] } else { &[4, 0, 6, 2, 1, 7] };
            let result = pager.prefill_batch(&mut exec, trial, &|| {
                checks.set(checks.get() + 1);
                if checks.get() == fail_at { Err(error("cancelled")) } else { Ok(()) }
            });
            if fail_at == 0 {
                result.unwrap();
                polls = checks.get();
                // Two states, one serial row followed by six rows in pages of three.
                assert_eq!(pager.usage.written_pages, 6);
                assert_eq!(pager.usage.written_bytes, 7 * 2 * 4);
            } else {
                assert!(result.is_err());
                assert_eq!(exec.pos(), 1);
                pager.prefill_batch(&mut exec, &tokens[1..7], &|| Ok(())).unwrap();
            }
            pager.step(&mut exec, tokens[7], &mut NoSink, true).unwrap();
            assert_eq!(exec.pos(), 8);
            assert_eq!(exec.logits().1.to_i128s(), expected);
            check_file(&mut pager);
            if fail_at == polls {
                break;
            }
        }
    }
}
