//! Bounded, restartable discovery of independent Panel replay assignments.
//! All rows are hints. Verifiers reopen the exact paid CERT and original.
use super::{invalid, pending, record};
use crate::{
    Hash64,
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_state_v2::{PalwChainStateV2, qf1_terminal_court::TABLE},
};
use std::{
    io,
    ops::Bound::{Excluded, Included, Unbounded},
};

impl PalwChainStateV2 {
    /// Only the ordinary wallet consults this local publication decision. A
    /// peer's equivalent signer subset still enters native evidence selection.
    pub fn gc2_c1_carrier_needed_v2(
        &self,
        tip: Hash64,
        frame: &crate::palw_gc2::certificate::CertificateEnvelope<'_>,
    ) -> io::Result<bool> {
        if self.last_point().is_none_or(|point| point.block != tip) {
            return Err(pending("C1 wallet selected state changed"));
        }
        let source = self.gc2_original_source(frame.original())?.ok_or_else(|| pending("C1 wallet Original unavailable"))?;
        if source.work.protocol_profile != frame.profile() {
            return Err(invalid("C1 wallet differs from the original profile"));
        }
        let Some(receipt) = self.gc2_selected_certification_receipt(source.subject.work_key)? else { return Ok(true) };
        let id =
            source.subject.certificate_id(frame.frozen_selection()).map_err(|_| invalid("invalid C1 wallet certificate scope"))?;
        if receipt.original != frame.original()
            || receipt.selection != frame.frozen_selection()
            || receipt.certificate != id
            || receipt.attempt != source.subject.attempt
            || receipt.execution_anchor != source.work.execution_anchor
        {
            return Err(invalid("C1 wallet WorkKey already belongs to a different selected receipt"));
        }
        Ok(false)
    }

    pub fn gc2_certified_panel_slots_after_v2(
        &self,
        tip: Hash64,
        after: Option<Hash64>,
        limit: u8,
    ) -> io::Result<(Vec<Hash64>, Option<Hash64>)> {
        if !(1..=16).contains(&limit) {
            return Err(invalid("invalid GC2 Panel discovery page"));
        }
        let point =
            self.last_point().filter(|p| p.block == tip).ok_or_else(|| pending("GC2 Panel discovery lost its selected state"))?;
        let Some(route) = self.kernel_route.as_ref() else {
            return Ok((vec![], None));
        };
        let _lease = reserve_native_pending_requests_v1(u64::from(limit) * 8192).map_err(pending)?;
        let prefix = record::MILESTONE_PREFIX;
        let start = match after {
            None => Included((TABLE, prefix.to_vec())),
            Some(slot) => Excluded((TABLE, [prefix, slot.as_byte_slice(), &[255]].concat())),
        };
        let mut slots = Vec::new();
        let mut last = None;
        let mut count = 0;
        for ((table, key), _) in route.aux.range((start, Unbounded)) {
            if *table != TABLE || !key.starts_with(prefix) {
                break;
            }
            let rest = &key[prefix.len()..];
            if rest.len() != 65 || !(record::PREPARATION..=record::CERTIFICATE).contains(&rest[64]) {
                return Err(invalid("invalid GC2 Panel discovery milestone"));
            }
            let slot = Hash64::from_bytes(rest[..64].try_into().unwrap());
            if last != Some(slot) {
                if count == limit {
                    return Ok((slots, last));
                }
                count += 1;
                last = Some(slot);
            }
            if rest[64] != record::CERTIFICATE {
                continue;
            }
            let cert = record::milestone(self, slot, record::CERTIFICATE)?
                .ok_or_else(|| invalid("GC2 Panel discovery lost its certificate"))?;
            if !record::check_paid(self, &cert)? {
                continue;
            }
            let Some(source) = self.gc2_original_source(cert.claim)? else { return Err(invalid("GC2 paid CERT lost its original")) };
            if source.work.registration_slot_key != slot {
                return Err(invalid("GC2 paid CERT changes original slot"));
            }
            if point.daa_score < source.deadline {
                slots.push(slot);
            }
        }
        Ok((slots, None))
    }
}
