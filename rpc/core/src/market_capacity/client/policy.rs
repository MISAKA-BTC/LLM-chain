//! Locally derived after strict validation of both unchanged v1 replies.
//! The selected suffix is not evidence of any particular market opening.
use super::*;
use kaspa_consensus_core::{palw_attempt_v2::palw_network_domain_v2_for, palw_state_v2::moe3_order::batch::mdc::Trial};

impl CapacityContract {
    pub(super) fn check_listing(&self) -> io::Result<()> {
        let Some(book) = self.listing else { return Ok(()) };
        let network = palw_network_domain_v2_for(self.network.to_string().as_bytes(), Some(self.genesis));
        let tx = self.profile;
        if !book.valid() || book.listing.is_none() || book.mdc != Some(Trial::MAINNET_V4)
            || book.activation_daa != self.activation || self.activation != tx.activation_daa
            || tx.t13_market_1 != Some(TxProfile::market_1_book_id(network, self.genesis, &book))
            || tx.external_payout.is_some_and(|p| p.network != network || p.genesis != self.genesis)
            || !tx.valid()
        {
            return Err(bad());
        }
        Ok(())
    }

    pub(super) fn attach_policy(
        &self, doc: &mut Value, round: Option<u64>, daa: u64, selected: Option<u64>,
        generation: Option<u64>, epoch: Option<u64>,
    ) -> io::Result<()> {
        if self.listing.is_none() || doc["status"] != "observed" { return Ok(()); }
        let market = if round.is_some() { &doc["sample"]["market"] } else { &*doc };
        if selected.is_some_and(|n| n != daa)
            || generation.is_some_and(|n| market["sample"]["generation"] != n.to_string())
            || daa < self.activation || market["daa"] != daa.to_string() || market["profileId"] != json!(self.profile.id())
        {
            return Err(bad());
        }
        let (Some(_), Some(generation), Some(epoch)) = (selected, generation, epoch) else { return Ok(()) };
        let limits = self.profile.market;
        let policy = json!({
            "kind":"selected-market-envelope-v1","version":"T13-MARKET-1","scope":"selectedSuffix",
            "tip":market["tip"],"latestRoot":market["sample"]["latestRoot"],"profileId":market["profileId"],
            "generation":generation.to_string(),"importEpoch":epoch.to_string(),"selectedDaa":daa.to_string(),
            "bookId":self.profile.t13_market_1.ok_or_else(bad)?,"activationDaa":self.activation.to_string(),
            "maxRamBytes":limits.max_ram_bytes.to_string(),"maxIoBytes":limits.max_io_bytes.to_string(),
            "maxReplayOps":limits.max_replay_ops.to_string(),"maxReplayMillis":limits.max_replay_millis.to_string(),
            "marketOpeningVerified":null,"admissionGuaranteed":false,"signingAuthorized":false
        });
        doc["selectedEnvelope"] = policy;
        Ok(())
    }
}
