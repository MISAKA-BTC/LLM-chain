//! **Device tensors: a buffer, a storage form and a strided layout.**
//!
//! WGSL has no 8- or 16-bit integers, so a tensor's elements sit in one of five *forms*:
//!
//! | form | elements | holds |
//! | --- | --- | --- |
//! | [`Form::S32`] | one signed 32-bit word each | computed `i8`/`i16`/`i32` values, sign-extended — the lane form a commitment uses (spec 04b §10.1) |
//! | [`Form::U32`] | one unsigned 32-bit word each | `idx` |
//! | [`Form::I64`] | one `i64` each | `i64` values, and `i128` nodes the plan stores in `i64` |
//! | [`Form::P8`] | four per word, little-endian | `i8` params as the artifact stores them |
//! | [`Form::P16`] | two per word | `i16` params |
//! | [`Form::I128`] | two `u64` words each, low first | computed `i128` values (the wide norm sums, the fixed-point products before their rounding) and `i128` consts |
//!
//! A form is a storage decision, never a value decision: an element reads back as the same
//! mathematical integer in every form, and a commitment is made of lanes whatever form a value had.
//! The layout is the CPU executor's ([`misaka_palw_tir_exec::layout::Layout`]): views (`Reshape` of a
//! contiguous value, `Transpose`, `Slice`, `Broadcast`, a scalar `Gather`, a history window) are
//! layouts over their input's buffer here too, and every kernel reads its operands through strides.

use std::sync::Arc;

use misaka_palw_tir::DType;
use misaka_palw_tir_exec::elem::{Buf, Elem, Slice};
use misaka_palw_tir_exec::layout::Layout;
use misaka_palw_tir_exec::{with_dtype, with_slice};
use wgpu::util::DeviceExt;

use crate::device::GpuDevice;

/// How a tensor's elements are stored in a device buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
    S32,
    U32,
    I64,
    P8,
    P16,
    I128,
}

impl Form {
    /// The form a COMPUTED value (or a const) of `dtype` takes.
    pub fn computed(dtype: DType) -> Option<Form> {
        match dtype {
            DType::I8 | DType::I16 | DType::I32 => Some(Form::S32),
            DType::Idx => Some(Form::U32),
            DType::I64 => Some(Form::I64),
            DType::I128 => Some(Form::I128),
        }
    }

    /// The form a PARAM of `dtype` is uploaded in (packed for the narrow weights).
    pub fn param(dtype: DType) -> Option<Form> {
        match dtype {
            DType::I8 => Some(Form::P8),
            DType::I16 => Some(Form::P16),
            // A param is never i128 (NF-7).
            DType::I128 => None,
            other => Form::computed(other),
        }
    }

    /// Bytes of storage for `n` elements, rounded up to whole 16-byte units (a binding is never
    /// empty and every copy is 4-byte aligned).
    pub fn bytes(self, n: usize) -> u64 {
        (n as u64 * self.lane_bytes()).max(1).next_multiple_of(16)
    }

    fn lane_bytes(self) -> u64 {
        match self {
            Form::S32 | Form::U32 => 4,
            Form::I64 => 8,
            Form::P8 => 1,
            Form::P16 => 2,
            Form::I128 => 16,
        }
    }

    /// Smallest copy-aligned byte interval covering every lane in this view.
    fn readback_range(self, layout: &Layout) -> std::ops::Range<u64> {
        let width = self.lane_bytes();
        let first = layout.offset as u64 * width;
        let end = layout.extent() as u64 * width;
        let alignment = wgpu::COPY_BUFFER_ALIGNMENT;
        first / alignment * alignment..end.next_multiple_of(alignment)
    }

    fn decode_lane(self, bytes: &[u8]) -> i128 {
        match self {
            Self::P8 => i128::from(bytes[0] as i8),
            Self::P16 => i128::from(i16::from_le_bytes(bytes.try_into().unwrap())),
            Self::S32 => i128::from(i32::from_le_bytes(bytes.try_into().unwrap())),
            Self::U32 => i128::from(u32::from_le_bytes(bytes.try_into().unwrap())),
            Self::I64 => i128::from(i64::from_le_bytes(bytes.try_into().unwrap())),
            Self::I128 => i128::from_le_bytes(bytes.try_into().unwrap()),
        }
    }

    /// The WGSL element type of the buffer array.
    pub fn wgsl_array(self) -> &'static str {
        match self {
            Form::I64 => "i64",
            Form::I128 => "u64",
            _ => "u32",
        }
    }
}

/// A device tensor: storage, its form, the dtype its values belong to, and the layout that names
/// its elements (strides and offset in ELEMENTS, whatever the form).
#[derive(Clone, Debug)]
pub struct DevTensor {
    pub buf: Arc<wgpu::Buffer>,
    pub form: Form,
    pub dtype: DType,
    pub layout: Layout,
}

impl DevTensor {
    pub fn shape(&self) -> &[usize] {
        self.layout.shape()
    }
    pub fn numel(&self) -> usize {
        self.layout.numel()
    }
    /// The same storage under another layout (a view).
    pub fn view(&self, layout: Layout) -> DevTensor {
        DevTensor { buf: Arc::clone(&self.buf), form: self.form, dtype: self.dtype, layout }
    }
}

/// The usages every tensor buffer carries: a kernel operand and output, and a copy source and
/// destination (history rows, commitments, readback).
pub const TENSOR_USAGE: wgpu::BufferUsages =
    wgpu::BufferUsages::STORAGE.union(wgpu::BufferUsages::COPY_SRC).union(wgpu::BufferUsages::COPY_DST);

impl GpuDevice {
    /// An uninitialised tensor buffer for `n` elements of `form`.
    pub fn alloc(&self, form: Form, n: usize) -> Arc<wgpu::Buffer> {
        Arc::new(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tir tensor"),
            size: form.bytes(n),
            usage: TENSOR_USAGE,
            mapped_at_creation: false,
        }))
    }

    /// A contiguous tensor of `shape` in `form`, holding the elements of `data` (which has the
    /// dtype and element count of the tensor).
    pub fn upload(&self, data: Slice<'_>, form: Form, shape: &[usize]) -> DevTensor {
        // Full i8 projection rows are already in P8 wire order. Feed an
        // aligned tile straight to wgpu without converting or copying its lanes.
        let size = form.bytes(data.len()) as usize;
        let mut storage;
        let contents = match (data, form) {
            (Slice::I8(v), Form::P8) if v.len() == size => bytemuck::cast_slice(v),
            _ => {
                storage = pack(data, form);
                storage.resize(size, 0);
                &storage
            }
        };
        let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tir tensor"),
            contents,
            usage: TENSOR_USAGE,
        });
        DevTensor { buf: Arc::new(buf), form, dtype: data.dtype(), layout: Layout::contiguous(shape) }
    }

    /// Read a buffer back: the first `bytes` bytes (a multiple of 4).
    pub fn read_bytes(&self, buf: &wgpu::Buffer, offset: u64, bytes: u64) -> Vec<u8> {
        let size = bytes.max(4).div_ceil(4) * 4;
        self.read_rows(buf, offset, size, size, 1)
    }

    /// Gather aligned row slices in a single submission and map just the selected bytes.
    pub(crate) fn read_rows(&self, buf: &wgpu::Buffer, offset: u64, stride: u64, width: u64, rows: u64) -> Vec<u8> {
        if rows == 0 || width == 0 {
            return Vec::new();
        }
        let size = width * rows;
        self.readback(size, |enc, staging| {
            if width == stride || rows == 1 {
                enc.copy_buffer_to_buffer(buf, offset, staging, 0, size);
            } else {
                for row in 0..rows {
                    enc.copy_buffer_to_buffer(buf, offset + row * stride, staging, row * width, width);
                }
            }
        })
    }

    fn readback(&self, size: u64, record: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer)) -> Vec<u8> {
        debug_assert!(size <= self.limits.max_buffer_size);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tir readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        record(&mut enc, &staging);
        self.queue.submit([enc.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("a readback maps"));
        self.wait();
        let out = staging.slice(..).get_mapped_range().expect("mapped").to_vec();
        staging.unmap();
        out
    }

    /// Read logical lanes in layout order, bounding each staging allocation and copy list.
    pub fn download(&self, t: &DevTensor) -> Buf {
        let tile_bytes = self.limits.max_buffer_size.min(256 * 1024) / 16 * 16;
        with_dtype!(t.dtype, T => {
            let mut values = Vec::<T>::with_capacity(t.numel());
            let width = t.form.lane_bytes();
            let span = t.form.readback_range(&t.layout);
            let bytes = span.end - span.start;
            if bytes <= tile_bytes && bytes <= (t.numel() as u64 * width).saturating_mul(2).max(4) {
                let data = self.read_bytes(&t.buf, span.start, bytes);
                t.layout.for_each_run(|start, len, stride| {
                    for i in 0..len {
                        let at = ((start + i * stride) as u64 * width - span.start) as usize;
                        values.push(T::from_i128(t.form.decode_lane(&data[at..at + width as usize])));
                    }
                });
                return T::into_buf(values);
            }
            let mut copies = Vec::<LaneCopy>::new();
            let mut size = 0;
            let mut flush = |copies: &mut Vec<LaneCopy>, size: u64| {
                if copies.is_empty() { return; }
                let bytes = self.readback(size, |enc, staging| {
                    for copy in copies.iter() {
                        enc.copy_buffer_to_buffer(&t.buf, copy.source, staging, copy.dest, copy.bytes);
                    }
                });
                for copy in copies.drain(..) {
                    let start = (copy.dest + copy.skip) as usize;
                    let end = start + copy.lanes * width as usize;
                    for lane in bytes[start..end].chunks_exact(width as usize) {
                        let value = T::from_i128(t.form.decode_lane(lane));
                        values.extend(std::iter::repeat_n(value, copy.repeat));
                    }
                }
            };
            t.layout.for_each_run(|start, len, stride| {
                let mut i = 0;
                while i < len {
                    let first = (start + i * stride) as u64 * width;
                    let source = first / 4 * 4;
                    let skip = first - source;
                    let lanes = if stride == 1 { (len - i).min(((tile_bytes - skip) / width) as usize) } else { 1 };
                    let bytes = (skip + lanes as u64 * width).next_multiple_of(4);
                    if size + bytes > tile_bytes || copies.len() == 256 {
                        flush(&mut copies, size);
                        size = 0;
                    }
                    let repeat = if stride == 0 { len - i } else { 1 };
                    copies.push(LaneCopy { source, dest: size, bytes, skip, lanes, repeat });
                    size += bytes;
                    i += lanes * repeat;
                }
            });
            flush(&mut copies, size);
            T::into_buf(values)
        })
    }
}

/// One copy-aligned region, including the prefix required by packed i8/i16 views.
struct LaneCopy {
    source: u64,
    dest: u64,
    bytes: u64,
    skip: u64,
    lanes: usize,
    repeat: usize,
}

/// Little-endian bytes of `data` in `form`.
pub fn pack(data: Slice<'_>, form: Form) -> Vec<u8> {
    let mut out = Vec::new();
    match form {
        Form::S32 | Form::U32 => with_slice!(data, v => {
            out.reserve(4 * v.len());
            for x in v.iter() {
                // A lane: the value sign-extended (idx: zero-extended) to 32 bits.
                let w = misaka_palw_tir_exec::elem::Elem::to_i64(*x) as u32;
                out.extend_from_slice(&w.to_le_bytes());
            }
        }),
        Form::I64 => with_slice!(data, v => {
            out.reserve(8 * v.len());
            for x in v.iter() {
                out.extend_from_slice(&misaka_palw_tir_exec::elem::Elem::to_i64(*x).to_le_bytes());
            }
        }),
        Form::P8 => with_slice!(data, v => {
            out.extend(v.iter().map(|x| misaka_palw_tir_exec::elem::Elem::to_i64(*x) as u8));
        }),
        Form::P16 => with_slice!(data, v => {
            for x in v.iter() {
                out.extend_from_slice(&(misaka_palw_tir_exec::elem::Elem::to_i64(*x) as u16).to_le_bytes());
            }
        }),
        Form::I128 => with_slice!(data, v => {
            out.reserve(16 * v.len());
            for x in v.iter() {
                out.extend_from_slice(&misaka_palw_tir_exec::elem::Elem::to_i128(*x).to_le_bytes());
            }
        }),
    }
    out
}

/// The first `n` elements of a buffer's bytes in `form`, as mathematical integers.
pub fn unpack(bytes: &[u8], form: Form, n: usize) -> Vec<i128> {
    bytes.chunks_exact(form.lane_bytes() as usize).take(n).map(|lane| form.decode_lane(lane)).collect()
}

/// A host buffer of `dtype` from lanes (sign-extended 32-bit words, or idx words).
pub fn buf_from_lanes(dtype: DType, lanes: &[i128]) -> Buf {
    with_dtype!(dtype, T => {
        let v: Vec<T> = lanes.iter().map(|x| <T as misaka_palw_tir_exec::elem::Elem>::from_i128(*x)).collect();
        <T as misaka_palw_tir_exec::elem::Elem>::into_buf(v)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_unaligned_packed_views_on_device() {
        let Ok(dev) = GpuDevice::new() else { return };
        for (dtype, form) in [(DType::I8, Form::P8), (DType::I16, Form::P16)] {
            let values: Vec<i128> = (0..64).map(|x| x - 32).collect();
            let buf = Buf::from_i128s(dtype, &values);
            let t = dev.upload(buf.slice(), form, &[8, 8]);
            let row = t.layout.sliced(0, 4, 1).sliced(1, 1, 3);
            assert_eq!(dev.download(&t.view(row)).to_i128s(), [1, 2, 3]);
            let tile = t.layout.sliced(0, 4, 2).sliced(1, 1, 3).transposed(&[1, 0]);
            assert_eq!(dev.download(&t.view(tile)).to_i128s(), [1, 9, 2, 10, 3, 11]);
        }
    }

    #[test]
    fn tiled_readback_handles_packed_offsets_large_strides_and_broadcasts() {
        let Ok(mut dev) = GpuDevice::new() else { return };
        let max_bytes = dev.limits.max_buffer_size;
        let shape = [515, 69];
        let values: Vec<_> = (0..515 * 69).map(|i| ((i % 127) as i128) - 63).collect();
        for (dtype, form) in [(DType::I8, Form::P8), (DType::I16, Form::P16), (DType::I128, Form::I128)] {
            let buf = Buf::from_i128s(dtype, &values);
            dev.limits.max_buffer_size = max_bytes;
            let tensor = dev.upload(buf.slice(), form, &shape);
            dev.limits.max_buffer_size = 4096;
            for view in [
                tensor.layout.sliced(0, 1, 512),
                tensor.layout.sliced(1, 3, 1).transposed(&[1, 0]),
                tensor.layout.sliced(0, 1, 1).sliced(1, 3, 1).broadcast_to(&[9, 15]),
            ] {
                let mut expected = Vec::new();
                view.for_each_run(|at, n, stride| expected.extend((0..n).map(|i| values[at + i * stride])));
                assert_eq!(dev.download(&tensor.view(view)).to_i128s(), expected);
            }
        }
    }

    #[test]
    fn last_embedding_row_reads_only_its_copy_aligned_span() {
        let offset = 151_935 * 4096 + 1;
        let row = Layout::contiguous_at(&[1023], offset);
        for form in [Form::P8, Form::P16, Form::S32, Form::U32, Form::I64, Form::I128] {
            let span = form.readback_range(&row);
            let width = form.lane_bytes();
            assert!(span.start <= offset as u64 * width);
            assert!(offset as u64 * width - span.start < 4);
            assert_eq!(span.start % 4, 0);
            assert_eq!(span.end, ((offset + 1023) as u64 * width).next_multiple_of(4));
        }
    }
}
