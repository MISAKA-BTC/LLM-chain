//! The selected ledger fixes the opening independently of the supplying peer.
//! This request carries no key-use or service authority.
use super::super::handover_votes::current;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{common_keys::channel_commitment, rebootstrap::RecoveryPurpose},
};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in super::super) struct Query {
    pub(in super::super) assignment: Hash64,
    pub(in super::super) seat: u8,
    pub(in super::super) purpose: u8,
    pub(in super::super) commitment: Hash64,
    pub(in super::super) block: Hash64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 channel opening request")
}

impl Query {
    pub(super) fn valid(self) -> bool {
        self.seat < 4
            && usize::from(self.purpose) < RecoveryPurpose::ORDERED.len()
            && ![self.assignment, self.commitment, self.block].contains(&Hash64::default())
    }

    pub(in super::super) fn encode(self) -> [u8; 194] {
        let mut bytes = [0; 194];
        bytes[..64].copy_from_slice(self.assignment.as_byte_slice());
        bytes[64] = self.seat;
        bytes[65] = self.purpose;
        bytes[66..130].copy_from_slice(self.commitment.as_byte_slice());
        bytes[130..].copy_from_slice(self.block.as_byte_slice());
        bytes
    }

    pub(in super::super) fn decode(bytes: &[u8]) -> io::Result<Self> {
        let bytes: &[u8; 194] = bytes.try_into().map_err(|_| invalid())?;
        let query = Self {
            assignment: Hash64::from_bytes(bytes[..64].try_into().map_err(|_| invalid())?),
            seat: bytes[64],
            purpose: bytes[65],
            commitment: Hash64::from_bytes(bytes[66..130].try_into().map_err(|_| invalid())?),
            block: Hash64::from_bytes(bytes[130..].try_into().map_err(|_| invalid())?),
        };
        query.valid().then_some(query).ok_or_else(invalid)
    }

    pub(in super::super) fn matches(self, bytes: &[u8]) -> bool {
        self.valid() && <&[u8; 2592]>::try_from(bytes).is_ok_and(|key| channel_commitment(key) == self.commitment)
    }

    fn bound_to(self, assignment: Hash64, seat: u8, channels: &[Hash64; 3], block: Hash64) -> bool {
        self.assignment == assignment
            && self.seat == seat
            && self.block == block
            && channels.get(usize::from(self.purpose)) == Some(&self.commitment)
    }

    pub(in super::super) fn selected(self, native: &dyn ConsensusApi, tip: Hash64, import: u64) -> io::Result<()> {
        if !self.valid() || tip == Hash64::default() {
            return Err(invalid());
        }
        current(native, tip, import)?;
        let result = check_once::<kaspa_consensus_core::palw_state_v2::PalwChainStateV2>(
            |read| native.palw_tb1_read_schedule_state(tip, tip, read),
            |state| {
                let point = state.last_point().filter(|point| point.block == tip).ok_or(io::ErrorKind::WouldBlock)?;
                let binding = state.tb1_common_duty_keys(self.assignment, self.seat)?.ok_or_else(invalid)?;
                let (block, blue) = state.tb1_common_key_point(self.assignment, self.seat)?.ok_or_else(invalid)?;
                if blue > point.blue_score || !self.bound_to(binding.assignment, binding.seat, &binding.channels, block) {
                    return Err(invalid());
                }
                Ok(())
            },
        );
        current(native, tip, import)?;
        result
    }
}

// A failed or repeated callback invalidates the observation even if the
// reader accidentally returns success. Never combine two selected states.
fn check_once<T>(
    read: impl FnOnce(&mut dyn FnMut(&T) -> io::Result<()>) -> io::Result<()>,
    check: impl Fn(&T) -> io::Result<()>,
) -> io::Result<()> {
    let mut accepted = None;
    read(&mut |state| {
        if accepted.replace(false).is_some() {
            return Err(invalid());
        }
        check(state)?;
        accepted = Some(true);
        Ok(())
    })?;
    match accepted {
        Some(true) => Ok(()),
        Some(false) => Err(invalid()),
        None => Err(io::ErrorKind::WouldBlock.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Query {
        Query {
            assignment: Hash64::from_bytes([1; 64]),
            seat: 3,
            purpose: 2,
            commitment: channel_commitment(&[7; 2592]),
            block: Hash64::from_bytes([9; 64]),
        }
    }

    #[test]
    fn fixed_route_has_no_trailing_bytes_or_reserved_identifiers() {
        let query = request();
        let bytes = query.encode();
        assert_eq!(&bytes[..64], &[1; 64]);
        assert_eq!(&bytes[64..66], &[3, 2]);
        assert_eq!(&bytes[66..130], query.commitment.as_byte_slice());
        assert_eq!(&bytes[130..], &[9; 64]);
        assert_eq!(Query::decode(&bytes).unwrap(), query);
        for len in 0..bytes.len() {
            assert!(Query::decode(&bytes[..len]).is_err());
        }
        assert!(Query::decode(&[bytes.as_slice(), &[0]].concat()).is_err());
        for row in [
            Query { seat: 4, ..query },
            Query { purpose: 3, ..query },
            Query { assignment: Hash64::default(), ..query },
            Query { commitment: Hash64::default(), ..query },
            Query { block: Hash64::default(), ..query },
        ] {
            assert!(Query::decode(&row.encode()).is_err());
        }
    }

    #[test]
    fn opening_requires_the_exact_committed_extent() {
        let query = request();
        assert!(query.matches(&[7; 2592]));
        assert!(!query.matches(&[7; 2591]));
        assert!(!query.matches(&[7; 2593]));
        assert!(!query.matches(&[8; 2592]));
    }

    #[test]
    fn retained_commitment_cannot_move_to_a_different_registration_or_purpose() {
        let query = request();
        let other = Hash64::from_bytes([42; 64]);
        let channels = [other, other, query.commitment];
        let selected = |q: Query| q.bound_to(query.assignment, query.seat, &channels, query.block);
        assert!(selected(query));
        assert!(!selected(Query { assignment: other, ..query }));
        assert!(!selected(Query { seat: 1, ..query }));
        assert!(!selected(Query { purpose: 0, ..query }));
        assert!(!selected(Query { commitment: other, ..query }));
        assert!(!selected(Query { block: other, ..query }));
    }

    #[test]
    fn only_one_successful_observation_can_authorize_the_read() {
        let check = |n: &u8| if *n == 1 { Ok(()) } else { Err(invalid()) };
        assert!(check_once(|read| read(&1), check).is_ok());
        for calls in [&[][..], &[0], &[1, 1], &[0, 1], &[1, 0], &[1, 1, 1]] {
            assert!(
                check_once(
                    |read| {
                        for n in calls {
                            let _ = read(n);
                        }
                        Ok(())
                    },
                    check
                )
                .is_err()
            );
        }
        assert!(
            check_once(
                |read| {
                    read(&1)?;
                    Err(invalid())
                },
                check
            )
            .is_err()
        );
    }
}
