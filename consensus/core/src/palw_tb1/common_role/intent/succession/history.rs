//! Canonical selected-state index, bounded before allocating rows. A receipt
//! here is a reference to an accepted transaction, not a portable signature.
use super::*;
use crate::palw_tb1::common_role::promotion;
use std::collections::{BTreeMap, BTreeSet};

/// A selected transition, including the outer Borsh byte-vector prefix,
/// must fit one authenticated aux value. The remaining transition events
/// and the service reservation reduce the space available to the roster.
pub const MAX_HISTORY_BYTES: usize = crate::palw_state_auth_map_v1::AUTH_MAP_MAX_VALUE_LEN_V1 as usize - 4;
const ROW_BYTES: usize = BODY - 8 + 24 + 8 + 64 + 64 + 1;
const WITHDRAW_BYTES: usize = 24 + 64;

fn after(earlier: Position, later: Position) -> bool {
    later.edge > earlier.edge && later.reached(earlier) && later.blue - earlier.blue >= later.edge - earlier.edge
}

impl BorshDeserialize for Roster {
    fn deserialize_reader<R: io::Read>(reader: &mut R) -> io::Result<Self> {
        let [normal, recovery] = <[Option<Scope>; 2]>::deserialize_reader(reader)?;
        let mut roster = Self::new(normal.ok_or_else(invalid)?, recovery)?;
        let mut remaining = MAX_HISTORY_BYTES.checked_sub(borsh::object_length(&roster)?).ok_or_else(invalid)?;
        for lane in 0..2 {
            let count = u32::deserialize_reader(reader)?;
            let limit = roster.scopes[lane].as_ref().map_or(0, |s| s.terms.max_candidates);
            if count > limit || count as usize > remaining / ROW_BYTES {
                return Err(invalid());
            }
            // Never reserve an attacker-declared count before reading its data.
            for _ in 0..count {
                let row = Record::deserialize_reader(reader)?;
                let bytes = ROW_BYTES + if row.withdrawn.is_some() { WITHDRAW_BYTES } else { 0 };
                remaining = remaining.checked_sub(bytes).ok_or_else(invalid)?;
                roster.rows[lane].push(row);
            }
        }
        roster.validate_history()?;
        Ok(roster)
    }
}

impl Roster {
    /// Original maximum index size, including a withdrawal for every
    /// candidate. Reject an unrepresentable reservation before collecting fees.
    pub fn history_reservation(&self) -> io::Result<usize> {
        let header = borsh::object_length(&self.scopes)? + 2 * 4;
        let bytes = self.scopes.iter().flatten().try_fold(header, |total, scope| {
            total.checked_add((scope.terms.max_candidates as usize).checked_mul(ROW_BYTES + WITHDRAW_BYTES)?)
        });
        bytes.filter(|&n| n <= MAX_HISTORY_BYTES).ok_or_else(invalid)
    }

    /// Check the index independently of a live tip. The exact inclusion
    /// positions form one sequence even though storage is in operator order.
    pub fn validate_history(&self) -> io::Result<()> {
        Self::new(self.scope(0)?.clone(), self.scopes[1].clone())?;
        if borsh::object_length(self)? > MAX_HISTORY_BYTES {
            return Err(invalid());
        }
        let mut receipts = BTreeSet::new();
        let mut clocks = Vec::new();
        let mut keys = BTreeSet::new();
        let mut bonds = BTreeMap::new();
        let mut inputs = BTreeSet::new();
        for (lane, rows) in self.rows.iter().enumerate() {
            if rows.is_empty() {
                continue;
            }
            let scope = self.scope(lane)?;
            let domain = scope.id();
            let mut previous = None;
            let mut local = BTreeSet::new();
            if rows.len() > scope.terms.max_candidates as usize {
                return Err(invalid());
            }
            for row in rows {
                let app = &row.application;
                let seat = app.participant;
                let fees = app.mandate;
                if app.scope != domain
                    || !scope.window.contains(row.accepted)
                    || !fees.valid(seat, scope)
                    || row.charged == 0
                    || row.charged > fees.join.cap
                    || [seat.operator, seat.bond.0.transaction_id, row.owner, row.receipt].contains(&Hash64::default())
                    || previous.is_some_and(|old| old >= seat.operator)
                    || !local.insert(seat.bond)
                    || !receipts.insert(row.receipt)
                    || app.keys.iter().any(|k| *k == Hash64::default() || *k == row.owner || !keys.insert(*k))
                    || fees.points().iter().any(|p| !inputs.insert((p.transaction_id, p.index)))
                {
                    return Err(invalid());
                }
                previous = Some(seat.operator);
                if let Some((operator, owner, active)) = bonds.insert(seat.bond, (seat.operator, row.owner, row.withdrawn.is_none())) {
                    if (operator, owner) != (seat.operator, row.owner) {
                        return Err(invalid());
                    }
                    if active && row.withdrawn.is_none() {
                        self.scope(0)?.terms.exposure_sompi.checked_add(scope.terms.exposure_sompi).ok_or_else(invalid)?;
                    }
                }
                clocks.push(row.accepted);
                if let Some((at, receipt)) = row.withdrawn {
                    if !scope.window.contains(at)
                        || !after(row.accepted, at)
                        || receipt == Hash64::default()
                        || !receipts.insert(receipt)
                    {
                        return Err(invalid());
                    }
                    clocks.push(at);
                }
            }
        }
        clocks.sort_unstable_by_key(|at| at.edge);
        if clocks.windows(2).any(|pair| !after(pair[0], pair[1]))
            || bonds.keys().any(|b| inputs.contains(&(b.0.transaction_id, b.0.index)))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn check_next_receipt(&self, at: Position, txid: Hash64) -> io::Result<()> {
        if txid == Hash64::default()
            || self.rows.iter().flatten().any(|r| {
                r.receipt == txid
                    || !after(r.accepted, at)
                    || r.withdrawn.is_some_and(|(withdrawn, id)| id == txid || !after(withdrawn, at))
            })
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn check_cut(&self, stable: Position) -> io::Result<()> {
        if self.scopes.iter().flatten().any(|s| !s.window.expired(stable))
            || self.rows.iter().flatten().any(|r| !after(r.accepted, stable) || r.withdrawn.is_some_and(|(at, _)| !after(at, stable)))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn projection(
        &self,
        scope: &Scope,
        candidates: Vec<CommonRoleSeat>,
        keys: Vec<[Hash64; 4]>,
        block: Hash64,
        state_root: Hash64,
        stable: Position,
    ) -> io::Result<Frozen> {
        if block == Hash64::default() || state_root == Hash64::default() {
            return Err(invalid());
        }
        let root = digest(
            b"MISAKA/TB1/intent/frozen/v2",
            &borsh::to_vec(&(&self.scopes, &self.rows, block, state_root, stable, scope.recovery, &candidates, &keys))?,
        );
        Ok(Frozen {
            data: FrozenData { candidates, keys, root },
            transition: scope.transition(),
            rules: scope.rules,
            round: scope.round,
            recovery: scope.recovery,
        })
    }

    fn active_record(&self, lane: usize, seat: CommonRoleSeat) -> io::Result<&Record> {
        let rows = self.rows.get(lane).ok_or_else(invalid)?;
        let at = rows.binary_search_by_key(&seat.operator, |r| r.application.participant.operator).map_err(|_| invalid())?;
        let row = &rows[at];
        if row.withdrawn.is_some() || row.application.participant != seat {
            return Err(invalid());
        }
        Ok(row)
    }

    fn live_keys(&self, lane: usize, seat: CommonRoleSeat) -> io::Result<[Hash64; 4]> {
        Ok(self.active_record(lane, seat)?.application.keys)
    }

    pub(crate) fn registration_authority(&self, lane: usize, seat: CommonRoleSeat) -> io::Result<(Hash64, Hash64, Mandate)> {
        let scope = self.scope(lane)?;
        let app = self.active_record(lane, seat)?.application;
        if app.scope != scope.id() || !app.mandate.valid(seat, scope) {
            return Err(invalid());
        }
        Ok((scope.network, scope.round, app.mandate))
    }

    /// Shared by ordinary admission and retained personal registrations. The
    /// selected transaction verifies the payment witness and exact change.
    pub(crate) fn validate_charge(
        &self,
        lane: usize,
        seat: CommonRoleSeat,
        owner: &[u8; MLDSA87_PUBKEY_LEN],
        fee: u64,
        at: Position,
    ) -> io::Result<()> {
        let (_, _, mandate) = self.registration_authority(lane, seat)?;
        let row = self.active_record(lane, seat)?;
        self.check_cut(at)?;
        if *owner == [0; MLDSA87_PUBKEY_LEN]
            || channel_commitment(owner) != row.owner
            || row.charged == 0
            || row.charged > mandate.join.cap
            || fee == 0
            || fee > mandate.registration.cap
            || fee.checked_add(row.charged).is_none_or(|total| total > mandate.total_cap)
            || at.daa >= mandate.until_exclusive_daa
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Reopen the selected freeze commitment from its original authenticated
    /// cut. A candidate list may exclude applicants ineligible at that cut.
    /// Omission, substitution and a missing lane are detected before reuse.
    #[allow(clippy::too_many_arguments)]
    pub fn reopen_frozen(
        &self,
        lane: usize,
        candidates: &[CommonRoleSeat],
        block: Hash64,
        state_root: Hash64,
        stable: Position,
        expected: Hash64,
    ) -> io::Result<Frozen> {
        self.validate_history()?;
        let scope = self.scope(lane)?;
        self.check_cut(stable)?;
        if candidates.len() < 4
            || candidates.len() > self.rows[lane].len()
            || candidates.windows(2).any(|w| w[0].operator >= w[1].operator)
        {
            return Err(invalid());
        }
        let keys = candidates.iter().map(|seat| self.live_keys(lane, *seat)).collect::<io::Result<_>>()?;
        let frozen = self.projection(scope, candidates.to_vec(), keys, block, state_root, stable)?;
        if frozen.root != expected {
            return Err(invalid());
        }
        Ok(frozen)
    }

    /// Checks membership and key order. Caller separately replays the
    /// verified release seed and the original lane's freeze and windows.
    pub fn validate_ranking(&self, lane: usize, ranked: &promotion::Roster, keys: &[Hash64]) -> io::Result<()> {
        self.validate_history()?;
        self.check_ranking(lane, ranked, keys)
    }

    fn check_ranking(&self, lane: usize, ranked: &promotion::Roster, keys: &[Hash64]) -> io::Result<()> {
        let scope = self.scope(lane)?;
        if ranked.round != scope.round
            || ranked.ranked.len() > self.rows[lane].len()
            || ranked.windows.len() > scope.terms.max_candidates as usize
        {
            return Err(invalid());
        }
        ranked.commitment(keys).map_err(|_| invalid())?;
        for (seat, key) in ranked.ranked.iter().zip(keys) {
            if super::super::key_id(&self.live_keys(lane, *seat)?) != *key {
                return Err(invalid());
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn validate_frozen(
        &self,
        lane: usize,
        ranked: &promotion::Roster,
        keys: &[Hash64],
        block: Hash64,
        state_root: Hash64,
        stable: Position,
        expected: Hash64,
    ) -> io::Result<()> {
        if ranked.ranked.len() > self.scope(lane)?.terms.max_candidates as usize {
            return Err(invalid());
        }
        let mut canonical = ranked.ranked.clone();
        canonical.sort_unstable_by_key(|seat| seat.operator);
        self.reopen_frozen(lane, &canonical, block, state_root, stable, expected)?;
        self.check_ranking(lane, ranked, keys)
    }
}
