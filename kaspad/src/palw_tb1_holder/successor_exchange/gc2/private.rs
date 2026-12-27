//! TGC3 and TGC4 are one exchange per connection. The grant, funding,
//! both clocks and both rosters are authoritative on each turn. No
//! continuation grants authority to write on a new socket.
use super::transport::{Connection, Private};
use super::*;
use crate::palw_tb1_holder::vss_exchange::Guarded;

pub(super) fn open(grant: &DealerGrant, blue: u64, daa: u64) -> bool {
    (grant.exchange_from_blue..grant.exchange_until_blue).contains(&blue) && daa < grant.round.release_from_daa
}

impl ExchangeRoute {
    fn matches(self, current: Self) -> bool {
        self.view.1 == current.view.1
            && self.round == current.round
            && self.anchor == current.anchor
            && self.seat == current.seat
            && self.dealer == current.dealer
            && self.sender == current.sender
            && self.recipient == current.recipient
    }
}

impl Worker {
    pub(super) fn poll_private(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        blue: u64,
        daa: u64,
    ) -> io::Result<()> {
        let active = self.grants.iter().filter(|g| open(g, blue, daa));
        let keys = if active.clone().next().is_some() { LocalKeys::load_for(root, active, settings)? } else { None };
        let Some(keys) = keys else {
            self.private_dials = Default::default();
            self.sessions.private = Default::default();
            return Ok(());
        };

        // Keep one step for each direction AND one for new work. Even a
        // terminal error or a lost receipt cannot consume all three turns.
        let mut error = None;
        for direction in 0..2 {
            if let Some(item) = self.sessions.private[direction].pop_front()
                && let Err(e) = self.advance_private(native, view, root, settings, &keys, item)
            {
                error.get_or_insert(e);
            }
        }

        // Interleave different grants instead of spending a complete
        // 30-route sweep on the first one. The seat index is grant-local.
        let mut by_grant = Vec::new();
        for grant in self.grants.iter().filter(|g| open(g, blue, daa)) {
            let (seat, peers) = match keys.route(settings, grant) {
                Ok(Some(local)) => local,
                Ok(None) => continue,
                Err(e) => {
                    error.get_or_insert(e);
                    continue;
                }
            };
            let round = grant.round.round_ref()?;
            let mut candidates = Vec::new();
            for (dealer, sender, recipient, peer) in routes_for(seat) {
                if self.completed.get(&round).is_some_and(|done| done.contains(&(dealer, sender, recipient))) {
                    continue;
                }
                let key = ExchangeRoute { view, round, anchor: grant.authority_anchor, seat, dealer, sender, recipient };
                candidates.push((key, peer, peers[peer], grant));
            }
            if !candidates.is_empty() {
                by_grant.push(candidates);
            }
        }
        let width = by_grant.iter().map(Vec::len).max().unwrap_or_default();
        let routes: Vec<_> = (0..width).flat_map(|i| by_grant.iter().filter_map(move |row| row.get(i).copied())).collect();
        super::super::timing::sample("gc2_queued_routes", routes.len() as u128);
        self.private_dials
            .retain(|key, peer, address| routes.iter().any(|&(next, p, addr, _)| peer == p && address == addr && key.matches(next)));
        if let Some(dial) = self.private_dials.take(|_| true) {
            let conn = Connection::opened(dial)?;
            let item = Private { conn, progress: None, outgoing: true, enrolled: false };
            let result = self.advance_private(native, view, root, settings, &keys, item);
            return result.and(error.map_or(Ok(()), Err));
        }

        let profile = self.profile.ok_or_else(|| io::Error::other("GC2 profile unavailable"))?.id();
        let mut missing = BTreeSet::new();
        for _ in 0..routes.len() {
            let (key, peer, address, grant) = routes[self.cursor % routes.len()];
            self.cursor = self.cursor.wrapping_add(1);
            if self.private_dials.busy(peer) || !self.sessions.available(true, key.round, peer) {
                continue;
            }
            if let Some(dealer) = key.dealer
                && key.sender == key.seat
                && dealer != key.seat
            {
                // A local cross-check needs the original row. Defer only
                // these sends; a pull from that dealer remains eligible.
                if !missing.insert((key.round, dealer)) {
                    continue;
                }
                handover_votes::current(native, view.0, view.1)?;
                match keys.with_custody(root, profile, grant, key.seat, blue, false, |custody| {
                    custody.cross_source_present(dealer, &keys.storage)
                }) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(e) => {
                        error.get_or_insert(e);
                        continue;
                    }
                }
            }
            handover_votes::current(native, view.0, view.1)?;
            self.private_dials.start(key, peer, address, TIMEOUT, self.wake.clone())?;
            break;
        }
        error.map_or(Ok(()), Err)
    }

    pub(super) fn advance_private(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        keys: &LocalKeys,
        mut item: Private,
    ) -> io::Result<()> {
        let key = item.conn.key;
        let peer = item.conn.peer;
        let current = || handover_votes::current(native, view.0, view.1);
        current()?;
        if self.view != Some(view)
            || !same_history(native, key.view, view)?
            || !valid_route(key.sender, key.recipient, key.seat, !item.outgoing)
            || key.dealer.is_some_and(|dealer| dealer >= 4)
            || peer != if key.sender == key.seat { key.recipient } else { key.sender }
            || item.outgoing != (key.seat < peer)
            || !self.sessions.available(item.outgoing, key.round, peer)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }

        let profile = self.profile.ok_or_else(|| io::Error::other("GC2 profile unavailable"))?.id();
        let head = native.get_header(view.0).map_err(io::Error::other)?;
        let mut selected = None;
        for grant in &self.grants {
            if grant.authority_anchor == key.anchor && grant.round.round_ref()? == key.round {
                selected = Some(grant);
                break;
            }
        }
        let Some(grant) = selected else { return Ok(()) };
        if head.hash != view.0 || !open(grant, head.blue_score, head.daa_score) {
            return Ok(());
        }
        let Some((seat, peers)) = keys.route(settings, grant)? else { return Ok(()) };
        if seat != key.seat || peers[peer] != item.conn.address {
            return Ok(());
        }
        current()?;

        let finished = keys.with_custody(root, profile, grant, seat, head.blue_score, item.enrolled, |custody| {
            item.enrolled = true;
            if let Some(dealer) = key.dealer
                && key.sender == seat
                && dealer != seat
                && !custody.cross_source_present(dealer, &keys.storage)?
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if item.outgoing {
                let tag = if key.dealer.is_some() { CROSS_TAG } else { TAG };
                let dealer = key.dealer.map(|d| d as u8);
                let route = [key.sender as u8, key.recipient as u8];
                if !item
                    .conn
                    .write_parts(&[tag, profile.as_byte_slice(), key.round.as_byte_slice(), &route, dealer.as_slice()], current)?
                {
                    return Ok(false);
                }
            }
            current()?;
            let mut guarded = Guarded { stream: &mut item.conn.stream, current: &current };
            item.progress = custody.advance_transfer(
                head.blue_score,
                key.dealer,
                key.sender,
                key.recipient,
                &keys.channel,
                &keys.storage,
                &mut guarded,
                item.progress.take(),
            )?;
            Ok(item.progress.is_none())
        })?;
        current()?;
        if !finished {
            item.conn.key.view = view;
            self.sessions.private[usize::from(item.outgoing)].push_back(item);
        } else if item.outgoing {
            self.completed.entry(key.round).or_default().insert((key.dealer, key.sender, key.recipient));
        }
        Ok(())
    }
}

impl LocalKeys {
    fn with_custody<T>(
        &self,
        root: &Path,
        profile: Hash64,
        grant: &DealerGrant,
        seat: usize,
        blue: u64,
        enrolled: bool,
        action: impl FnOnce(&DealerCustody<'_>) -> io::Result<T>,
    ) -> io::Result<T> {
        let holder_keys = grant.holder_verification_keys();
        let plan = DealerPlan {
            protocol_profile: profile,
            round: &grant.round,
            exchange_until_blue: grant.exchange_until_blue,
            roster_keys: &holder_keys,
            channel_keys: &grant.channel_keys,
        };
        let custody = if enrolled {
            DealerCustody::resume(root, &plan, seat, &self.storage)?
        } else {
            DealerCustody::prepare(root, &plan, seat, blue, &self.storage)?
        };
        action(&custody)
    }
}
