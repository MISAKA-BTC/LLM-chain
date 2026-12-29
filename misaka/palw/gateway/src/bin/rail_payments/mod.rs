//! A fee UTXO can become unavailable even at the same native price snapshot.
//! Always inspect the destination. This read cannot grant authority to spend.
use kaspa_consensus_core::tx::TransactionOutpoint;
use kaspa_pq_validator_core::MessageSigner;
use kaspa_rpc_core::{GetPalwFreePromptPriceResponse, payment_locks::PaymentLocks};

pub(super) fn check_quote(
    locks: &PaymentLocks,
    quote: &GetPalwFreePromptPriceResponse,
    fee: TransactionOutpoint,
    bond: TransactionOutpoint,
) -> Result<(), String> {
    if fee == bond {
        return Err("the executor bond cannot pay the carrier fee".into());
    }
    if quote.chain_point != locks.sink.to_string() || quote.daa_score != locks.daa_score {
        return Err("the price and payment reservations refer to different ledger views".into());
    }
    // The executor bond is a reference in the commitment, never a fee input.
    locks.check([fee]).map_err(|e| e.to_string())
}

/// Both a local signer and the IPC signer pass here, including fee probes,
/// custody pledges, and the final funding signature after a payload rewrite.
pub(super) struct CheckedSigner<'a> {
    pub inner: &'a dyn MessageSigner,
    pub refresh: &'a dyn Fn() -> Result<(), String>,
}

impl MessageSigner for CheckedSigner<'_> {
    fn public_key(&self) -> &[u8] {
        self.inner.public_key()
    }

    fn sign_message(&self, message: &[u8], context: &[u8]) -> Result<Vec<u8>, String> {
        (self.refresh)()?;
        self.inner.sign_message(message, context)
    }

    fn sign_message_for_domain(&self, domain: kaspa_consensus_core::Hash64, message: &[u8], context: &[u8]) -> Result<Vec<u8>, String> {
        (self.refresh)()?;
        self.inner.sign_message_for_domain(domain, message, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        network::{NetworkId, NetworkType},
    };
    use std::cell::Cell;

    fn view() -> (PaymentLocks, GetPalwFreePromptPriceResponse, TransactionOutpoint, TransactionOutpoint) {
        let sink = Hash64::from_u64_word(1);
        let fee = TransactionOutpoint::new(sink, 1);
        let bond = TransactionOutpoint::new(sink, 0);
        let locks = PaymentLocks {
            sink,
            network_id: NetworkId::new(NetworkType::Mainnet),
            daa_score: 11,
            locked: [bond].into_iter().collect(),
            exclusive: Default::default(),
        };
        let quote = GetPalwFreePromptPriceResponse { chain_point: sink.to_string(), daa_score: 11, ..Default::default() };
        (locks, quote, fee, bond)
    }

    #[test]
    fn locked_executor_reference_is_not_a_payment_or_permission_to_spend() {
        let (mut locks, mut quote, fee, bond) = view();
        check_quote(&locks, &quote, fee, bond).unwrap();
        locks.locked.clear();
        assert!(check_quote(&locks, &quote, bond, bond).is_err());
        quote.daa_score += 1;
        assert!(check_quote(&locks, &quote, fee, bond).is_err());
        quote.daa_score -= 1;
        quote.chain_point = Hash64::from_u64_word(2).to_string();
        assert!(check_quote(&locks, &quote, fee, bond).is_err());
    }

    #[test]
    fn no_signer_call_after_same_tip_reservation_or_failed_read() {
        struct Counting(Cell<u32>);
        impl MessageSigner for Counting {
            fn public_key(&self) -> &[u8] {
                &[9]
            }
            fn sign_message(&self, message: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
                self.0.set(self.0.get() + 1);
                Ok(message.to_vec())
            }
        }
        let signer = Counting(Cell::new(0));
        let phase = Cell::new(0);
        let refresh = || {
            let (mut locks, quote, fee, bond) = view();
            match phase.get() {
                1 => {
                    locks.exclusive.insert(fee);
                    locks.locked.insert(fee);
                }
                2 => return Err("unavailable".into()),
                _ => {}
            }
            check_quote(&locks, &quote, fee, bond)
        };
        let checked = CheckedSigner { inner: &signer, refresh: &refresh };
        assert_eq!(checked.sign_message(b"probe", b"claim").unwrap(), b"probe");
        for i in [1, 2] {
            phase.set(i);
            assert!(checked.sign_message(b"fee", b"spend").is_err());
            assert!(checked.sign_message_for_domain(Hash64::from_u64_word(1), b"fee", b"spend").is_err());
        }
        assert_eq!(signer.0.get(), 1);
        phase.set(3);
        assert_eq!(checked.sign_message(b"fee", b"spend").unwrap(), b"fee");
        assert_eq!(signer.0.get(), 2);
        assert_eq!(checked.sign_message_for_domain(Hash64::from_u64_word(1), b"fee", b"spend").unwrap(), b"fee");
        assert_eq!(signer.0.get(), 3);
    }
}
