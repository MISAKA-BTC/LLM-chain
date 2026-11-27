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
