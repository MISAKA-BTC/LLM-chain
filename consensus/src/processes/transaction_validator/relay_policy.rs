use super::errors::{TxResult, TxRuleError};

pub(super) fn check_feerate_threshold(fee: u64, mass_and_feerate_threshold: Option<(u64, f64)>) -> TxResult<()> {
    // An actual check can only occur if some mass and threshold are provided,
    // otherwise, the check does not verify anything and exits successfully.
    if let Some((contextual_mass, feerate_threshold)) = mass_and_feerate_threshold {
        assert!(contextual_mass > 0);
        if fee as f64 / contextual_mass as f64 <= feerate_threshold {
            return Err(TxRuleError::FeerateTooLow);
        }
    }
    Ok(())
}
