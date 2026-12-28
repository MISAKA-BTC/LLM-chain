//! Read-only lower bound on independent carrier inputs at today's price.
//! Never create a new income discovery, action binding or change journal.
use super::*;

const MAX_ROOTS: usize = 16;

impl JobFunding<'_> {
    pub(in crate::palw_tb1_holder::successor_exchange) fn direct_follow_on_input(
        &self,
        native: &dyn ConsensusApi,
        offer: &JobOfferV1,
        worker: Hash64,
        next_trial: Hash64,
        unavailable: impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<Option<TransactionOutpoint>> {
        let quote = self.selected.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        quote.check_publication(native)?;
        let policy = self.fees.policy.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        let action = action_id(self.config.params.genesis.hash, worker, &format!("job-{next_trial}"))?;
        let params = &self.config.params;
        let daa = native.get_virtual_daa_score();
        if daa != quote.cost.admitted_daa || action == quote.action {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let packet = offer.payload([&[0; MLDSA87_SIGNATURE_LEN]; 3])?;
        let (parent, epoch, _) = quote.view;
        let mut found = None;
        for point in policy.direct_job_roots(action)?.take(MAX_ROOTS) {
            if point == quote.point || unavailable(point) || (self.spent)(point)
                || policy.dedicated_key_input(point) || !policy.job_inputs_unreserved([point])
                || policy.input_busy(action, point)
                || crate::palw_tb1_holder::fee_scope::key_in_use(params.genesis.hash, point)
                || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
            {
                continue;
            }
            let Some(entry) = selected_coin(native, point)? else { continue };
            if entry.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                entry.block_daa_score, daa, params.coinbase_spend_maturity(), None,
            ) {
                continue;
            }
            let Ok((prepared, price)) = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
                self.config, &self.fees.payer.verification_key, point, &entry, packet.clone(), self.fees.cap,
            ) else { continue };
            if [price.compute_mass, price.transient_mass, price.storage_mass].iter().any(|n| *n > params.max_block_mass) {
                continue;
            }
            let cost = reservation(action, &[], &[(point, entry)], SourceClass::SpendableNative, &prepared, parent, epoch, daa)?;
            if policy.direct_job_pair_fits(&quote.cost, &cost) {
                found = Some(point);
                break;
            }
        }
        quote.check_publication(native)?;
        Ok(found)
    }
}
