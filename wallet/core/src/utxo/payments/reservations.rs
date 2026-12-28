//! Native outbox v3 binds each payment to a durable local input set.
//! Older outboxes need selected history reconciliation before first use.
use super::*;
use misaka_input_reservations::{Mode, Preparation, WalletHold, root};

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
    /// Called only for the newly appended, still unexposed last row.
    pub(super) fn reserve_last(&mut self, network: NetworkId, genesis: TransactionId) -> Result<Preparation> {
        if self.version != 3 && (self.version != 2 || self.rows.len() != 1) {
            return Err(Error::PaymentHistoryUnavailable("paymentReservationMigrationPending"));
        }
        let row = self.rows.last().ok_or(Error::StaleUtxoObservation)?;
        let grant =
            row.hold(network, genesis)?.prepare(&root().map_err(reservation_error)?, Mode::Fresh).map_err(reservation_error)?;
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

    /// Only checked v2 rows may acquire a first hold. Never turn a missing
    /// v3 link into a new send right. Repeating a partial migration is safe.
    pub(super) fn migrate_holds(&mut self, network: NetworkId, genesis: TransactionId) -> Result<bool> {
        if self.version != 2 {
            return Ok(false);
        }
        let path = root().map_err(reservation_error)?;
        for row in &self.rows {
            row.hold(network, genesis)?
                .prepare(&path, Mode::LegacyReplay)
                .and_then(Preparation::commit)
                .map_err(reservation_error)?;
        }
        self.version = 3;
        Ok(true)
    }
}
