//! Check both durable representations before the first carrier reservation.
use super::*;
use kaspa_rpc_core::RpcTransaction;

#[derive(Default)]
struct PacketLength(u64);

impl Write for PacketLength {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.add(bytes.len() as u64)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PacketLength {
    fn add(&mut self, bytes: u64) -> io::Result<()> {
        self.0 = self.0.checked_add(bytes).ok_or_else(|| invalid("resident publication size overflow"))?;
        Ok(())
    }
}

impl Worker {
    pub(super) fn notice(&self, params: &Params, plan: &Plan, transactions: &[RpcTransaction]) -> serde_json::Value {
        serde_json::json!({
            "version": 2, "genesis": params.genesis.hash, "profile": self.settings.profile,
            "payerPolicy": self.id, "groupId": plan.id, "selectedParent": plan.parent,
            "deadlineExclusive": plan.deadline, "stage": plan.stage, "transactions": transactions
        })
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn publication_room<'a>(
        &self,
        params: &Params,
        plan: &Plan,
        members: impl ExactSizeIterator<Item = (&'a Transaction, u64)>,
    ) -> io::Result<bool> {
        let n = plan.payloads.len();
        if n == 0 || members.len() != n {
            return Err(invalid("resident publication lost a group member"));
        }
        let profile = params.palw_fast_final600.ok_or_else(|| invalid("resident publication lost its profile"))?;
        if n as u64 > profile.max_jobs_per_cycle.saturating_add(3) {
            return Err(invalid("resident publication exceeds its original member bound"));
        }
        let saved = self.saved_members(plan)?;
        let replay = saved.is_some();
        let mut points = std::collections::HashSet::new();
        if !replay && self.groups.len() >= self.settings.maximum_groups as usize {
            return Ok(false);
        }
        // Empty vectors include the exact count prefix (Borsh) and brackets
        // (JSON). Price one transaction at a time, including JSON separators.
        let mut retained = PacketLength(borsh::object_length(&(
            plan.id,
            plan.kind,
            plan.subject,
            plan.lease,
            &plan.payloads,
            Vec::<Transaction>::new(),
        ))? as u64);
        let mut mailbox = PacketLength::default();
        serde_json::to_writer(&mut mailbox, &self.notice(params, plan, &[]))?;
        mailbox.add((n - 1) as u64)?;
        for (index, ((unsigned, signed_size), payload)) in members.zip(&plan.payloads).enumerate() {
            if unsigned.inputs.len() != 1 || !unsigned.inputs[0].signature_script.is_empty() || &unsigned.payload != payload {
                return Err(invalid("resident publication differs from the unsigned carrier"));
            }
            let point = unsigned.inputs[0].previous_outpoint;
            if unsigned.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                || !points.insert(point) || saved.is_some_and(|txs| txs[index].inputs[0].previous_outpoint != point)
            {
                return Err(invalid("SigningStateUncertain: resident carrier changes or repeats a pinned input"));
            }
            self.signed.check_input(point, plan.id)?;
            retained.add(signed_size)?;
            if retained.0 > MAX_RESIDENT_RECORD as u64
                || !replay && self.retained.checked_add(retained.0).is_none_or(|total| total > self.settings.maximum_retained_bytes)
            {
                return Ok(false);
            }
            // Signing fills only the empty script. Its RPC representation
            // is hex, and RpcTransaction omits the cached transaction ID.
            let extra = signed_size
                .checked_sub(borsh::object_length(unsigned)? as u64)
                .and_then(|size| size.checked_mul(2))
                .ok_or_else(|| invalid("resident signature size overflow"))?;
            mailbox.add(extra)?;
            serde_json::to_writer(&mut mailbox, &RpcTransaction::from(unsigned))?;
            if mailbox.0 > MAX_RESIDENT_RECORD as u64 {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
