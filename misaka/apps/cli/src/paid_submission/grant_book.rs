//! The native wallet and CLI must use identical locks and ownership links.
pub(super) use misaka_input_reservations::{Mode, Preparation, occupied, prepare};
pub(super) mod shared;
