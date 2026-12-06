use super::{ForkActivation, palw_rc_base_params, palw_t12_arm_every_rule_from_genesis};

#[test]
fn utxo_commitment_v2_is_not_armed_or_retimed_by_the_palw_sweep() {
    for activation in [None, Some(ForkActivation::never()), Some(ForkActivation::new(100))] {
        let mut params = palw_rc_base_params();
        params.utxo_commitment_v2 = activation;
        palw_t12_arm_every_rule_from_genesis(&mut params);
        assert_eq!(params.utxo_commitment_v2, activation, "PALW arming must neither enable nor retime the UTXO mapping fork");
    }
}
