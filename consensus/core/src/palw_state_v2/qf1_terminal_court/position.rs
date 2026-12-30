//! One bounded W12 checkpoint in the authenticated native delta. The
//! selected parent is the input of the fold, never an RPC tip. The full
//! state root including this row is checked by the native header owner.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use std::io;

pub(super) const KEY: &[u8] = b"TB1/carriage/position/v1";
pub(super) const SIZE: usize = 4 * 64 + 8;
#[derive(borsh::BorshDeserialize, borsh::BorshSerialize, Clone, Copy)]
struct Cursor {
    genesis: Hash64,
    rules: Hash64,
    parent: Hash64,
    tip: Hash64,
    number: u64,
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "TB1 selected cursor differs")
}

impl Cursor {
    fn decode(raw: &[u8]) -> io::Result<Self> {
        let c: Self = borsh::from_slice(raw)?;
        if [c.genesis, c.rules, c.parent, c.tip].contains(&Hash64::default())
            || c.tip == c.parent
            || c.tip == c.genesis
            || c.number == 0
            || (c.number == 1) != (c.parent == c.genesis)
        {
            return Err(invalid());
        }
        Ok(c)
    }
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    if let Some(raw) = route.aux.get(&(TABLE, KEY.to_vec())) {
        Cursor::decode(raw)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn tb1_selected_position(&self, genesis: Hash64, rules: Hash64) -> io::Result<u64> {
        let tip = self.last_point().ok_or_else(invalid)?.block;
        let raw = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, KEY.to_vec())));
        if tip == genesis && raw.is_none() && genesis != Hash64::default() && rules != Hash64::default() {
            return Ok(0);
        }
        let row = Cursor::decode(raw.ok_or(io::ErrorKind::WouldBlock)?)?;
        if (row.genesis, row.rules, row.tip) != (genesis, rules, tip) {
            return Err(invalid());
        }
        Ok(row.number)
    }
}

pub(in crate::palw_state_v2) fn advance(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    ctx: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("invalid W12 selected position transition");
    let (genesis, rules) = match (builder.extras.tb1_edge_genesis, builder.extras.tb1_edge_rules) {
        (None, None) => return Ok(()),
        (Some(g), Some(r)) if r.per_edge() && g != Hash64::default() => (g, r.id()),
        _ => return Err(bad()),
    };
    if ctx.block == genesis && parent.last_point().is_none() {
        return Ok(());
    }
    let p = parent.last_point().ok_or_else(bad)?;
    if p.block == ctx.block
        || ctx.block == genesis
        || ctx.block == Hash64::default()
        || ctx.blue_score <= p.blue_score
        || ctx.daa_score < p.daa_score
    {
        return Err(bad());
    }
    let number = parent.tb1_selected_position(genesis, rules).map_err(|_| bad())?.checked_add(1).ok_or_else(bad)?;
    let row = Cursor { genesis, rules, parent: p.block, tip: ctx.block, number };
    builder.write_kernel_row_encoded_v1(TABLE, KEY, Some(&row))
}

#[test]
fn w12_position_does_not_restart_at_a_new_term() {
    let h = Hash64::from_u64_word;
    let row = Cursor { genesis: h(1), rules: h(2), parent: h(1), tip: h(3), number: 1 };
    let bytes = borsh::to_vec(&row).unwrap();
    assert_eq!(bytes.len(), SIZE);
    assert_eq!(Cursor::decode(&bytes).unwrap().number, 1);
    assert!(Cursor::decode(&bytes[1..]).is_err());
    for other in [Cursor { number: 2, ..row }, Cursor { parent: h(9), ..row }, Cursor { tip: h(1), ..row }] {
        assert!(Cursor::decode(&borsh::to_vec(&other).unwrap()).is_err());
    }
}
