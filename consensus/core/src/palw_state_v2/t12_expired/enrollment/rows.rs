//! Bound the T12 incident namespace. Only the explicit SavedRoute codec
//! accepts these frames. Historical scans, including T + digest, stay intact.
use super::super::{CONSUMED, Incident, origin::START, proposal::RECORD};
use super::*;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};

pub(super) const PREFIX: &[u8] = b"TB1/T12/expired-keys/";
pub(super) const OPEN_BYTES: usize = 3 * 8 + (64 + 3 * 8) + 64 + 4 * (64 + 8) + 2 * 64;

// Keep the existing T + 32 / T + 64 byte namespaces even when the
// beginning of a historical digest happens to contain this ASCII prefix.
pub(super) fn incident_key(k: &[u8]) -> bool {
    !matches!(k.len(), 33 | 65) && k.starts_with(PREFIX)
}

#[derive(Default)]
pub(crate) struct IncidentFrames {
    slots: u8,
    markers: u8,
}
impl IncidentFrames {
    pub(crate) fn scan<R: io::Read>(
        &mut self,
        table: u8,
        k: &[u8],
        frame: &mut NativeWireReaderV1<R>,
    ) -> io::Result<Option<NativeWireShapeV1>> {
        if table != TABLE || !incident_key(k) {
            return Ok(None);
        }
        let value = scan(k, frame)?;
        if frame.remaining() != 0 {
            return Err(invalid());
        }
        let (flags, bit) = if k.starts_with(SEAT) {
            (&mut self.slots, 1u8 << k[k.len() - 1])
        } else if k.starts_with(CONSUMED) {
            (&mut self.markers, 1)
        } else if k.starts_with(RECORD) {
            (&mut self.markers, 2)
        } else if k.starts_with(START) {
            (&mut self.markers, 4)
        } else {
            return Err(invalid());
        };
        if *flags & bit != 0 {
            return Err(invalid());
        }
        *flags |= bit;
        Ok(Some(value))
    }
    pub(crate) fn finish(&self, required: bool) -> io::Result<()> {
        match (self.slots, self.markers) {
            (0, 0) if !required => Ok(()),
            (0, _) => Err(invalid()),
            (_, 0) | (15, 7) => Ok(()),
            _ => Err(invalid()),
        }
    }
}

fn scan<R: io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.strip_prefix(SEAT).is_some_and(|tail| tail.len() == 65 && tail[64] < 4) {
        return <[u8; HEADER + PACKET]>::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(CONSUMED).is_some_and(|tail| tail.len() == 64) {
        return Hash64::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(RECORD).is_some_and(|tail| tail.len() == 64) {
        return <[Hash64; 8]>::scan_native_wire_v1(frame);
    }
    if k.strip_prefix(START).is_some_and(|tail| tail.len() == 64) {
        return <[u8; OPEN_BYTES]>::scan_native_wire_v1(frame);
    }
    Err(invalid())
}

// During collection only the four fixed slots may exist. Once closed,
// exactly those four and the three separately authenticated markers remain.
pub(super) fn check(state: &PalwChainStateV2, draft: &Draft, closed: Option<&Incident>) -> io::Result<()> {
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    let id = draft.id()?;
    let mut count = 0;
    for ((table, k), bytes) in rows.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if !incident_key(k) {
            continue;
        }
        count += 1;
        let mut frame = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        scan(k, &mut frame)?;
        if frame.remaining() != 0 {
            return Err(invalid());
        }
        if let Some(tail) = k.strip_prefix(SEAT) {
            if &tail[..64] != draft.incident.as_byte_slice() {
                return Err(invalid());
            }
        } else {
            let incident = closed.ok_or_else(invalid)?;
            if *k != incident.consumption_key()
                && k.strip_prefix(RECORD) != Some(id.as_byte_slice())
                && k.strip_prefix(START) != Some(id.as_byte_slice())
            {
                return Err(invalid());
            }
        }
    }
    if closed.is_some() && count != 7 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn same_records(
    left: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    right: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
) -> bool {
    fn records(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> impl Iterator<Item = (&(u8, Vec<u8>), &Vec<u8>)> {
        route
            .aux
            .range((TABLE, PREFIX.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(PREFIX))
            .filter(|((_, k), _)| incident_key(k))
    }
    records(left).eq(records(right))
}
