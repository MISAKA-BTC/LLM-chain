//! New market writes are single-use. Restore checks only per-market keys.
//! Reapproval may change the live authority, never the original market block.
use super::*;
use crate::palw_state_v2::moe3_migration::{ACTIVE, HISTORICAL, PENDING};
use std::io::{self, Error, ErrorKind};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "market differs from selected model, approval or original opening")
}

impl PalwChainStateV2 {
    pub(super) fn require_unopened_market(&self, model: Hash64) -> Result<(), PalwStateV2Error> {
        let refused = PalwStateV2Error::TirRegistrationRefused("model already has a market or retained opening history");
        let Some(route) = &self.kernel_route else { return Ok(()) };
        // Test raw presence: an undecodable row is not an empty market.
        for prefix in [b"n".as_slice(), b"v", b"z", ACTIVE, PENDING, HISTORICAL, OPENING_PREFIX, retired_index::MODEL, REGISTRANT_ID, HF_FEE] {
            if route.aux.contains_key(&(TABLE, [prefix, model.as_byte_slice()].concat())) {
                return Err(refused);
            }
        }
        Ok(())
    }

    pub(super) fn check_autonomous_market_origins(&self, active: bool) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let head = route.aux.get(&(TABLE, OPENING_HEAD.to_vec())).map(|raw| borsh::from_slice::<(Hash64, u64)>(raw)).transpose()?;
        // note_opening allocates one consecutive rank per distinct selected
        // block. A checkpoint must preserve *all* ties, not just the tip.
        // Bound work by retained rows, never by the supplied head rank.
        let mut by_block = std::collections::BTreeMap::new();
        let contains = |prefix: &[u8], model: Hash64| route.aux.contains_key(&(TABLE, [prefix, model.as_byte_slice()].concat()));
        // Scan in both directions. A lost YES cannot turn its market into
        // Genesis, nor may disappearance of a market authorize reinitialization.
        for prefix in [b"n".as_slice(), b"v", ACTIVE, OPENING_PREFIX, PENDING, retired_index::MODEL] {
            for ((t, k), _) in route.aux.range((TABLE, prefix.to_vec())..) {
                if *t != TABLE || !k.starts_with(prefix) {
                    break;
                }
                let model = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
                if !active {
                    return Err(invalid());
                }
                let pending = contains(PENDING, model);
                let live = contains(b"n", model);
                let retired = contains(retired_index::MODEL, model);
                if live && retired {
                    return Err(invalid());
                }
                if prefix == PENDING || prefix == b"v" {
                    let class = self.class(&model).ok_or_else(invalid)?;
                    if self.has_registration_origin(model) != contains(b"v", model)
                        || !self.genesis_migration_matches(model, class.artifact_root, !pending)
                        || pending == (live || retired)
                    {
                        return Err(invalid());
                    }
                    continue;
                }
                if prefix != ACTIVE {
                    if !contains(ACTIVE, model) {
                        return Err(invalid());
                    }
                    continue;
                }
                let class = self.class(&model).ok_or_else(invalid)?;
                let registered = self.has_registration_origin(model);
                // BMR1 removes the live pool. Its original opening survives in
                // the selected branch and cannot be treated as a new market.
                let market = if retired {
                    let record = self.bmr1_retirement(model).ok_or_else(invalid)?;
                    if record.ballot.artifact != class.artifact_root {
                        return Err(invalid());
                    }
                    self.frozen_market(model, self.last_point().ok_or_else(invalid)?.daa_score).ok_or_else(invalid)?
                } else {
                    self.moe3_market(model).ok_or_else(invalid)?
                };
                let position = self.first_lead_market_position(model).ok_or_else(invalid)?;
                let opened: Hash64 = self.admission_index(ACTIVE, model).ok_or_else(invalid)?;
                let (block, last) = head.ok_or_else(invalid)?;
                if pending
                    || opened == Hash64::default()
                    || !crate::palw_state_v2::moe3_order::batch::venue::matches_opening(route, model, opened)
                    || position > last
                    || (position == last) != (opened == block)
                    || contains(b"z", model) == registered
                    || contains(b"v", model) != registered
                    || self.model_market(&model).is_some()
                    || market.effective_reserve().is_err()
                {
                    return Err(invalid());
                }
                if !contains(HISTORICAL, model) {
                    let initial = MarketAmounts::at_registration();
                    if (market.issued, market.virtual_cash, market.seed_floor)
                        != (initial.issued, initial.virtual_cash, initial.seed_floor)
                    {
                        return Err(invalid());
                    }
                }
                if by_block.insert(opened, position).is_some_and(|previous| previous != position) {
                    return Err(invalid());
                }
            }
        }
        if let Some((_, last)) = head {
            let mut ranks: Vec<_> = by_block.into_values().collect();
            ranks.sort_unstable();
            if ranks.into_iter().ne(0..=last) {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    fn h(x: u64) -> Hash64 {
        Hash64::from_u64_word(x)
    }

    fn genesis_market() -> PalwChainStateV2 {
        let mut state = PalwChainStateV2::genesis();
        let model = h(21);
        let artifact = h(22);
        state.classes.insert(
            model,
            PalwClassStateV2 {
                artifact_root: artifact,
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let market = MarketAmounts::at_registration();
        assert_eq!(market.inventory, 50_000_000_000_000);
        for (prefix, value) in [
            (b"n".as_slice(), borsh::to_vec(&market).unwrap()),
            (b"z", borsh::to_vec(&artifact).unwrap()),
            (OPENING_PREFIX, borsh::to_vec(&0u64).unwrap()),
            (ACTIVE, borsh::to_vec(&h(7)).unwrap()),
        ] {
            route.aux.insert((TABLE, [prefix, model.as_byte_slice()].concat()), value);
        }
        route.aux.insert((TABLE, OPENING_HEAD.to_vec()), borsh::to_vec(&(h(7), 0u64)).unwrap());
        state.kernel_route = Some(route);
        state
    }

    #[test]
    fn genesis_cannot_reinstall_an_existing_or_damaged_market() {
        let model = h(21);
        let manifest = [(model, h(22))];
        let state = genesis_market();
        state.check_genesis_market_history(&manifest, true).unwrap();
        assert!(state.check_admission_genesis_market(model, h(22), false).is_err());
        for prefix in [b"n".as_slice(), b"z", ACTIVE, OPENING_PREFIX] {
            let mut lost = state.clone();
            let k = (TABLE, [prefix, model.as_byte_slice()].concat());
            lost.kernel_route.as_mut().unwrap().aux.remove(&k).unwrap();
            assert!(lost.check_genesis_market_history(&manifest, true).is_err());
            assert!(lost.require_unopened_market(model).is_err());
            lost.kernel_route.as_mut().unwrap().aux.insert(k, vec![0xff]);
            assert!(lost.check_genesis_market_history(&manifest, true).is_err());
            assert!(lost.require_unopened_market(model).is_err());
        }
    }

    #[test]
    fn reopening_requires_consecutive_distinct_blocks_and_preserves_coincident_ranks() {
        let mut state = genesis_market();
        let mut manifest = vec![(h(21), h(22))];
        // Earlier same-block listings survive even after the head advances.
        for (id, block, position) in [(23, 7, 0u64), (25, 8, 1), (27, 9, 2)] {
            let (model, artifact) = (h(id), h(id + 1));
            manifest.push((model, artifact));
            let mut class = state.class(&h(21)).unwrap().clone();
            class.artifact_root = artifact;
            state.classes.insert(model, class);
            let db = &mut state.kernel_route.as_mut().unwrap().aux;
            for (prefix, value) in [
                (b"n".as_slice(), borsh::to_vec(&MarketAmounts::at_registration()).unwrap()),
                (b"z", borsh::to_vec(&artifact).unwrap()),
                (ACTIVE, borsh::to_vec(&h(block)).unwrap()),
                (OPENING_PREFIX, borsh::to_vec(&position).unwrap()),
            ] {
                db.insert((TABLE, [prefix, model.as_byte_slice()].concat()), value);
            }
            db.insert((TABLE, OPENING_HEAD.to_vec()), borsh::to_vec(&(h(block), position)).unwrap());
        }
        state.check_genesis_market_history(&manifest, true).unwrap();
        for (id, rank) in [(23, 1u64), (25, 0), (27, 3), (27, u64::MAX)] {
            let mut damaged = state.clone();
            let db = &mut damaged.kernel_route.as_mut().unwrap().aux;
            db.insert((TABLE, [OPENING_PREFIX, h(id).as_byte_slice()].concat()), borsh::to_vec(&rank).unwrap());
            if id == 27 {
                db.insert((TABLE, OPENING_HEAD.to_vec()), borsh::to_vec(&(h(9), rank)).unwrap());
            }
            assert!(damaged.check_genesis_market_history(&manifest, true).is_err());
        }
        state.check_genesis_market_history(&manifest, true).unwrap();
    }

    #[test]
    fn retired_genesis_keeps_its_opening_but_cannot_restore_a_live_pool() {
        use crate::palw_bmr1::{ReceiptScope, RetirementLotScope};

        let mut state = genesis_market();
        let model = h(21);
        let artifact = h(22);
        let manifest = [(model, artifact)];
        let market = state.moe3_market(model).unwrap();
        let record = retirement::Record {
            ballot: retirement::Ballot {
                genesis: h(1),
                parent: h(2),
                state_root: h(5),
                case_id: h(6),
                opening: h(7),
                model,
                artifact,
                sequence: 1,
                deadline: 15,
                market,
                lots: RetirementLotScope { digest: h(8), count: 0, registrant_sompi: 0, mining_sompi: 0 },
                receipts: ReceiptScope { digest: h(9), claims: 0, remaining_quanta: 0, unissued_budget_sompi: 0 },
            },
            quorum: [1; 64],
            block: h(10),
            daa: 14,
        };
        state.last_point = Some(PalwBlockContextV2 { block: h(10), daa_score: 14, blue_score: 14, subsidy: 0 });
        let db = &mut state.kernel_route.as_mut().unwrap().aux;
        let k = (TABLE, key(b'n', model.as_byte_slice()));
        let pool = db.remove(&k).unwrap();
        db.insert((TABLE, retirement_key(retired_index::MODEL, model)), borsh::to_vec(&record).unwrap());
        db.insert((TABLE, retirement_key(retired_index::ARTIFACT, artifact)), borsh::to_vec(&model).unwrap());
        state.check_genesis_market_history(&manifest, true).unwrap();
        assert!(state.require_unopened_market(model).is_err());
        let mut detached = state.clone();
        let db = &mut detached.kernel_route.as_mut().unwrap().aux;
        db.remove(&(TABLE, OPENING_HEAD.to_vec()));
        for prefix in [b"z".as_slice(), ACTIVE, OPENING_PREFIX] {
            db.remove(&(TABLE, [prefix, model.as_byte_slice()].concat()));
        }
        assert!(detached.check_autonomous_market_origins(true).is_err());
        state.last_point.as_mut().unwrap().daa_score = 13;
        assert!(state.check_genesis_market_history(&manifest, true).is_err());
        state.last_point.as_mut().unwrap().daa_score = 14;
        state.kernel_route.as_mut().unwrap().aux.insert(k, pool);
        assert!(state.check_genesis_market_history(&manifest, true).is_err());
    }

    #[test]
    fn additional_market_reopens_against_its_original_artifact_and_selected_yes() {
        let mut state = genesis_market();
        let model = h(21);
        let class = state.classes.get_mut(&model).unwrap();
        class.registrant_bond = Some(PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(30), 0)));
        class.registered_daa = 5;
        let proposal = AdmissionProposal {
            proposal_id: h(20),
            model,
            artifact_root: h(22),
            registration_ref: h(23),
            readout: crate::palw_qf1::ReadoutMetadata { manifest: h(24), final_norm: 1, scales: [h(25); crate::palw_qf1::ROLES] },
            descriptor: h(26),
            kernel_contract: h(27),
            measurement_ref: None,
            policy: h(28),
            policy_version: 1,
            generation: 1,
            deadline_exclusive: 20,
        };
        let vote = AdmissionDecision { anchor: h(4), proposal, yes: true, marker: [31; 64] };
        let db = &mut state.kernel_route.as_mut().unwrap().aux;
        db.remove(&(TABLE, key(b'z', model.as_byte_slice()))).unwrap();
        let rows = [
            (key(b'v', model.as_byte_slice()), borsh::to_vec(&h(6)).unwrap()),
            (key(b'k', h(6).as_byte_slice()), borsh::to_vec(&vote).unwrap()),
            (key(b'l', proposal.proposal_id.as_byte_slice()), borsh::to_vec(&vote.anchor).unwrap()),
            (retirement_key(FIRST_DECISION, vote.anchor), borsh::to_vec(&h(6)).unwrap()),
            (retirement_key(LIVE_HEAD, model), borsh::to_vec(&Some(h(6))).unwrap()),
        ];
        for (k, v) in &rows {
            db.insert((TABLE, k.clone()), v.clone());
        }
        state.check_genesis_market_history(&[], true).unwrap();
        assert!(state.require_unopened_market(model).is_err());
        let mut identity = state.clone();
        identity.classes.get_mut(&model).unwrap().registrant_bond = None;
        let id_row = (TABLE, retirement_key(REGISTRANT_ID, model));
        let signer = vec![17u8; 2592];
        let source = mad2_admission::identity::Source {
            uri: "https://huggingface.co/owner/model".into(), revision: "a".repeat(40),
        };
        let terms = mad2_admission::identity::commitment(&proposal, &source);
        let original = (h(6), proposal.registration_ref, signer.clone(), source.clone(), terms);
        identity.kernel_route.as_mut().unwrap().aux.insert(id_row.clone(), borsh::to_vec(&original).unwrap());
        assert!(identity.hf_proposal_origin(model).is_none());
        let fee_row = (TABLE, retirement_key(HF_FEE, model));
        identity.kernel_route.as_mut().unwrap().aux.insert(fee_row.clone(), borsh::to_vec(&None::<Grant>).unwrap());
        assert_eq!(identity.hf_proposal_origin(model), Some((signer.clone(), source.clone())));
        assert_eq!(identity.hf_market_fee(model), Some(None));
        let mut rewarded = identity.clone();
        let grant = Grant { recipient: h(44), evidence: h(45) };
        rewarded.kernel_route.as_mut().unwrap().aux.insert(fee_row, borsh::to_vec(&Some(grant)).unwrap());
        assert!(rewarded.hf_market_fee(model).is_none());
        let mut signed = original.clone();
        signed.4 = grant.bind(terms);
        rewarded.kernel_route.as_mut().unwrap().aux.insert(id_row.clone(), borsh::to_vec(&signed).unwrap());
        assert_eq!(rewarded.hf_market_fee(model), Some(Some(grant)));
        rewarded.check_genesis_market_history(&[], true).unwrap();
        assert_eq!(identity.model_registration_key(model), Some(signer.clone()));
        identity.check_genesis_market_history(&[], true).unwrap();
        assert!(!identity.genesis_market_matches(model, proposal.artifact_root));
        let mut changed = original.clone();
        changed.3.revision = "b".repeat(40);
        identity.kernel_route.as_mut().unwrap().aux.insert(id_row.clone(), borsh::to_vec(&changed).unwrap());
        assert!(identity.check_genesis_market_history(&[], true).is_err());
        identity.kernel_route.as_mut().unwrap().aux.insert(id_row,
            borsh::to_vec(&(h(6), h(99), signer, source, terms)).unwrap());
        assert!(identity.model_registration_key(model).is_none());
        assert!(identity.check_genesis_market_history(&[], true).is_err());
        for (k, _) in rows {
            let mut missing = state.clone();
            missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, k)).unwrap();
            assert!(missing.check_genesis_market_history(&[], true).is_err());
        }
        state.classes.get_mut(&model).unwrap().artifact_root = h(99);
        assert!(state.check_genesis_market_history(&[], true).is_err());
        assert!(state.moe3_creator(model, 8, Some(1)).is_none());
    }
}
