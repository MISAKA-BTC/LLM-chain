//! The Header Borsh suffix is selected by its declared version, never by EOF.
use super::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use crate::header::{GC2_HEADER_VERSION, Gc2HeaderExtension, Header};
use std::io::{self, Read};

impl NativeWireScanV1 for Header {
    fn scan_native_wire_v1<R: Read>(reader: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        reader.step()?;
        let mut shape = <crate::BlockHash as NativeWireScanV1>::scan_native_wire_v1(reader)?;
        reader.step()?;
        let version = reader.short()?;
        Gc2HeaderExtension::encoded_len_for_version(version)?;
        shape = shape.merge(<crate::header::CompressedParents as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::MerkleRoot as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::AcceptedIdMerkleRoot as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::Hash64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u32 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u8 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::BlueWorkType as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<u64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::PruningPoint as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::Hash64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::Hash64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::Hash64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<crate::Hash64 as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        shape = shape.merge(<Vec<u8> as NativeWireScanV1>::scan_native_wire_v1(reader)?)?;
        if version == GC2_HEADER_VERSION {
            reader.step()?;
            let mut bytes = [0; Gc2HeaderExtension::ENCODED_LEN];
            reader.read_exact(&mut bytes)?;
            Gc2HeaderExtension::from_bytes(&bytes)?;
        }
        Ok(shape)
    }
}
