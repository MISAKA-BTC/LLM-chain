//! Bound the proposed table-212 namespace on resume. This parser is not
//! installed in the active network's consensus or snapshot decoder.
use super::super::{CONSUMED, Incident, origin::START, proposal::RECORD};
use super::*;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};

const PREFIX: &[u8] = b"TB1/T12/expired-keys/";
pub(super) const OPEN_BYTES: usize = (64 + 3 * 8) + 64 + 4 * (64 + 8) + 2 * 64;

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
