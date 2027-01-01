//! Compatibility entry for the isolated process helper. All actual input,
//! journal, archive and four-native-state checks are shared with normal kaspad.
pub(super) use kaspad_lib::gc2_bootstrap::{audit, audit_with_installed_profile};
