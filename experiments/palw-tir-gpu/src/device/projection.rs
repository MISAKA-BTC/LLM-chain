//! Execute a host-resident QF1 projection tile on this adapter.
use super::GpuDevice;
use crate::{Form, Recorder};
use misaka_palw_tir::{DType, Prim, interval::Interval};
use misaka_palw_tir_exec::{
    Slice,
    plan::{Acc, NodePlan},
};

impl GpuDevice {
    /// Compute complete i8 weight rows times one i16 activation, accumulating in i64.
    /// Publish the caller's output only after the command status and readback succeed.
    pub fn projection_tile(&self, weights: &[i8], activation: &[i16], output: &mut [i64]) -> Result<(), String> {
        let rows = output.len();
        let k = activation.len();
        if rows == 0 || k == 0 || rows.checked_mul(k) != Some(weights.len()) || weights.len() > u32::MAX as usize {
            return Err("invalid wgpu projection tile shape".into());
        }
        // With u32-indexed input, even k products of the two signed extrema fit i64.
        let limit = self.limits.max_storage_buffer_binding_size as u64;
        for (form, count) in [(Form::P8, weights.len()), (Form::S32, k), (Form::I64, rows)] {
            if form.bytes(count) > limit {
                return Err("wgpu projection tile exceeds adapter binding size".into());
            }
        }
        let w = self.upload(Slice::I8(weights), Form::P8, &[rows, k]);
        let x = self.upload(Slice::I16(activation), Form::S32, &[k, 1]);
        let mut plan = NodePlan::for_kernel(Prim::MatMul, DType::I64, Acc::Fast64);
        plan.in_ivs = vec![Interval::of(DType::I8), Interval::of(DType::I16)];
        let mut recorder = Recorder::new(self, 1);
        let result = recorder.node(&plan, &[&w, &x], &[rows, 1], 0).map_err(|e| format!("wgpu projection tile unavailable: {e:?}"))?;
        if recorder.finish()[0] != 0 {
            return Err("wgpu projection tile returned an arithmetic error".into());
        }
        let bytes = self.read_bytes(&result.buf, 0, rows as u64 * 8);
        for (dst, word) in output.iter_mut().zip(bytes.chunks_exact(8)) {
            *dst = i64::from_le_bytes(word.try_into().unwrap());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_boundaries_and_signed_accumulation_match_scalar_dots() {
        let Ok(dev) = GpuDevice::new() else { return };
        for k in [1, 3, 4, 15, 16, 511, 512, 513, 4096] {
            let x: Vec<i16> = (0..k).map(|i| if i % 3 == 0 { i16::MAX } else { i16::MIN }).collect();
            let weights: Vec<i8> = (0..33 * k).map(|i| (i % 251) as i8).collect();
            let expected: Vec<i64> =
                weights.chunks_exact(k).map(|row| row.iter().zip(&x).map(|(&w, &a)| i64::from(w) * i64::from(a)).sum()).collect();
            let mut actual = vec![0; 33];
            dev.projection_tile(&weights, &x, &mut actual).unwrap();
            assert_eq!(actual, expected);
            assert!(dev.projection_tile(&weights[1..], &x, &mut actual).is_err());
            assert_eq!(actual, expected);
        }
    }
}
