//! Local restart payload. The caller binds the stream to the model, job and
//! position and checks its checksum before using the returned session.
use super::*;

/// Payload for a local decoder snapshot after this many complete positions.
pub fn decoder_checkpoint_state_bytes(plan: &TirPlan, positions: u32) -> TirResult<u128> {
    let placement = Placement::new(plan, positions)?;
    let fixed: u128 = plan
        .instances
        .iter()
        .filter(|inst| matches!(inst.kind, StateKind::Fixed { .. }))
        .map(|inst| numel(&inst.shape) as u128 * inst.dtype.width() as u128)
        .sum();
    let mut bytes = fixed;
    for &index in placement.by_occurrence.iter().flatten() {
        if let StateKind::Hist { window } = plan.instances[index].kind {
            bytes += u128::from(positions.min(window - 1)) * placement.extents[index].row_bytes as u128;
        }
    }
    Ok(bytes)
}

impl KvSpill {
    pub(crate) fn checkpoint_bytes(&self, exec: &TirExecutor<'_>) -> u128 {
        exec.plan
            .instances
            .iter()
            .enumerate()
            .map(|(k, inst)| {
                if matches!(inst.kind, StateKind::Fixed { .. }) {
                    exec.run.fixed[k].len() as u128 * inst.dtype.width() as u128
                } else {
                    exec.run.hist[k].rows as u128 * self.extents[k].row_bytes as u128
                }
            })
            .sum()
    }

    pub(crate) fn checkpoint(
        &mut self,
        exec: &mut TirExecutor<'_>,
        out: &mut dyn Write,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<()> {
        for (k, inst) in exec.plan.instances.iter().enumerate() {
            check()?;
            if matches!(inst.kind, StateKind::Fixed { .. }) {
                out.write_all(exec.run.fixed[k].native_bytes_mut()).map_err(error)?;
                continue;
            }
            let e = &self.extents[k];
            let end = exec.pos() as usize;
            let first = end - exec.run.hist[k].rows;
            self.file.seek(SeekFrom::Start(e.offset + (first * e.row_bytes) as u64)).map_err(error)?;
            let mut page = vec![0; e.page_bytes().min((end - first) * e.row_bytes)];
            let mut i = first;
            while i < end {
                check()?;
                let rows = (page.len() / e.row_bytes).min(end - i);
                let data = &mut page[..rows * e.row_bytes];
                self.file.read_exact(data).map_err(error)?;
                if verified_prefix(data, e.row_bytes, &e.digests[i..i + rows]) != rows {
                    return Err(error("corrupt live KV at checkpoint"));
                }
                out.write_all(data).map_err(error)?;
                i += rows;
            }
        }
        Ok(())
    }

    pub(crate) fn restore(
        &mut self,
        exec: &mut TirExecutor<'_>,
        pos: u32,
        input: &mut dyn Read,
        check: &dyn Fn() -> TirResult<()>,
    ) -> TirResult<()> {
        if exec.pos() != 0 {
            return Err(error("restore requires a fresh executor"));
        }
        for (k, inst) in exec.plan.instances.iter().enumerate() {
            check()?;
            if let StateKind::Fixed { lo, hi } = inst.kind {
                let buf = &mut exec.run.fixed[k];
                input.read_exact(buf.native_bytes_mut()).map_err(error)?;
                let lanes = buf.slice();
                if (0..lanes.len()).any(|i| !(i128::from(lo)..=i128::from(hi)).contains(&lanes.get(i))) {
                    return Err(error("restored fixed state outside declared range"));
                }
                continue;
            }
            let h = &mut exec.run.hist[k];
            h.rows = pos.min(h.window - 1) as usize;
            let end = pos as usize;
            let mut i = end - h.rows;
            let e = &mut self.extents[k];
            let mut page = vec![0; e.page_bytes().min(h.rows * e.row_bytes)];
            while i < end {
                check()?;
                let rows = (page.len() / e.row_bytes).min(end - i);
                let data = &mut page[..rows * e.row_bytes];
                input.read_exact(data).map_err(error)?;
                e.write(&mut self.file, i, data)?;
                self.usage.written_pages += 1;
                self.usage.written_bytes += data.len() as u64;
                i += rows;
            }
        }
        exec.run.pos = pos;
        Ok(())
    }
}
