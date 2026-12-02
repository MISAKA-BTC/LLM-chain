use super::{ForkActivation, palw_t12_shipped_params};
use crate::fork_id_v1::fork_id_v1;

#[test]
fn current_protocol_cut_preserves_history_and_identifies_the_new_rules() {
    let shipped = palw_t12_shipped_params();
    let mut candidate = shipped.clone();
    let full = shipped.palw_full_protocol_v1_fence().unwrap().daa_score();
    let cut = full + 10_000;
    candidate.palw_current_protocol_v1 = Some(ForkActivation::never());
    assert_eq!(shipped.consensus_params_id(), candidate.consensus_params_id());
    assert_eq!(shipped.consensus_schedule_id(), candidate.consensus_schedule_id());
    assert!(!candidate.palw_current_protocol_active_at(u64::MAX));

    candidate.palw_current_protocol_v1 = Some(ForkActivation::new(full));
    assert!(candidate.validate_palw_current_protocol_v1().is_err());
    candidate.palw_current_protocol_v1 = Some(ForkActivation::new(cut));
    candidate.validate_palw_current_protocol_v1().unwrap();
    assert_eq!(candidate.consensus_identity_id(), shipped.consensus_identity_id());
    assert_ne!(candidate.consensus_params_id(), shipped.consensus_params_id());
    assert_ne!(candidate.consensus_schedule_id(), shipped.consensus_schedule_id());
    assert_eq!(fork_id_v1(&candidate, cut - 1).fired, fork_id_v1(&shipped, cut - 1).fired);
    assert_ne!(fork_id_v1(&candidate, cut).fired, fork_id_v1(&shipped, cut).fired);
    assert!(candidate.palw_qf1_public_material_active_at(cut - 1));
    assert!(!candidate.palw_final_material_validation_at(cut - 1));
    assert!(candidate.palw_final_material_validation_at(cut));
    assert!(!candidate.dns_voting_retired_at(cut - 1));
    assert!(candidate.dns_voting_retired_at(cut));
    assert!(!candidate.palw_dns_retired_at(cut));
}
