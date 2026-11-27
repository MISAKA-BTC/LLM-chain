//! Optional adapter observation on the local worker handshake.
use super::{Read, Write, invalid, io};

pub const INFO_ENV: &str = "MISAKA_TIR_PROJECTION_INFO_V1";
pub(super) const INFO_READY: &[u8; 8] = b"PGMPRJI1";
const MAX_TEXT: usize = 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkerDeviceInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub driver_info: String,
    pub vendor_id: u32,
    pub device_id: u32,
    /// Observed capacity after applying the configured discrete-pool limit.
    /// Shared host memory uses None.
    pub separate_pool_bytes: Option<u64>,
}

/// Optional fixed-width capability frame from the worker opening the adapter.
pub const LIMITS_ENV: &str = "MISAKA_TIR_PROJECTION_LIMITS_V1";
pub(super) const LIMITS_FRAME: &[u8; 8] = b"PGMPRJL1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkerAdapterLimits {
    pub max_buffer_bytes: u64,
    pub max_binding_bytes: u64,
    pub storage_offset_alignment: u32,
    pub storage_bindings: u32,
    pub group_bindings: u32,
    pub workgroup_invocations: u32,
    pub workgroup_xyz: [u32; 3],
    pub workgroup_storage_bytes: u32,
    pub workgroups_per_dimension: u32,
    pub subgroup_size_range: [u32; 2],
    pub subgroup_supported: bool,
    pub shader_int64_enabled: bool,
}

impl WorkerAdapterLimits {
    pub fn write_frame(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(LIMITS_FRAME)?;
        writer.write_all(&self.max_buffer_bytes.to_le_bytes())?;
        writer.write_all(&self.max_binding_bytes.to_le_bytes())?;
        for value in [
            self.storage_offset_alignment,
            self.storage_bindings,
            self.group_bindings,
            self.workgroup_invocations,
            self.workgroup_xyz[0],
            self.workgroup_xyz[1],
            self.workgroup_xyz[2],
            self.workgroup_storage_bytes,
            self.workgroups_per_dimension,
            self.subgroup_size_range[0],
            self.subgroup_size_range[1],
        ] {
            writer.write_all(&value.to_le_bytes())?;
        }
        writer.write_all(&[u8::from(self.subgroup_supported), u8::from(self.shader_int64_enabled)])
    }

    pub(super) fn read(reader: &mut impl Read) -> io::Result<Self> {
        fn word<const N: usize>(reader: &mut impl Read) -> io::Result<[u8; N]> {
            let mut bytes = [0; N];
            reader.read_exact(&mut bytes)?;
            Ok(bytes)
        }
        let max_buffer_bytes = u64::from_le_bytes(word(reader)?);
        let max_binding_bytes = u64::from_le_bytes(word(reader)?);
        let mut next = || word(reader).map(u32::from_le_bytes);
        let limits = Self {
            max_buffer_bytes,
            max_binding_bytes,
            storage_offset_alignment: next()?,
            storage_bindings: next()?,
            group_bindings: next()?,
            workgroup_invocations: next()?,
            workgroup_xyz: [next()?, next()?, next()?],
            workgroup_storage_bytes: next()?,
            workgroups_per_dimension: next()?,
            subgroup_size_range: [next()?, next()?],
            subgroup_supported: false,
            shader_int64_enabled: false,
        };
        let flags = word::<2>(reader)?;
        if flags.iter().any(|&b| b > 1) {
            return Err(invalid());
        }
        Ok(Self { subgroup_supported: flags[0] == 1, shader_int64_enabled: flags[1] == 1, ..limits })
    }
}

pub(super) fn write_text(writer: &mut impl Write, value: &str) -> io::Result<()> {
    let mut end = value.len().min(MAX_TEXT);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    writer.write_all(&(end as u16).to_le_bytes())?;
    writer.write_all(&value.as_bytes()[..end])
}

pub(super) fn read_text(reader: &mut impl Read) -> io::Result<String> {
    let mut length = [0; 2];
    reader.read_exact(&mut length)?;
    let n = u16::from_le_bytes(length) as usize;
    if n > MAX_TEXT {
        return Err(invalid());
    }
    let mut bytes = vec![0; n];
    reader.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| invalid())
}

impl WorkerDeviceInfo {
    pub(super) fn write(&self, writer: &mut impl Write) -> io::Result<()> {
        for s in [&self.name, &self.backend, &self.device_type, &self.driver, &self.driver_info] {
            write_text(writer, s)?;
        }
        writer.write_all(&self.vendor_id.to_le_bytes())?;
        writer.write_all(&self.device_id.to_le_bytes())?;
        writer.write_all(&self.separate_pool_bytes.unwrap_or(0).to_le_bytes())
    }

    pub(super) fn read(reader: &mut impl Read) -> io::Result<Self> {
        let name = read_text(reader)?;
        let backend = read_text(reader)?;
        let device_type = read_text(reader)?;
        let driver = read_text(reader)?;
        let driver_info = read_text(reader)?;
        let mut ids = [0; 16];
        reader.read_exact(&mut ids)?;
        let capacity = u64::from_le_bytes(ids[8..].try_into().unwrap());
        Ok(Self {
            name,
            backend,
            device_type,
            driver,
            driver_info,
            vendor_id: u32::from_le_bytes(ids[..4].try_into().unwrap()),
            device_id: u32::from_le_bytes(ids[4..8].try_into().unwrap()),
            separate_pool_bytes: (capacity != 0).then_some(capacity),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_limits_are_exact_fixed_width_and_reject_invalid_frames() {
        let limits = WorkerAdapterLimits {
            max_buffer_bytes: 1 << 38,
            max_binding_bytes: 1 << 33,
            storage_offset_alignment: 256,
            storage_bindings: 7,
            group_bindings: 12,
            workgroup_invocations: 512,
            workgroup_xyz: [512, 32, 4],
            workgroup_storage_bytes: 32768,
            workgroups_per_dimension: 65535,
            subgroup_size_range: [4, 64],
            subgroup_supported: false,
            shader_int64_enabled: true,
        };
        let mut frame = Vec::new();
        limits.write_frame(&mut frame).unwrap();
        assert_eq!(frame.len(), 70);
        assert_eq!(&frame[..8], LIMITS_FRAME);
        assert_eq!(WorkerAdapterLimits::read(&mut &frame[8..]).unwrap(), limits);
        for cut in 8..frame.len() {
            assert!(WorkerAdapterLimits::read(&mut &frame[8..cut]).is_err());
        }
        *frame.last_mut().unwrap() = 2;
        assert!(WorkerAdapterLimits::read(&mut &frame[8..]).is_err());
    }
}
