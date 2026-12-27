//! Resolve a public VSS key on a cold holder. The selected epoch already
//! authenticated possession, owner consent and the four enrollment receipts.
//! This read-only opening must never admit an enrollment as a normal KEY.
use super::super::{
    EnrollmentFence, channel_commitment,
    proposal::{PACKET, SIG},
    transport::PART,
};
use super::{CommonDutyKeyBinding, CommonVssEpoch, Hash64, RecoveryPurpose, authority};
use crate::palw_tb1::common_keys::{BODY_LEN, CHANNEL_ROW};

impl CommonVssEpoch {
    /// Call only for lifecycle transactions of the selected key block. For
    /// the incident, both the pinned descriptor and the selected activation
    /// must bind this seat. Public key retrieval grants no signing authority.
    pub fn open_selected_channel(
        &self,
        fence: Option<&EnrollmentFence>,
        block: Hash64,
        payload: &[u8],
        seat: usize,
        purpose: RecoveryPurpose,
    ) -> Option<[u8; 2592]> {
        if *self.key_blocks.get(seat)? != block {
            return None;
        }
        let ordinal = purpose.ordinal() as usize;
        let expected = self.channels[seat][ordinal];
        let pinned = fence.filter(|f| f.id() == self.assignment);
        let incident = self.capacity_policy.is_some_and(|policy| self.authority_id == Some(authority(self.assignment, policy)));
        if !incident && pinned.is_none() {
            return CommonDutyKeyBinding::open_selected_channel(payload, self.assignment, seat as u8, purpose, expected);
        }
        let draft = &pinned?.terms().draft;
        if !incident || self.epoch_number != draft.terms.generation || payload.len() != PART.len() + PACKET {
            return None;
        }
        let packet = payload.strip_prefix(PART)?;
        let (body, tail) = packet.split_first_chunk::<BODY_LEN>()?;
        let binding: CommonDutyKeyBinding = borsh::from_slice(body).ok()?;
        if binding.assignment != self.assignment
            || usize::from(binding.seat) != seat
            || binding.signing_key != self.keys[seat]
            || binding.channels != self.channels[seat]
            || binding.successor_key_commitment() != draft.keys[seat]
        {
            return None;
        }
        let start = 2 * SIG + ordinal * CHANNEL_ROW;
        let key = tail.get(start..start + 2592)?.try_into().ok()?;
        (channel_commitment(&key) == expected).then_some(key)
    }
}

#[cfg(test)]
pub(super) fn exercise(fence: &EnrollmentFence, epoch: &CommonVssEpoch, packets: [&[u8]; 4]) {
    use crate::palw_tb1::common_keys::{TAG, is_binding};
    for (i, packet) in packets.into_iter().enumerate() {
        let block = epoch.key_blocks[i];
        let bytes = [PART.as_slice(), packet].concat();
        assert!(!is_binding(&bytes));
        for purpose in RecoveryPurpose::ORDERED {
            let expected = epoch.channels[i][purpose.ordinal() as usize];
            let read = |data: &[u8]| epoch.open_selected_channel(Some(fence), block, data, i, purpose);
            assert!(CommonDutyKeyBinding::open_selected_channel(&bytes, epoch.assignment, i as u8, purpose, expected).is_none());
            assert_eq!(channel_commitment(&read(&bytes).unwrap()), expected);
            assert!(epoch.open_selected_channel(None, block, &bytes, i, purpose).is_none());
            assert!(epoch.open_selected_channel(Some(fence), Hash64::default(), &bytes, i, purpose).is_none());
            assert!(epoch.open_selected_channel(Some(fence), block, &bytes, 4, purpose).is_none());
            assert!(read(&bytes[..bytes.len() - 1]).is_none());
            assert!(read(&[bytes.as_slice(), &[0]].concat()).is_none());
            assert!(read(&[TAG.as_slice(), packet].concat()).is_none());
            let mut other = bytes.clone();
            for offset in [0, 64, 260, 261, BODY_LEN - 1, BODY_LEN + 2 * SIG + purpose.ordinal() as usize * CHANNEL_ROW] {
                other[PART.len() + offset] ^= 1;
                assert!(read(&other).is_none());
                other[PART.len() + offset] ^= 1;
            }
        }
    }
}
