//! Preserve both pre-listing clock encodings byte for byte. Tag 2 was
//! invalid for the trailing Option in older versions.
use super::*;
use crate::palw_native_resource_v1::wire::wire_struct;
use borsh::{BorshDeserialize, BorshSerialize};
wire_struct!(Policy;u32,u32,u32,u32);
wire_struct!(Listing;Hash64,Hash64,u64,u64,u8,u8,Option<u64>);
wire_struct!(TradeRow;Hash64,Hash64,Hash64,u32,u64,u64,u64,u64,u64);
type Base = (u64, u64, u128, u32, u32, u64);
impl BorshSerialize for Profile {
    fn serialize<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        (self.activation_daa, self.max_step_ms, self.lot_atoms, self.max_tick, self.max_orders, self.max_lots).serialize(w)?;
        if let Some(policy) = self.listing {
            2u8.serialize(w)?;
            policy.serialize(w)?;
        }
        self.mdc.serialize(w)
    }
}
impl BorshDeserialize for Profile {
    fn deserialize_reader<R: io::Read>(r: &mut R) -> io::Result<Self> {
        let (activation_daa, max_step_ms, lot_atoms, max_tick, max_orders, max_lots) = Base::deserialize_reader(r)?;
        let (listing, mdc) = match u8::deserialize_reader(r)? {
            0 => (None, None),
            1 => (None, Some(mdc::Trial::deserialize_reader(r)?)),
            2 => (Some(Policy::deserialize_reader(r)?), Option::<mdc::Trial>::deserialize_reader(r)?),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        Ok(Self { activation_daa, max_step_ms, lot_atoms, max_tick, max_orders, max_lots, listing, mdc })
    }
}
impl NativeWireScanV1 for Profile {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        let base = Base::scan_native_wire_v1(r)?;
        r.step()?;
        match r.byte()? {
            0 => Ok(base),
            1 => base.merge(mdc::Trial::scan_native_wire_v1(r)?),
            2 => base.merge(Policy::scan_native_wire_v1(r)?)?.merge(Option::<mdc::Trial>::scan_native_wire_v1(r)?),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}
