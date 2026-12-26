//! Offline inspection of an authenticated, pre-migration selected state.
//! These inputs are never read by block validation or installed as APPROVED.
use super::*;

/// A replay must account for all old issued sources, including those at or
/// before the left endpoint. Its independent counters are checked, not inferred
/// from the (possibly incomplete) set of awards retained in the final state.
#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MigrationReplay {
    pub network: Hash64,
    pub parent: Hash64,
    pub parent_root: Hash64,
    pub profile: Profile,
    pub opening: Opening,
    pub sources: Vec<PriorSource>,
}

impl MigrationReplay {
    /// Compare before pruning old timestamps out of the candidate manifest.
    /// Input provenance and independence are established by the operator.
    pub fn compare_replay(&mut self, mut other: Self) -> Checked<()> {
        self.sources.sort_unstable_by_key(|r| r.source.id);
        other.sources.sort_unstable_by_key(|r| r.source.id);
        if *self != other {
            return Err(DeltaMismatch("MDC selected replays disagree"));
        }
        Ok(())
    }
}

#[derive(serde::Serialize)]
pub struct LegacyAward {
    pub claim: Hash64,
    pub block: Hash64,
    pub id: Hash64,
    pub work: Hash64,
    pub ticket: Hash64,
    pub recipient: Option<Hash64>,
    pub issued_sompi: u64,
    pub moe2: bool,
}

impl PalwChainStateV2 {
    /// Inventory only. An MOE2 settlement retains its worker amount but
    /// not the miner's payee key, so its recipient must come from replay.
    pub fn mdc24_legacy_awards(&self) -> Checked<Vec<LegacyAward>> {
        let r = route(self)?;
        check_pre_cut(r)?;
        let mut awards = Vec::new();
        for (key, raw) in rows(r, b"MOE3r") {
            let claim = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
            let receipt: AwardReceipt = borsh::from_slice(raw).map_err(|_| BAD)?;
            let src = source(&receipt)?;
            let issued_sompi = crate::palw_state_v2::moe3_award::minimal_review::issued(r, claim, &receipt).map_err(DeltaMismatch)?;
            awards.push(LegacyAward {
                claim,
                block: receipt.block,
                id: src.id,
                work: src.work,
                ticket: src.ticket,
                recipient: Some(src.recipient),
                issued_sompi,
                moe2: false,
            });
        }
        for (&work, &claim) in &self.private_moe2_work_uses {
            let receipt = self.private_moe2_exec_settlement(&claim).ok_or(BAD)?;
            awards.push(LegacyAward {
                claim,
                block: receipt.position.point.block,
                id: claim,
                work,
                ticket: receipt.reservation,
                recipient: None,
                issued_sompi: receipt.total_reward().ok_or(BAD)?,
                moe2: true,
            });
        }
        if self.private_moe2_work_uses.len() != self.private_moe2_exec_settlements.len() {
            return Err(DeltaMismatch("MDC historical MOE2 award missing Work identity"));
        }
        awards.sort_unstable_by_key(|a| a.id);
        if awards.windows(2).any(|p| p[0].id == p[1].id) {
            return Err(BAD);
        }
        Ok(awards)
    }

    /// Reproduce the proposed v2 digest for comparison with a second replay.
    /// An equal digest does not authorize this opening. Source rows must come
    /// from the selected replay, including non-award issuance and unpaid debt.
    pub fn mdc24_migration_digest(&self, input: MigrationReplay) -> Checked<Hash64> {
        let MigrationReplay { network, parent, parent_root, profile, opening, mut sources } = input;
        let point = self.last_point().ok_or(BAD)?;
        let r = route(self)?;
        check_pre_cut(r)?;
        let parent_clock = self.selected_rate_clock_ms().map_err(|_| BAD)?;
        if r.header.policy.network_domain != network.as_bytes()
            || point.block != parent
            || point.daa_score >= profile.activation_daa
            || self.state_root() != parent_root
            || parent_clock.is_some_and(|ms| ms > opening.cut_ms)
        {
            return Err(DeltaMismatch("MDC replay differs from selected parent or clock"));
        }
        // Canonical export order is local to this producer. Do not reorder
        // already approved manifests in the consensus digest reader.
        sources.sort_unstable_by_key(|r| r.source.id);
        let mut retired = Vec::new();
        let mut rows = Vec::new();
        for row in sources {
            if let PriorStatus::Issued { at_ms } = row.status {
                // Retired identities lose both timestamps in the manifest.
                // Check the selected upper bound before discarding them.
                if row.reserved_ms > at_ms || at_ms > parent_clock.unwrap_or(opening.cut_ms) {
                    return Err(BAD);
                }
                if opening.cut_ms - at_ms >= WINDOW {
                    retired.push((row.source, row.amount));
                    continue;
                }
            }
            rows.push(row);
        }
        let m = Manifest { network, parent, parent_root, profile, opening, rows: &rows, retired: &retired };
        let digest = m.digest()?;
        Book::authenticate(m, digest)?.check_native_parent(self)?;
        Ok(digest)
    }
}
