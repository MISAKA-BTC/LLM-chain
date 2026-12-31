//! Recover exactly the two batches installed by begin(). No authority to
//! release funds. The reconstructed prior is private to an independent replay.
use super::super::{Funding, Lane, Paid, Service};
use super::{Book, Id};
use std::io;

const WORDS: usize = 6 + 4 + 6 + 4 + 5 * 9;
const ONE: usize = 8 * WORDS;
pub(crate) const MAX_BYTES: usize = 1 + ONE * 3 + 64;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 service terms and funded batches")
}

impl Service {
    // This is also the byte order committed by the VSS round.
    pub(crate) fn service_bytes(self) -> [u8; ONE] {
        let lane = self.lane;
        let mut bytes = [0; ONE];
        let fields = [lane.start_edges, self.first_freeze, lane.freeze_from_daa, lane.release_daa, lane.end_daa, lane.max_edges]
            .into_iter()
            .chain(lane.phase_edges)
            .chain(lane.min_blue)
            .chain(self.rates)
            .chain(self.demand.into_iter().flatten());
        for (chunk, n) in bytes.chunks_exact_mut(8).zip(fields) {
            chunk.copy_from_slice(&n.to_le_bytes());
        }
        bytes
    }

    fn read(data: &mut &[u8]) -> io::Result<Self> {
        let (bytes, rest) = data.split_first_chunk::<ONE>().ok_or_else(invalid)?;
        let mut words = bytes.chunks_exact(8);
        let mut next = || u64::from_le_bytes(words.next().expect("fixed service word count").try_into().expect("eight bytes"));
        let start_edges = next();
        let first_freeze = next();
        let freeze_from_daa = next();
        let release_daa = next();
        let end_daa = next();
        let max_edges = next();
        let phase_edges = std::array::from_fn(|_| next());
        let min_blue = std::array::from_fn(|_| next());
        let rates = std::array::from_fn(|_| next());
        let demand = std::array::from_fn(|_| std::array::from_fn(|_| next()));
        *data = rest;
        let lane = Lane { start_edges, phase_edges, min_blue, freeze_from_daa, release_daa, end_daa, max_edges };
        Ok(Self { lane, first_freeze, rates, demand })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Terms {
    pub role: Service,
    pub paid: Option<(Id, Service, Service)>,
}

impl Terms {
    pub(crate) fn encoded_len(has_paid: bool) -> usize {
        if has_paid { MAX_BYTES } else { 1 + ONE }
    }

    pub(crate) fn append(self, data: &mut Vec<u8>) {
        data.push(u8::from(self.paid.is_some()));
        data.extend_from_slice(&self.role.service_bytes());
        if let Some((owner, exec, panel)) = self.paid {
            data.extend_from_slice(&owner);
            data.extend_from_slice(&exec.service_bytes());
            data.extend_from_slice(&panel.service_bytes());
        }
    }

    pub(crate) fn read(data: &mut &[u8]) -> io::Result<Self> {
        let (&tag, rest) = data.split_first().ok_or_else(invalid)?;
        *data = rest;
        let role = Service::read(data)?;
        let paid = match tag {
            0 => None,
            1 => {
                let (id, rest) = data.split_first_chunk::<64>().ok_or_else(invalid)?;
                if *id == [0; 64] {
                    return Err(invalid());
                }
                *data = rest;
                Some((*id, Service::read(data)?, Service::read(data)?))
            }
            _ => return Err(invalid()),
        };
        Ok(Self { role, paid })
    }
}

impl Book {
    /// Validate the current batches even during snapshot decoding, when
    /// there is no trusted acceptance header. Full selected replay is still
    /// required before using a projection. No synthetic header or DAA here.
    pub(crate) fn check_recorded_windows(&self, role: Id, base: u64, terms: Terms) -> io::Result<()> {
        use super::super::super::selected_edges::Clock;
        use super::super::{check_funding, check_paid_windows, service_slots};
        let mut expected = Vec::with_capacity(10);
        let mut check = |owner: Id, services: &[Service], fixed: usize| -> io::Result<_> {
            let batch = self.owners.get(&owner).and_then(Option::as_ref).ok_or_else(invalid)?;
            let duties = batch.slots.get(fixed..).ok_or_else(invalid)?;
            let funding = Funding { owner, coins: &batch.coins, duties };
            check_funding(base, &funding, fixed).map_err(|_| invalid())?;
            expected.clear();
            let mut ready = [0; 2];
            for (slot, service) in ready.iter_mut().zip(services) {
                let (cuts, insufficient) = Clock::layout(service.lane, service.rates).map_err(|_| invalid())?;
                if insufficient
                    || service.demand[4][0] != 1
                    || service.first_freeze <= cuts[4]
                    || service.first_freeze > service.lane.max_edges
                {
                    return Err(invalid());
                }
                *slot = service_slots(base, service, &mut expected).map_err(|_| invalid())?;
            }
            if !batch.slots.starts_with(&expected) {
                return Err(invalid());
            }
            Ok((funding, ready, batch))
        };
        check(role, &[terms.role], 5)?;
        if let Some((owner, exec, panel)) = terms.paid {
            if owner == role {
                return Err(invalid());
            }
            let (funding, [exec_ready, panel_ready], batch) = check(owner, &[exec, panel], 13)?;
            let follow_on = batch.slots[10..13].try_into().map_err(|_| invalid())?;
            let paid = Paid { exec, panel, funding, follow_on };
            check_paid_windows(base, &paid, exec_ready, panel_ready).map_err(|_| invalid())?;
        }
        Ok(())
    }

    /// A first booking cannot inherit a live duty or a retired owner.
    /// Even a tombstone changes future admission and the storage charge.
    pub(crate) fn check_initial_owners(&self, role: Id, terms: Terms) -> io::Result<()> {
        if self.owners.len() != 1 + usize::from(terms.paid.is_some())
            || !self.contains(role)
            || terms.paid.is_some_and(|(payer, _, _)| payer == role || !self.contains(payer))
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Remove only from the temporary predecessor. Ordinary release would
    /// leave a retired ID and prevent the required exact replay.
    pub(crate) fn replay_inputs(&self, role: Id, terms: Terms) -> io::Result<(Book, Funding<'_>, Option<Paid<'_>>)> {
        let mut prior = self.clone();
        let mut take = |owner: Id, fixed: usize| -> io::Result<Funding<'_>> {
            let batch = self.owners.get(&owner).and_then(Option::as_ref).ok_or_else(invalid)?;
            if owner == [0; 64]
                || batch.slots.len() <= fixed
                || batch.coins.is_empty()
                || prior.owners.remove(&owner).flatten().is_none()
            {
                return Err(invalid());
            }
            prior.slots = prior.slots.checked_sub(batch.slots.len()).ok_or_else(invalid)?;
            for coin in &batch.coins {
                if !prior.coins.remove(coin) {
                    return Err(invalid());
                }
            }
            Ok(Funding { owner, coins: &batch.coins, duties: &batch.slots[fixed..] })
        };
        let funding = take(role, 5)?;
        let paid = match terms.paid {
            None => None,
            Some((owner, exec, panel)) => {
                let funding = take(owner, 13)?;
                let batch = self.owners.get(&owner).and_then(Option::as_ref).ok_or_else(invalid)?;
                let follow_on = batch.slots[10..13].try_into().map_err(|_| invalid())?;
                Some(Paid { exec, panel, funding, follow_on })
            }
        };
        Ok((prior, funding, paid))
    }
}
