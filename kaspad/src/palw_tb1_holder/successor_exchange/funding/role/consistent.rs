//! A future Consistent frame has a known signer and length but no known cut.
//! This check binds the resident fee action to the actual selected packet.
//! It never authorizes a spend or replaces an exact ledger grant.
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::vss_public::{COMMON_PUBLIC_CONTEXT, VssBroadcast, common_broadcast_message},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};

pub(super) fn matches(round: Hash64, cut: Hash64, sender: usize, key: &[u8; 2592], name: &str, packet: &[u8]) -> bool {
    if sender >= 4 || round == Hash64::default() || cut == Hash64::default() {
        return false;
    }
    let Some(dealer) = (0u32..4).find(|d| name == format!("vss-{round}-{d}-{sender}-2-0.packet")) else {
        return false;
    };
    let body = common_broadcast_message(&round.as_bytes(), dealer, sender as u32, cut, VssBroadcast::Consistent);
    let Some(signature) = packet.strip_prefix(body.as_slice()).and_then(|s| s.try_into().ok()) else {
        return false;
    };
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&MLDSA87VerificationKey::new(*key), &body, COMMON_PUBLIC_CONTEXT, &MLDSA87Signature::new(signature)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_selected_signed_consistency_can_reach_fee_preparation() {
        let key = ml_dsa_87::generate_key_pair([19; 32]);
        let pk = key.verification_key.as_slice().try_into().unwrap();
        let round = Hash64::from_bytes([11; 64]);
        let cut = Hash64::from_bytes([12; 64]);
        let name = format!("vss-{round}-2-3-2-0.packet");
        let mut packet = common_broadcast_message(&round.as_bytes(), 2, 3, cut, VssBroadcast::Consistent);
        let sig = ml_dsa_87::sign(&key.signing_key, &packet, COMMON_PUBLIC_CONTEXT, [0; 32]).unwrap();
        packet.extend_from_slice(sig.as_slice());
        assert!(matches(round, cut, 3, pk, &name, &packet));
        assert!(!matches(cut, round, 3, pk, &name, &packet));
        assert!(!matches(round, round, 3, pk, &name, &packet));
        assert!(!matches(round, cut, 2, pk, &name, &packet));
        assert!(!matches(round, cut, 3, &[0; 2592], &name, &packet));
        for suffix in ["1-3-2-0", "2-3-2-1", "2-3-1-0", "4-3-2-0"] {
            assert!(!matches(round, cut, 3, pk, &format!("vss-{round}-{suffix}.packet"), &packet));
        }
        for index in [0, 8, 72, 139, 143, 144, 145, packet.len() - 1] {
            packet[index] ^= 1;
            assert!(!matches(round, cut, 3, pk, &name, &packet));
            packet[index] ^= 1;
        }
        assert!(!matches(round, cut, 3, pk, &name, &packet[0..packet.len() - 1]));
        packet.push(0);
        assert!(!matches(round, cut, 3, pk, &name, &packet));
    }
}
