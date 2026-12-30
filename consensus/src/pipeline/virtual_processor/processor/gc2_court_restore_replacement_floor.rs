//! A checkpoint has no required incoming PALW delta. Its current stock,
//! request position and signed transaction are still observable there.
//! The outgoing acceptance belongs to its child, as for any direct fee.
use super::*;

type Point = (Hash64, u64, u64);

fn check_position(floor: Point, carrier: Point) -> io::Result<bool> {
    if carrier.0 == floor.0 {
        if carrier != floor {
            return Err(invalid("replacement header differs from the retained endpoint"));
        }
        return Ok(true);
    }
    if carrier.2 >= floor.2 || carrier.1 > floor.1 {
        return Err(invalid("replacement parent does not precede the retained endpoint"));
    }
    Ok(false)
}

impl History<'_> {
    pub(super) fn boundary_replacements(
        &mut self,
        tip: &PalwChainStateV2,
        slots: &mut BTreeMap<Key, Candidate>,
        floor: Point,
    ) -> io::Result<()> {
        // The pinned header can also identify its immediate predecessor,
        // never an arbitrary earlier carrier. Do not traverse past the pin.
        if slots.values().any(|slot| (slot.case.deadline()..=slot.hard).contains(&floor.1)) {
            self.boundary_carrier(tip, slots, floor, floor.0)?;
        }
        if slots.values().any(|slot| slot.found.is_none() && slot.case.deadline() <= floor.1) {
            let parent = self.vp.gc2_declared_parent_inner_checked_v1(floor.0)?;
            if parent == floor.0 {
                return Err(invalid("replacement floor is its own parent"));
            }
            self.boundary_carrier(tip, slots, floor, parent)?;
        }
        Ok(())
    }

    fn boundary_carrier(
        &mut self,
        tip: &PalwChainStateV2,
        slots: &mut BTreeMap<Key, Candidate>,
        floor: Point,
        block: Hash64,
    ) -> io::Result<()> {
        if self.materials.has_turn(block) {
            return Ok(());
        }
        let Some(paid) = tip.qf1_material_payment(block) else { return Ok(()) };
        let body = if block == floor.0 {
            self.vp.restored_court_body_v3(tip, block)?
        } else {
            let Some(body) = self.vp.archived_court_body_v3(tip, block)? else { return Ok(()) };
            body
        };
        check_history_header_v1(&body.header, block)?;
        let daa = body.header.daa_score;
        let blue = body.header.blue_score;
        let at_floor = check_position(floor, (block, daa, blue))?;
        let txs = &body.transactions;
        let (source, main, auxiliary) = material_pair(txs)?;
        let claim = source.claim;
        // A native fee can cover an unrelated Claim, an ordinary reply,
        // or a new direct case. Match only this unresolved coordinate.
        let mut matched = None;
        let last_actor = Hash64::from_bytes([u8::MAX; 64]);
        for (&(_, actor), slot) in slots.range((claim, Hash64::default())..=(claim, last_actor)) {
            let prefix = slot.position.supplied_packet(claim, &[]).ok_or_else(|| invalid("invalid pending replacement position"))?;
            if main.payload.starts_with(&prefix) && matched.replace(actor).is_some() {
                return Err(invalid("ambiguous replacement at the retained endpoint"));
            }
        }
        let Some(actor) = matched else { return Ok(()) };
        let entry = slots.get_mut(&(claim, actor)).ok_or_else(|| invalid("missing pinned replacement coordinate"))?;
        if entry.found.is_some()
            || !eligible(entry.case.deadline(), entry.hard, daa, blue, entry.cut, |id| {
                self.vp.headers_store.get_blue_score(id).map_err(reader_store_io_error)
            })?
        {
            return Err(invalid("duplicate or out-of-window pinned replacement"));
        }
        let owner = if self.tip == floor.0 { None } else { Some(self.court_floor_snapshot()?.state_owner()) };
        let pinned: &PalwChainStateV2 = match owner.as_ref() {
            Some(state) => state,
            None => tip,
        };
        pinned.check_gc2_replacement_snapshot_v3(tip, source, actor, block)?;
        // At the deposit itself the physical record is mandatory. Its
        // first child may already have legitimately released the stock.
        let held = at_floor || pinned.qf1_material_required_at_tip(claim)?;
        if pinned.gc2_replacement_case_v3(claim, actor, held)?.is_none() {
            return Err(invalid("pinned replacement still has an empty reservation"));
        }
        direct::check_packet(pinned, claim, &entry.case, entry.position, &main.payload, held)?;
        if entry.retained && owner.is_some() {
            direct::check_packet(tip, claim, &entry.case, entry.position, &main.payload, true)?;
        }
        let main = material::signed_leg(txs, main, paid)?;
        let extra =
            tip.qf1_material_reference_payment(block).map(|payment| material::signed_leg(txs, auxiliary, payment)).transpose()?;
        if at_floor {
            self.selected.court_floor_endpoint(None)?;
            self.materials.remember(block, daa, main, extra)?;
        } else {
            // The declared parent does not prove a debit. Its signed
            // change can constrain a later physical spend or observation.
            if entry.retained {
                return Err(missing_history_v1("live replacement requires the incoming checkpoint debit"));
            }
            for leg in std::iter::once(main).chain(extra) {
                self.materials.archived.remember(leg, block, daa, blue)?;
            }
        }
        entry.found = Some(if at_floor { Located::Selected(block) } else { Located::Archived });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tied_replacement_parent_cannot_borrow_the_pinned_outgoing_debit() {
        let h = Hash64::from_u64_word;
        let floor = (h(3), 10, 21);
        assert!(check_position(floor, floor).unwrap());
        assert!(!check_position(floor, (h(2), 10, 20)).unwrap());
        assert!(!check_position(floor, (h(1), 9, 19)).unwrap());
        for other in [(h(3), 9, 21), (h(3), 10, 20), (h(2), 10, 21), (h(2), 11, 20)] {
            assert!(check_position(floor, other).is_err());
        }
    }
}
