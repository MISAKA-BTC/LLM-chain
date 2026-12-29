//! Native outbox v3 binds each payment to a durable local input set.
//! Older outboxes need selected history reconciliation before first use.
use super::*;
use misaka_input_reservations::{DeliveryEvidence, Mode, PaymentDelivery, Preparation, WalletHold, root};

fn reservation_error(e: std::io::Error) -> Error {
    Error::custom(format!("native input reservation unavailable: {e}"))
}

impl Payment {
    pub(super) fn hold(&self, network: NetworkId, genesis: TransactionId) -> Result<WalletHold> {
        if self.phase.genesis().is_some_and(|g| g != genesis) {
            return Err(Error::PaymentHistoryUnavailable("paymentGenesisMismatch"));
        }
        WalletHold::new(
            &store::directory(network)?,
            genesis,
            self.anchor,
            self.original.id(),
            self.original.inputs.iter().map(|i| i.previous_outpoint),
        )
        .map_err(reservation_error)
    }
}

impl State {
    pub(super) fn record_original(&self, network: NetworkId, genesis: TransactionId, id: TransactionId) -> Result<()> {
        self.check_hold(network, genesis, id)?;
        let row = self.rows.iter().find(|p| p.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
        if row.phase != Phase::SignedBound(genesis) || row.selected.is_some() || row.revoked.is_some() {
            return Err(Error::StaleUtxoObservation);
        }
        PaymentDelivery::new(genesis, id, &row.original)?.record_original(&root()?).map_err(reservation_error)
    }

    /// Called only for the newly appended, still unexposed last row.
    pub(super) fn reserve_last(&mut self, network: NetworkId, genesis: TransactionId) -> Result<Preparation> {
        if self.version != 3 && (self.version != 2 || self.rows.len() != 1) {
            return Err(Error::PaymentHistoryUnavailable("paymentReservationMigrationPending"));
        }
        let row = self.rows.last().ok_or(Error::StaleUtxoObservation)?;
        let path = root().map_err(reservation_error)?;
        PaymentDelivery::check_new(&path, genesis, row.original.id()).map_err(reservation_error)?;
        let grant = row.hold(network, genesis)?.prepare(&path, Mode::Fresh).map_err(reservation_error)?;
        self.version = 3;
        Ok(grant)
    }

    pub(super) fn check_hold(&self, network: NetworkId, genesis: TransactionId, id: TransactionId) -> Result<()> {
        if self.version != 3 {
            return Err(Error::PaymentHistoryUnavailable("paymentReservationMigrationPending"));
        }
        let row = self.rows.iter().find(|r| r.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
        row.hold(network, genesis)?
            .prepare(&root().map_err(reservation_error)?, Mode::Held)
            .and_then(Preparation::commit)
            .map_err(reservation_error)
    }

    /// An intact protected save can finish after a crash. Never give
    /// selected-history compaction a chance to hide a missing modern hold.
    pub(super) fn verify_reservations(&self, network: NetworkId, genesis: TransactionId) -> Result<()> {
        if self.version != 3 {
            return Ok(());
        }
        let unavailable = |_| Error::PaymentHistoryUnavailable("paymentReservationUnavailable");
        let path = root().map_err(unavailable)?;
        let holds = self.rows.iter().map(|row| row.hold(network, genesis)).collect::<Result<Vec<_>>>()?;
        WalletHold::verify_saved_set(&path, &holds).map_err(unavailable)
    }

    /// Only checked v2 rows may acquire a first hold. Never turn a missing
    /// v3 link into a new send right. Repeating a partial migration is safe.
    pub(super) fn migrate_holds(&mut self, network: NetworkId, genesis: TransactionId) -> Result<bool> {
        if !matches!(self.version, 2 | 3) {
            return Ok(false);
        }
        let mut changed = self.version == 2;
        let path = root().map_err(reservation_error)?;
        for row in &mut self.rows {
            if self.version == 2 || row.phase.genesis().is_none() {
                let mode = if self.version == 2 { Mode::LegacyReplay } else { Mode::Held };
                row.hold(network, genesis)?.prepare(&path, mode)
                    .and_then(Preparation::commit).map_err(reservation_error)?;
                // A v3 store migrated by an earlier client may still have
                // unbound tags. Record the checked identity for offline join.
                changed |= row.phase.genesis().is_none();
                row.phase = row.phase.pin_reservation(genesis);
            }
        }
        self.version = 3;
        Ok(changed)
    }
}

pub(super) fn evidence(delivery: &PaymentDelivery) -> Result<DeliveryEvidence> {
    delivery.evidence(&root()?).map_err(|_| Error::PaymentHistoryUnavailable("paymentDispatchEvidenceUnavailable"))
}

pub(super) fn require_ready(delivery: &PaymentDelivery) -> Result<()> {
    match evidence(delivery)? {
        DeliveryEvidence::Prepared => Ok(()),
        DeliveryEvidence::Consumed => Err(Error::PaymentHistoryUnavailable("paymentDispatchConsumed")),
        DeliveryEvidence::Missing => Err(Error::PaymentHistoryUnavailable("paymentDispatchEvidenceMissing")),
    }
}

impl Phase {
    fn pin_reservation(self, genesis: TransactionId) -> Self {
        match self {
            Self::Signed => Self::SignedBound(genesis),
            Self::DispatchUnknown => Self::DispatchBound(genesis),
            Self::RpcReceived => Self::RpcReceivedBound(genesis),
            Self::Signing { fee } => Self::LegacySigningBound { fee, genesis },
            Self::Recovered { fee, genesis: None, sources, backup } => Self::Recovered {
                fee, genesis: Some(genesis), sources, backup,
            },
            original => original,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{network::NetworkType, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput};
    use misaka_input_reservations::shared::{enroll, enroll_with_wallets, initialize};
    use std::{
        fs::{self, DirBuilder, OpenOptions},
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    };

    /// Feed the cross-crate enrollment reader bytes from the real wallet
    /// encoder. No RPC or key is used. Test each bound Borsh layout.
    #[test]
    fn payment_join_checks_current_wallet_wire_and_never_reconstructs_lost_holds() -> Result<()> {
        let net = NetworkId::new(NetworkType::Mainnet);
        let h = |n| TransactionId::from_bytes([n; 64]);
        let base = std::env::temp_dir().join(format!("wallet-join-{}", rand::random::<u128>()));
        let book = base.join("local");
        let default = base.join(".kaspa");
        let other = base.join("custom");
        let shared = base.join("shared");
        let dir = default.join(format!("payment-v1-{net}"));
        let custom = other.join(format!("payment-v1-{net}"));
        for path in [&dir, &custom] {
            DirBuilder::new().recursive(true).mode(0o700).create(path)?;
        }
        let header = initialize(&shared, 2)?;
        let join = || enroll_with_wallets(&book, &shared, header.book, 0, std::slice::from_ref(&other), |_| Ok(vec![]));
        let write = |folder: &std::path::Path, state: &State| -> Result<()> {
            let file = folder.join(format!("{}.payment", state.revision));
            let mut out = OpenOptions::new().create_new(true).write(true).mode(0o600).open(&file)?;
            out.write_all(&store::encode(state)?)?;
            out.sync_all()?;
            fs::hard_link(&file, file.with_extension("seal"))?;
            Ok(())
        };
        let mut state = State::empty(net);
        state.revision = 1;
        state.version = 3;
        write(&dir, &state)?;
        let chain = h(1);
        let phases = [
            Phase::SigningBound { fee: 3, genesis: chain, sources: [1; 32] },
            Phase::Recovered { fee: 4, genesis: Some(chain), sources: [2; 32], backup: [3; 32] },
            Phase::Signed, Phase::DispatchUnknown, Phase::RpcReceived, Phase::Signing { fee: 5 },
        ];
        for (index, phase) in phases.into_iter().enumerate() {
            let script = if phase.signing_fee().is_some() { vec![] } else { vec![1] };
            let point = TransactionOutpoint::new(h(2), index as u32);
            let input = TransactionInput::new(point, script, 0, 1);
            let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
            state.add(tx, h(3))?;
            state.rows.last_mut().unwrap().phase = phase;
        }
        let mut view = Live {
            identity: Publication { genesis: chain, params: kaspa_consensus_core::Hash::from(2u64),
                schedule: kaspa_consensus_core::Hash::from(3u64), epoch: 7, salt: String::new() },
            network: net, tip: h(4), daa: 13, sample: Some((12, 9)), protection: None,
        };
        for (index, endpoint) in [Some([8; 32]), None].into_iter().enumerate() {
            if endpoint.is_none() { view.sample = None; }
            let input = TransactionInput::new(TransactionOutpoint::new(h(5), index as u32), vec![9], 0, 1);
            let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
            let mut record = dispatch::Flight::new(&view, h(12), endpoint, &tx)?;
            record.acknowledged = index != 0;
            state.add(tx, h(3))?;
            state.rows.last_mut().unwrap().phase = Phase::Recorded(record);
        }
        // Exercise the enrolled reader with the exact selected and
        // withdrawn location bytes emitted by the wallet after a reorg.
        let paid = state.rows.last_mut().unwrap();
        paid.selected = Some((h(7), 12));
        paid.revoked = Some(h(8));
        paid.locations.selected = Some(locations::Location::checked(paid, h(7), h(9), h(10), 1, 3, 11)?);
        paid.locations.revoked = Some(locations::Location::checked(paid, h(8), h(9), h(9), 2, 4, 12)?);
        state.version = 2;
        write(&custom, &state)?;
        assert!(join().is_err());
        assert!(!book.join("shared-book-v1").exists());
        state.version = 3;
        state.revision += 1;
        write(&custom, &state)?;
        assert!(join().is_err());
        for row in &mut state.rows {
            let before = row.phase;
            row.phase = row.phase.pin_reservation(chain);
            assert_eq!(before.is_signed(), row.phase.is_signed());
            assert_eq!(before.signing_fee(), row.phase.signing_fee());
        }
        state.revision += 1;
        write(&custom, &state)?;
        assert!(join().is_err());
        assert!(!book.join("shared-book-v1").exists());
        let held: serde_json::Value = serde_json::from_str(&state.rows[2].status(&state, Some("paymentReservationUnavailable"))?).unwrap();
        assert!(held["reservationVerified"].is_null());
        assert_eq!(held["firstDispatchReviewable"], false);
        assert_eq!(held["resumeCondition"], "restoreOriginalInputReservation");
        for row in &state.rows {
            let hold = WalletHold::new(&custom, chain, row.anchor, row.original.id(), row.original.inputs.iter().map(|i| i.previous_outpoint))?;
            let mut prepare = hold.prepare(&book, Mode::Fresh)?;
            prepare.protect_wallet_save()?;
            drop(prepare); // interrupted after publishing the CAS revision
        }
        assert!(!join()?);
        assert!(enroll(&book, &shared, header.book, 0, |_| Ok(vec![])).is_err());
        assert!(enroll(&base.join("second"), &shared, header.book, 1, |_| Ok(vec![]))?);
        assert!(join()?);
        let held = misaka_input_reservations::reserved(&book, chain, state.points())?;
        assert_eq!(held.len(), phases.len() + 2);
        fs::remove_dir_all(&base)?;
        Ok(())
    }
}
