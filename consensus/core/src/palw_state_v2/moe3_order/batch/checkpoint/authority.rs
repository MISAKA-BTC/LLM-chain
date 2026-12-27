//! Restore authority independently of the spendable POSITION balance.
//! A valid approval may outlive every released atom and the original bond.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1 as Route;
use std::io::{Error, ErrorKind};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid POSITION authority or cancellation journal")
}

fn hash(bytes: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?))
}

fn market(r: &Route, model: Hash64) -> io::Result<()> {
    let live = r.aux.contains_key(&(TABLE, key(b'n', model.as_byte_slice())));
    let retired = r.aux.contains_key(&(TABLE, index(RETIRED, model)));
    if live == retired {
        return Err(invalid());
    }
    Ok(())
}

fn authorities(r: &Route) -> io::Result<()> {
    for (suffix, raw) in mdc::rows(r, b"MOE3N") {
        if suffix.len() != 128 || borsh::from_slice::<u64>(raw)? == 0 {
            return Err(invalid());
        }
        market(r, hash(&suffix[..64])?)?;
    }
    for (suffix, raw) in mdc::rows(r, b"MOE3A") {
        grant(r, suffix, raw)?;
    }
    Ok(())
}

pub(super) fn grant(r: &Route, suffix: &[u8], raw: &[u8]) -> io::Result<()> {
    let offset = suffix.len().checked_sub(128).ok_or_else(invalid)?;
    let (source, accounts) = suffix.split_at(offset);
    let owner = hash(&accounts[..64])?;
    let spender = hash(&accounts[64..])?;
    let (kind, data) = source.split_at_checked(5).ok_or_else(invalid)?;
    let model = hash(data.get(..64).ok_or_else(invalid)?)?;
    let canonical = match kind {
        b"MOE3h" if data.len() == 128 => wallet_position(model, owner),
        b"MOE3p" if data.len() == 132 => {
            let tx = hash(&data[64..128])?;
            let ix = u32::from_be_bytes(data[128..].try_into().map_err(|_| invalid())?);
            position(model, PalwBondKeyV2(crate::tx::TransactionOutpoint::new(tx, ix)))
        }
        _ => return Err(invalid()),
    };
    // A transferFrom consumes the spender's nonce, but the original
    // approval always consumed one of the owner's nonces first.
    if !r.aux.contains_key(&(TABLE, account_key(b'N', model, owner)))
        || &allowance_key(&canonical, owner, spender)[5..] != suffix
        || borsh::from_slice::<u128>(raw)? == 0
    {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::palw_state_v2::moe3_order::batch) fn verify(r: &Route, clock: Option<Clock>) -> io::Result<()> {
    authorities(r)?;
    let mut cancellations: Vec<&[u8; 64]> = Vec::new();
    // Reserve only references to actual rows, never a count from the wire.
    cancellations
        .try_reserve_exact(mdc::rows(r, CANCEL).count())
        .map_err(|_| Error::new(ErrorKind::OutOfMemory, "market cancellation checkpoint workspace"))?;
    for (suffix, bytes) in mdc::rows(r, CANCEL) {
        let target = hash(suffix)?;
        let (block, transaction): (Hash64, Hash64) = borsh::from_slice(bytes)?;
        if clock.is_none()
            || block == Hash64::default()
            || transaction == Hash64::default()
            || transaction == target
            || [OPEN, FILL].into_iter().any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, target))))
        {
            return Err(invalid());
        }
        // A replacement can itself be the next order, including the target
        // of a later cancellation. Its transaction may cancel just one target.
        cancellations.push(bytes[64..].try_into().map_err(|_| invalid())?);
    }
    cancellations.sort_unstable();
    if cancellations.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid());
    }
    for (suffix, bytes) in mdc::rows(r, CLOSE) {
        let (start, now, p) = clock.ok_or_else(invalid)?;
        let ((block, model, period, root), _, _): Receipt = borsh::from_slice(bytes)?;
        if receipt_id(block, model, period, root) != hash(suffix)?
            || (p.listing.is_none() && period >= now.checked_sub(start).ok_or_else(invalid)? / PERIOD_MS)
        {
            return Err(invalid());
        }
    }
    // Legacy cancellations retained no owner, limits or amount. A filled
    // order, on the other hand, always identifies its exact clearing.
    for (suffix, bytes) in mdc::rows(r, FILL) {
        let order = hash(suffix)?;
        let (_, _, p) = clock.ok_or_else(invalid)?;
        let ((receipt, _, buy), (lots, filled, cash, atoms)): Outcome = borsh::from_slice(bytes)?;
        let ((_, model, period, _), (price, matched, pooled, _, _), _): Receipt =
            r.aux_row(TABLE, &index(CLOSE, receipt)).ok_or_else(invalid)?;
        let rate = if burn_only_book(r) || r.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice()))) {
            Creator::Genesis
        } else {
            Creator::LegacyRegistered
        };
        let unit = rate.fees(100).net;
        let tick = price / unit;
        if r.aux.contains_key(&(TABLE, index(OPEN, order)))
            || (p.listing.is_some() && period >= u64::from(crate::palw_model_market_v1::moe3::auction::listing::ROUNDS))
            || price % unit != 0
            || tick > u64::from(p.max_tick)
            || (filled > 0 && price == 0)
            || matched.checked_add(pooled).is_none_or(|sum| sum < filled)
            || lots == 0
            || lots > p.max_lots
            || filled > lots
            || (buy && atoms != 0)
            || (!buy && (cash != 0 || u128::from(lots - filled).checked_mul(p.lot_atoms) != Some(atoms)))
        {
            return Err(invalid());
        }
        if buy {
            let scale = lots.checked_mul(100).ok_or_else(invalid)?;
            let reserve =
                tick.checked_mul(100).and_then(|x| x.checked_mul(filled)).and_then(|x| x.checked_add(cash)).ok_or_else(invalid)?;
            let limit = reserve / scale;
            if reserve % scale != 0 || limit == 0 || limit > u64::from(p.max_tick) || (filled > 0 && limit < tick) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn route() -> Route {
        Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }
    fn clock() -> Clock {
        (
            0,
            PERIOD_MS,
            Profile {
                activation_daa: 1,
                max_step_ms: PERIOD_MS,
                lot_atoms: 10,
                max_tick: 150,
                max_orders: 8,
                max_lots: 50,
                mdc: None,
                listing: None,
            },
        )
    }

    #[test]
    fn owner_grant_survives_an_empty_balance_but_requires_its_original_nonce() {
        let mut r = route();
        let (model, owner, spender) = (h(5), h(6), h(7));
        let nonce = (TABLE, account_key(b'N', model, owner));
        r.aux.insert((TABLE, key(b'n', model.as_byte_slice())), vec![]);
        r.aux.insert(nonce.clone(), borsh::to_vec(&1u64).unwrap());
        let grant = |source: Vec<u8>| (TABLE, allowance_key(&source, owner, spender));
        let approved = borsh::to_vec(&u128::MAX).unwrap();
        let wallet = grant(wallet_position(model, owner));
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(8), 256));
        r.aux.insert(wallet.clone(), approved.clone());
        r.aux.insert(grant(position(model, bond)), approved.clone());
        authorities(&r).unwrap();
        let wrong = grant(wallet_position(model, spender));
        r.aux.insert(wrong.clone(), approved.clone());
        assert!(authorities(&r).is_err());
        r.aux.remove(&wrong);
        r.aux.insert(nonce.clone(), borsh::to_vec(&0u64).unwrap());
        assert!(authorities(&r).is_err());
        r.aux.remove(&nonce);
        assert!(authorities(&r).is_err());
        r.aux.insert(nonce, borsh::to_vec(&2u64).unwrap());
        r.aux.insert(wallet.clone(), vec![0; 16]);
        assert!(authorities(&r).is_err());
        r.aux.remove(&wallet);
        authorities(&r).unwrap();
    }

    #[test]
    fn cancellation_chain_permits_replacement_but_never_reuses_the_same_transaction() {
        let mut r = route();
        let put = |r: &mut Route, target, tx| {
            r.aux.insert((TABLE, index(CANCEL, h(target))), borsh::to_vec(&(h(90), h(tx))).unwrap());
        };
        put(&mut r, 1, 2);
        put(&mut r, 2, 3);
        verify(&r, Some(clock())).unwrap();
        assert!(verify(&r, None).is_err());
        put(&mut r, 4, 3);
        assert!(verify(&r, Some(clock())).is_err());
        put(&mut r, 4, 4);
        assert!(verify(&r, Some(clock())).is_err());
    }

    #[test]
    fn retained_fill_must_open_the_original_round_and_release_the_exact_change() {
        let mut r = route();
        let id = receipt_id(h(2), h(3), 0, h(4));
        let receipt: Receipt = ((h(2), h(3), 0, h(4)), (9500, 1, 0, 975, 0), h(5));
        r.aux.insert((TABLE, key(b'z', h(3).as_byte_slice())), borsh::to_vec(&h(3)).unwrap());
        let put = |r: &mut Route, cash| {
            let row: Outcome = ((id, h(8), true), (2, 1, cash, 0));
            r.aux.insert((TABLE, index(FILL, h(9))), borsh::to_vec(&row).unwrap());
        };
        put(&mut r, 10000);
        assert!(verify(&r, Some(clock())).is_err());
        r.aux.insert((TABLE, index(CLOSE, id)), borsh::to_vec(&receipt).unwrap());
        verify(&r, Some(clock())).unwrap();
        put(&mut r, 9999);
        assert!(verify(&r, Some(clock())).is_err());
    }
}
