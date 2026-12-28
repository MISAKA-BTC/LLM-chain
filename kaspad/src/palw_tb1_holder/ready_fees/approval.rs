//! Approval is an independent task. A missing opening, delayed filing or
//! mempool retry cannot substitute one of the other pairs for these inputs.
use super::*;
use crate::palw_tb1_holder::evaluation::Service;
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;
use std::sync::Weak;

impl ReadyFees {
    pub(in crate::palw_tb1_holder) fn approval_points(&self) -> Option<[TransactionOutpoint; 2]> {
        self.panel_material.as_ref()?.evaluation_approval
    }

    pub(in crate::palw_tb1_holder) fn is_fee_payer(&self, key: &ml_dsa_87::MLDSA87VerificationKey) -> bool {
        self.payer.verification_key.as_slice() == key.as_slice()
    }

    pub(in crate::palw_tb1_holder) fn approval_pair(
        &mut self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        service: &Service,
        instance: &Weak<dyn ConsensusApi>,
        epoch: u64,
    ) -> io::Result<Option<[Transaction; 2]>> {
        let Some([a, b]) = self.approval_points() else { return Ok(None) };
        if !config.params.palw_qf1_evaluation_transport_at(native.get_virtual_daa_score()) {
            return Ok(None);
        }
        let (Some(first), Some(second)) = (selected_coin(native, a)?, selected_coin(native, b)?) else { return Ok(None) };
        let Some(mut reply) = service.approval(native, &config.params, tip, instance, epoch)? else { return Ok(None) };
        let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
        // Check both owners, signed-shape sizes, maturity and fee caps before
        // reserving the first funded action. The journal rechecks each input.
        for ((point, entry), packet) in [(a, &first), (b, &second)].into_iter().zip(&reply.packets) {
            if locked.contains(&point)
                || native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
                || (entry.is_coinbase
                    && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        native.get_virtual_daa_score(),
                        config.params.coinbase_spend_maturity(),
                        None,
                    ))
            {
                return Err(invalid("evaluation fee input is reserved or immature"));
            }
            prepare_holder_carrier(config, &self.payer.verification_key, point, entry, packet.clone(), self.cap).map_err(invalid)?;
        }
        reply.check(native)?;
        self.operation.include_pair(config.params.genesis.hash, [a, b])?;
        let [packet, reference] = std::mem::take(&mut reply.packets);
        let vote = self.fund_unbonded(native, config, tip, a, &first, packet)?;
        reply.check(native)?;
        let anchor = self.fund_unbonded(native, config, tip, b, &second, reference)?;
        let pair = [vote, anchor];
        reply.verify(&pair)?;
        reply.check(native)?;
        Ok(Some(pair))
    }
}
