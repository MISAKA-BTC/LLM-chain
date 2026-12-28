//! A finite, pre-election KEY estimate. No selection, payer mutation,
//! signature, relay publication, or continuation is allowed here.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::{mldsa87_key_id, p2pkh_mldsa87_payload},
    palw_tb1::{common_keys, common_role::funded},
};

fn source(first: u16, last: u16, generation: u16, points: &[TransactionOutpoint]) -> io::Result<TransactionOutpoint> {
    if first == 0 || !(first..=last).contains(&generation) || points.len() != usize::from(last - first) + 1 {
        return Err(invalid("standby generation outside finite enrollment"));
    }
    Ok(points[usize::from(generation - first)])
}

// A dedicated standby input is never interchangeable with a mature income
// output or a different generation's protected coin.
pub(super) fn key_template(scheduled: bool) -> Vec<u8> {
    let (tag, width) = if scheduled {
        (common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN)
    } else {
        (common_keys::TAG, common_keys::PAYLOAD_LEN)
    };
    let mut key = vec![0; width];
    key[..tag.len()].copy_from_slice(tag);
    key
}

impl Exchange {
    pub(super) fn finite_key_quote(
        &self,
        worker: &duty_keys::Worker,
        fees: &Fees,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        import: u64,
        epoch: &CommonVssEpoch,
        daa: u64,
        unavailable: &impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<(u64, bool)> {
        self.settings.check_enrollment_routes(worker.endpoint_id())?;
        let policy = fees.policy.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        if policy.has_continuation() || !policy.admission_window().contains(&daa) {
            return Err(invalid("finite standby payer is not active"));
        }
        policy.check_configured(&config.params)?;
        let Some((plan, registered)) = worker.standby_enrollment(native, tip, import)? else {
            return Err(invalid("no open or active selected enrollment for this finite candidate"));
        };
        let grant = &plan.grant;
        let payer = &fees.payer.verification_key;
        if plan.predecessor != epoch.assignment
            || plan.candidate.1 != daa
            || grant.fee_policy != policy.sponsor_id()
            || grant.payer != mldsa87_key_id(payer.as_slice())
            || unavailable(grant.bond.0)
        {
            return Err(invalid("finite candidate, collateral, or payer changed"));
        }
        if config.params.palw_tb1_generation.is_some_and(|r| r.edge_commitments.is_some())
            && super::super::super::edge_review::live(native, tip, import, epoch)?
                .is_none_or(|projection| projection.receipt().selected.rules_id != grant.rules)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // The generation is relative to the certified original assignment.
        // A host's current epoch number is not a fee-root index.
        let action = policy.enrollment_key_payment(grant.id()?, worker.id(), plan.generation)?;
        let point = source(grant.first_successor, grant.last_successor, plan.generation, &grant.key_inputs)?;
        if policy.has_reservation(action)
            || fees.named_inputs.contains(&point)
            || native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
        {
            return Err(invalid("finite standby input is committed or protected"));
        }
        let entry = job_preflight::selected_coin(native, point)?.ok_or(io::ErrorKind::WouldBlock)?;
        check_role_source(native, point, &entry, unavailable)?;
        if p2pkh_mldsa87_payload(&entry.script_public_key) != Some(grant.payer)
            || (entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    daa,
                    config.params.coinbase_spend_maturity(),
                    None,
                ))
        {
            return Err(invalid("standby fee coin is immature or belongs to another payer"));
        }
        let packet = key_template(plan.scheduled);
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(config, payer, point, &entry, packet, fees.cap)
            .map_err(io::Error::other)?;
        funded::check_payment(&config.params, daa, prepared.unsigned_transaction(), &entry, false)?;
        let quote = autonomy_policy::reservation(
            action,
            &[],
            &[(point, entry.clone())],
            autonomy_policy::SourceClass::SpendableNative,
            &prepared,
            tip,
            import,
            daa,
        )?;
        // Covers pending Job and KEY holds exactly once. Do not pin a source,
        // acquire a journal lease or create the actual winner reservation.
        policy.check_unsigned_cost(&quote)?;
        if grant.relay_key_fee_cap_sompi.is_some_and(|limit| quote.fee_sompi > limit) {
            return Err(invalid("standby quote exceeds relay limit"));
        }
        check_role_source(native, point, &entry, unavailable)?;
        plan.live(worker, native)?;
        Ok((quote.fee_sompi, registered))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standby_input_uses_exact_relative_generation_and_never_wraps() {
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(15), n);
        let pool = [point(7), point(8), point(9)];
        assert_eq!(source(4, 6, 4, &pool).unwrap(), point(7));
        assert_eq!(source(4, 6, 6, &pool).unwrap(), point(9));
        for n in [0, 1, 3, 7, u16::MAX] {
            assert!(source(4, 6, n, &pool).is_err());
        }
        assert!(source(5, 4, 5, &pool).is_err());
        assert!(source(4, 6, 4, &pool[..2]).is_err());
    }

    #[test]
    fn finite_standby_uses_the_original_key_envelope() {
        for (scheduled, tag, width) in
            [(false, common_keys::TAG, common_keys::PAYLOAD_LEN), (true, common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN)]
        {
            let packet = key_template(scheduled);
            assert_eq!(packet.len(), width);
            assert!(packet.starts_with(tag));
            assert!(packet[tag.len()..].iter().all(|b| *b == 0));
        }
    }
}
