//! Reopen only the original physical group. No signing or deadline renewal.
use super::*;
use crate::palw_tb1_holder::fee_scope::{Append, Attachments, Group, Image};

fn damaged() -> io::Error {
    invalid("SigningStateUncertain: incomplete ordinary payer recovery image")
}

impl Policy {
    pub(super) fn resume_append(&mut self, root: &Path) -> io::Result<Option<Append>> {
        let id = self.id;
        let prefix = self.reservations.len();
        let limit = self.terms.maximum_actions as usize;
        Image::resume(
            root,
            self.terms.genesis,
            self.id,
            |image| {
                let index = usize::try_from(image.index).map_err(|_| damaged())?;
                let (records, _) = group::restore(id, index, &image.bytes)?;
                if index > prefix || records.is_empty() || index.checked_add(records.len()).is_none_or(|n| n > limit) {
                    return Err(damaged());
                }
                Ok(Group {
                    index,
                    record: digest(&image.bytes),
                    inputs: records.iter().flat_map(|r| r.sources.iter().map(move |&p| (p, r.action, r.binding))).collect(),
                })
            },
            |image| {
                let index = image.index as usize;
                let (records, _) = group::restore(id, index, &image.bytes)?;
                self.journal.check_slot(root, self.id, index, &image.bytes, records.len())?;
                let Attachments::Ordinary { child, income } = &image.attachments else { return Err(damaged()) };
                match (&self.continuation, child) {
                    (Some(grant), Some(bytes)) if records.len() == 1 => {
                        grant.check_child(index, &records[0], bytes)?;
                    }
                    (None, None) => (),
                    _ => return Err(damaged()),
                }
                self.validate_income_image(root, &records, income)?;
                let end = index + records.len();
                if index == self.reservations.len() {
                    self.restore_group(index, &image.bytes, true)?;
                } else if end != self.reservations.len() || records.iter().any(|r| self.reservations.get(&r.action) != Some(r)) {
                    return Err(damaged());
                }
                if let Some(child) = child {
                    super::super::super::retain_once(root, &format!("tb1-child-{}", records[0].action), child)?;
                }
                for (i, raw) in income {
                    super::super::super::retain_once(root, &format!("autonomous-income-{}-{i}", id), raw)?;
                }
                super::super::super::retain_once(root, &format!("autonomous-reservation-{}-{index}", id), &image.bytes)?;
                journal::Journal::seal(root, id, index, &image.bytes)
            },
        )
    }
}

// An old pin or pending append cannot silently disappear with a missing policy.
pub(in crate::palw_tb1_holder) fn check_inventory(root: &Path, ordinary: Option<&Policy>, minimal: Option<Hash64>) -> io::Result<()> {
    let ids = [ordinary.map(|p| p.id), minimal];
    for entry in std::fs::read_dir(root)? {
        let name = entry?.file_name();
        if let Some(suffix) = name.as_encoded_bytes().strip_prefix(b"resident-source-held-v1-") {
            let policy = ordinary.filter(|p| p.has_continuation()).ok_or_else(damaged)?;
            let prefix = format!("{}-", policy.id);
            let slot = suffix.strip_prefix(prefix.as_bytes()).ok_or_else(damaged)?;
            let index = std::str::from_utf8(slot).ok().and_then(|s| s.parse::<usize>().ok()).ok_or_else(damaged)?;
            if slot != index.to_string().as_bytes() || index > policy.reservations.len() || index >= policy.terms.maximum_actions as usize {
                return Err(damaged());
            }
        }
        for prefix in ["resident-shared-inputs-v1-", "resident-prepared-v1-"] {
            if let Some(id) = name.as_encoded_bytes().strip_prefix(prefix.as_bytes())
                && !ids.iter().flatten().any(|v| id == v.to_string().as_bytes())
            {
                return Err(damaged());
            }
        }
    }
    Ok(())
}

impl Policy {
    // Keep the old KEY lease until the entire reload succeeds.
    pub(in crate::palw_tb1_holder) fn reload_if_pending(&mut self, root: &Path) -> io::Result<()> {
        let index = self.reservations.len();
        let interrupted_source = self.has_continuation()
            && root.join(format!("resident-source-held-v1-{}-{index}", self.id)).try_exists()?
            && !root.join(format!("tb1-source-v1-{}-{index}", self.id)).try_exists()?;
        if !interrupted_source
            && !root.join(format!("resident-prepared-v1-{}", self.id)).try_exists()?
            && !root.join(format!("autonomous-reservation-{}-{}", self.id, self.reservations.len())).try_exists()?
        {
            return Ok(());
        }
        let key = {
            let _lock = self.journal.acquire(root)?;
            let raw = bounded_packet(&root.join(journal::POLICY), MAX_POLICY_BYTES)?.ok_or_else(damaged)?;
            let signed: SignedPolicy = serde_json::from_slice(&raw)?;
            ml_dsa_87::MLDSA87VerificationKey::new(decode_hex::<2592>(&signed.verification_key_hex)?)
        };
        let mut next = Self::load(root, self.terms.genesis, self.terms.fee_plan, &key, true, Some(self))?.ok_or_else(damaged)?;
        let scope = self.journal.live_inputs.as_mut().ok_or_else(damaged)?;
        scope.extend(next.reserved_sources.keys().copied())?;
        next.journal.live_inputs = self.journal.live_inputs.take();
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_scoped_duty_cannot_inherit_another_frame_binding() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let mut row = super::super::tests::record(1);
        row.source_class = SourceClass::NativeTb1Reservation;
        let frame = Hash64::from_u64_word(19);
        let path = root.join(format!("resident-consistency-v1-{}", row.action));
        let pair = borsh::to_vec(&(row.action, row.binding, frame))?;
        std::fs::write(&path, &pair)?;
        assert_eq!(signed_binding(root, &row)?, frame);
        row.binding = Hash64::from_u64_word(31);
        assert!(signed_binding(root, &row).is_err());
        std::fs::write(&path, &pair[..128])?;
        assert!(signed_binding(root, &row).is_err());
        Ok(())
    }

    #[test]
    fn retired_policy_cannot_hide_an_unacknowledged_payment() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let id = Hash64::from_u64_word(11);
        std::fs::write(root.path().join(format!("resident-prepared-v1-{id}")), b"x")?;
        assert!(check_inventory(root.path(), None, None).is_err());
        check_inventory(root.path(), None, Some(id))?;
        std::fs::write(root.path().join("resident-shared-inputs-v1-truncated"), b"x")?;
        assert!(check_inventory(root.path(), None, Some(id)).is_err());
        Ok(())
    }
}

// For a consistency payment the signed authority books the future duty
// first. Only pay_consistency can bind its later exact authorized frame.
pub(super) fn signed_binding(root: &Path, row: &Reservation) -> io::Result<Hash64> {
    if row.source_class != SourceClass::NativeTb1Reservation {
        return Ok(row.binding);
    }
    let action = row.action;
    if let Some(pair) = bounded_packet(&root.join(format!("resident-consistency-v1-{action}")), 192)? {
        let (id, scope, signed): (Hash64, Hash64, Hash64) = borsh::from_slice(&pair)?;
        if (id, scope) != (action, row.binding) || signed == Hash64::default() {
            return Err(damaged());
        }
        return Ok(signed);
    }
    let Some(raw) = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)? else { return Ok(row.binding) };
    let binding = Hash64::from_bytes(raw.try_into().map_err(|_| damaged())?);
    if binding == row.binding {
        return Ok(binding);
    }
    // Older consistency journals stored only the frame binding and a
    // separate projection. Never infer a new signature from this path.
    let [point] = row.sources.as_slice() else { return Err(damaged()) };
    if bounded_packet(&root.join(format!("funded-action-{action}.guard")), 512)?.is_some() {
        return Err(damaged());
    }
    let tx = super::super::action_journal::read_original(root, action, binding)?.ok_or_else(damaged)?;
    let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::fees::consistency::PACKET_BYTES;
    if tx.payload.len() != PACKET_BYTES
        || tx.inputs.len() != 1
        || tx.inputs[0].previous_outpoint != *point
        || tx.outputs.len() != 1
        || tx.outputs[0].value.checked_add(row.fee_sompi) != Some(row.input_sompi)
        || bounded_packet(&root.join(&lock), 64)?.as_deref() != Some(digest(&tx.payload).as_byte_slice())
        || bounded_packet(&root.join(format!("{lock}.borsh")), 16 << 20)? != Some(borsh::to_vec(&tx)?)
    {
        return Err(damaged());
    }
    Ok(binding)
}
