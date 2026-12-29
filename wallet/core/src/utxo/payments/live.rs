//! A transient sample for a single wallet review. Never persist it as
//! permission to sign, retry a submitted payment or release its inputs.
use super::{DynRpcApi, Error, NetworkId, Publication, Result, TransactionId};
use kaspa_rpc_core::{market_position::PositionPublication, payment_locks::PaymentLocks};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Live {
    pub(super) identity: Publication,
    pub(super) network: NetworkId,
    pub(super) tip: TransactionId,
    pub(super) daa: u64,
    // Legacy peers have an import epoch but no selected clock/generation.
    pub(super) sample: Option<(u64, u64)>,
    pub(super) protection: Option<kaspa_rpc_core::gc2_protection::Sample>,
}

impl Live {
    pub(crate) async fn read(rpc: &DynRpcApi, network: NetworkId) -> Result<Self> {
        let identity = Publication::read(rpc).await?;
        let info = rpc.get_server_info().await?;
        if !info.is_synced || info.network_id != network {
            return Err(Error::StaleUtxoObservation);
        }
        let tip = rpc.get_sink().await?.sink;
        let daa = info.virtual_daa_score;
        let cut = PositionPublication::read(rpc, network, identity.genesis, tip).await?;
        if !cut.matches_status(identity.params, identity.schedule, identity.epoch, &identity.salt) {
            return Err(Error::StaleUtxoObservation);
        }
        let sample = cut.selected_daa().zip(cut.virtual_generation());
        if let Some((selected, _)) = sample {
            cut.check_again(&cut, selected, daa).map_err(|_| Error::StaleUtxoObservation)?;
        }
        Ok(Self { identity, network, tip, daa, sample, protection: cut.protection() })
    }

    pub(crate) fn genesis(&self) -> TransactionId {
        self.identity.genesis
    }

    /// Only the live local issuer can authorize an armed wallet. An RPC
    /// publication, cached receipt or reconnect cannot supply that lease.
    /// Never hold a non-Send permit over an await or journal operation.
    pub(super) fn with_issuer<T>(&self, issue: impl FnOnce() -> Result<T>) -> Result<T> {
        let _permit = self.permit()?;
        issue()
    }

    pub(super) fn permit(&self) -> Result<Option<kaspa_consensus_core::pq_accounts::trust_anchor::SigningPermit>> {
        use kaspa_consensus_core::pq_accounts::trust_anchor;
        let pin = trust_anchor::checked_release(self.network, self.genesis())
            .map_err(|_| Error::PaymentHistoryUnavailable("paymentIssuerHeld"))?;
        if pin.map(|p| p.digest) != self.protection.map(|p| p.anchor().0) {
            return Err(Error::PaymentHistoryUnavailable("paymentIssuerHeld"));
        }
        self.permit_for_pin(pin.map(|p| p.params), || trust_anchor::signing_permit_for(self.genesis()))
    }

    #[cfg(test)]
    fn with_issuer_pin<T, P>(
        &self,
        pin: Option<kaspa_consensus_core::Hash>,
        acquire: impl FnOnce() -> std::io::Result<Option<P>>,
        issue: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _permit = self.permit_for_pin(pin, acquire)?;
        issue()
    }

    fn permit_for_pin<P>(
        &self,
        pin: Option<kaspa_consensus_core::Hash>,
        acquire: impl FnOnce() -> std::io::Result<Option<P>>,
    ) -> Result<Option<P>> {
        let held = || Error::PaymentHistoryUnavailable("paymentIssuerHeld");
        if pin.is_some_and(|p| p != self.identity.params || self.sample.is_none()) {
            return Err(held());
        }
        let owner = acquire().map_err(|_| held())?;
        if pin.is_some() != owner.is_some() {
            return Err(held());
        }
        Ok(owner)
    }

    pub(crate) fn check_locks(&self, locks: &PaymentLocks) -> Result<()> {
        if (self.network, self.tip, self.daa) != (locks.network_id, locks.sink, locks.daa_score) {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    // Across signing we can rescan to a new tip with the original
    // anchor. At an unchanged tip, a replaced view needs explicit review.
    pub(super) fn after_signing(&self, next: &Self) -> Result<()> {
        if self.identity != next.identity
            || self.network != next.network
            || self.protection.map(|p| p.anchor()) != next.protection.map(|p| p.anchor())
            || self.sample.is_some() != next.sample.is_some()
            || (self.tip == next.tip && self != next)
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    pub(super) fn receipt(&self) -> serde_json::Value {
        serde_json::json!({
            "selectedBlock":self.tip, "selectedDaa":self.sample.map(|(daa,_)|daa.to_string()),
            "virtualDaa":self.daa.to_string(), "importEpoch":self.identity.epoch.to_string(),
            "virtualGeneration":self.sample.map(|(_,generation)|generation.to_string()),
        })
    }

    pub(super) fn compare(&self, other: &Self) -> Result<()> {
        if self != other {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    pub(crate) async fn recheck(&self, rpc: &DynRpcApi) -> Result<()> {
        self.compare(&Self::read(rpc, self.network).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{Hash, network::NetworkType};

    #[test]
    fn wallet_fence_keeps_generation_distinct_from_import_and_legacy_absence() -> Result<()> {
        let h = TransactionId::from_u64_word;
        let v = Live {
            identity: Publication {
                genesis: h(1),
                params: Hash::from(2u64),
                schedule: Hash::from(3u64),
                epoch: 4,
                salt: String::new(),
            },
            network: NetworkId::new(NetworkType::Mainnet),
            tip: h(5),
            daa: 9,
            sample: Some((7, 1 << 54)),
            protection: None,
        };
        v.compare(&v.clone())?;
        let pin = Some(v.identity.params);
        assert!(v.with_issuer_pin(pin, || Ok(None::<()>), || -> Result<()> { panic!("missing local owner") }).is_err());
        assert!(v.with_issuer_pin(pin, || Err::<Option<()>, _>(std::io::ErrorKind::WouldBlock.into()),
            || -> Result<()> { panic!("stopped owner") }).is_err());
        assert!(v.with_issuer_pin(Some(Hash::from(90u64)), || Ok(Some(())), || -> Result<()> { panic!("wrong release") }).is_err());
        v.with_issuer_pin(pin, || Ok(Some(())), || Ok(()))?;
        for changed in [
            Live { sample: Some((7, (1 << 54) + 1)), ..v.clone() },
            Live { sample: Some((8, 1 << 54)), ..v.clone() },
            Live { identity: Publication { epoch: 5, ..v.identity.clone() }, ..v.clone() },
            Live { tip: h(6), ..v.clone() },
            Live { daa: 10, ..v.clone() },
        ] {
            assert!(v.compare(&changed).is_err());
        }
        let old = Live { sample: None, ..v.clone() };
        old.compare(&old)?;
        old.with_issuer_pin(None, || Ok(None::<()>), || Ok(()))?;
        assert!(old.permit_for_pin(None, || Ok(Some(()))).is_err());
        assert!(old.with_issuer_pin(pin, || Ok(Some(())), || -> Result<()> { panic!("no armed publication") }).is_err());
        assert!(old.receipt()["virtualGeneration"].is_null());
        assert_eq!(v.receipt()["virtualGeneration"], "18014398509481984");
        let advanced = Live { tip: h(6), daa: 10, sample: Some((8, (1 << 54) + 1)), ..v.clone() };
        v.after_signing(&advanced)?;
        assert!(v.compare(&advanced).is_err());
        assert!(v.after_signing(&Live { tip: v.tip, ..advanced.clone() }).is_err());
        assert!(v.after_signing(&Live { sample: None, ..advanced.clone() }).is_err());
        assert!(v.after_signing(&Live { identity: Publication { epoch: 5, ..v.identity.clone() }, ..advanced }).is_err());
        assert!(v.compare(&old).is_err() && old.compare(&v).is_err());
        let mut locks = PaymentLocks {
            network_id: v.network,
            sink: v.tip,
            daa_score: 9,
            locked: Default::default(),
            exclusive: Default::default(),
        };
        v.check_locks(&locks)?;
        locks.daa_score += 1;
        assert!(v.check_locks(&locks).is_err());
        Ok(())
    }
}
