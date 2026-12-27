//! Only a single payment's native coin reads can yield to another
//! observation. Neither the journal nor the shared view is in this scope.
use super::{ConsensusApi, TransactionOutpoint, invalid, io};
use kaspa_consensus_core::tx::TransactionOutput;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum State {
    Matched,
    Unconfirmed,
    Waiting,
}

pub(super) fn check(
    native: &dyn ConsensusApi,
    input: TransactionOutpoint,
    change: TransactionOutpoint,
    expected: &TransactionOutput,
    current: impl Fn() -> io::Result<()>,
) -> io::Result<State> {
    current()?;
    let probe = || -> io::Result<State> {
        if native.get_checked_virtual_utxo_entry_v1(input)?.is_some() || native.get_checked_selected_utxo_entry_v1(input)?.is_some() {
            return Ok(State::Unconfirmed);
        }
        let Some(entry) = native.get_checked_virtual_utxo_entry_v1(change)? else { return Ok(State::Unconfirmed) };
        if native.get_checked_selected_utxo_entry_v1(change)?.as_ref() != Some(&entry) {
            return Ok(State::Unconfirmed);
        }
        if entry.is_coinbase || entry.amount != expected.value || entry.script_public_key != expected.script_public_key {
            return Err(invalid("native reinvestment change differs from the signed spend"));
        }
        Ok(State::Matched)
    };
    let state = match probe() {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => State::Waiting,
        result => result?,
    };
    current()?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{Hash64, mldsa87_primitives::p2pkh_mldsa87_spk, tx::UtxoEntry};
    use std::cell::Cell;

    fn point(n: u64) -> TransactionOutpoint {
        TransactionOutpoint::new(Hash64::from_u64_word(n), 0)
    }

    fn output() -> TransactionOutput {
        TransactionOutput::new(900, p2pkh_mldsa87_spk(&[7; 64]))
    }

    // Each of the four reads has its own result, including a miss on
    // just one side of the original spend or of the resulting change.
    struct Ledger([Result<Option<UtxoEntry>, io::ErrorKind>; 4]);

    impl Ledger {
        fn new() -> Self {
            let change = UtxoEntry::new(900, output().script_public_key, 71, false);
            Self([Ok(None), Ok(None), Ok(Some(change.clone())), Ok(Some(change))])
        }
        fn load(&self, p: TransactionOutpoint, selected: bool) -> io::Result<Option<UtxoEntry>> {
            let base = if p == point(1) {
                0
            } else {
                assert_eq!(p, point(2));
                2
            };
            self.0[base + usize::from(selected)].clone().map_err(io::Error::from)
        }
        fn observe(&self) -> io::Result<State> {
            check(self, point(1), point(2), &output(), || Ok(()))
        }
    }

    impl ConsensusApi for Ledger {
        fn get_checked_virtual_utxo_entry_v1(&self, p: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            self.load(p, false)
        }
        fn get_checked_selected_utxo_entry_v1(&self, p: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            self.load(p, true)
        }
    }

    #[test]
    fn both_views_must_consume_the_input_and_keep_identical_signed_change() {
        assert_eq!(Ledger::new().observe().unwrap(), State::Matched);
        for index in 0..4 {
            let mut ledger = Ledger::new();
            ledger.0[index] = if index < 2 { ledger.0[2].clone() } else { Ok(None) };
            assert_eq!(ledger.observe().unwrap(), State::Unconfirmed);
        }
        let mut ledger = Ledger::new();
        ledger.0[3] = Ok(Some(UtxoEntry::new(900, output().script_public_key, 72, false)));
        assert_eq!(ledger.observe().unwrap(), State::Unconfirmed);
        for (amount, coinbase) in [(901, false), (900, true)] {
            let entry = UtxoEntry::new(amount, output().script_public_key, 71, coinbase);
            ledger.0[2] = Ok(Some(entry.clone()));
            ledger.0[3] = Ok(Some(entry));
            assert_eq!(ledger.observe().unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn only_local_waits_yield_and_a_changed_generation_stops_even_a_miss() {
        for index in 0..4 {
            let mut ledger = Ledger::new();
            ledger.0[index] = Err(io::ErrorKind::WouldBlock);
            assert_eq!(ledger.observe().unwrap(), State::Waiting);
            ledger.0[index] = Err(io::ErrorKind::InvalidData);
            assert_eq!(ledger.observe().unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        for last in [Ledger::new().0[3].clone(), Ok(None), Err(io::ErrorKind::WouldBlock)] {
            let mut ledger = Ledger::new();
            ledger.0[3] = last;
            let entered = Cell::new(false);
            let result = check(&ledger, point(1), point(2), &output(), || {
                if entered.replace(true) {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "publication changed"));
                }
                Ok(())
            });
            assert_eq!(result.unwrap_err().to_string(), "publication changed");
        }
    }
}
