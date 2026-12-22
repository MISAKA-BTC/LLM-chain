//! The legacy Borsh tuple is immutable. Bind this opt-in, fixed-size
//! preimage separately under a new calendar domain before any VSS traffic.
use super::{Hash64, digest, edge_contract::plan::{BYTES, Plan}};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FollowPlan([u8; BYTES]);

impl FollowPlan {
    pub fn new(plan: Plan) -> io::Result<Self> {
        plan.encode().map(Self).map_err(|_| io::ErrorKind::InvalidInput.into())
    }

    pub fn terms(&self) -> io::Result<Plan> {
        Plan::decode(&self.0).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    pub(super) fn commit(&self, edges: Hash64) -> Hash64 {
        let mut bytes = [0; 64 + BYTES];
        bytes[..64].copy_from_slice(edges.as_byte_slice());
        bytes[64..].copy_from_slice(&self.0);
        digest(b"MISAKA/TB1/selected-generation/follow/v1", &bytes)
    }
}

impl From<FollowPlan> for String {
    fn from(value: FollowPlan) -> String {
        faster_hex::hex_string(&value.0)
    }
}

impl TryFrom<String> for FollowPlan {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        const BAD: &str = "invalid TB1 follow-on reservation plan";
        if text.len() != 2 * BYTES || !text.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            return Err(BAD);
        }
        let mut bytes = [0; BYTES];
        faster_hex::hex_decode(text.as_bytes(), &mut bytes).map_err(|_| BAD)?;
        let plan = Plan::decode(&bytes).map_err(|_| BAD)?;
        let canonical = Self::new(plan).map_err(|_| BAD)?;
        if bytes != canonical.0 { return Err(BAD); }
        Ok(canonical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::common_role::handover::generation::edge_contract::plan::Window;

    #[test]
    fn canonical_plan_commits_the_entire_window_and_profile() {
        let mut plan = Plan { max_phase: 7, windows: [269, 285, 288].map(|earliest| Window {
            earliest, latest: earliest + 3, width: 2, load: [1; 9],
        }) };
        let wire = FollowPlan::new(plan).unwrap();
        let text = String::from(wire);
        assert_eq!(wire.terms().unwrap(), plan);
        assert_eq!(FollowPlan::try_from(text.clone()).unwrap(), wire);
        assert_eq!(serde_json::from_value::<FollowPlan>(serde_json::json!(text)).unwrap(), wire);
        for bad in [text[2..].to_owned(), text.clone() + "00", "00".repeat(BYTES), "A1".repeat(BYTES)] {
            assert!(FollowPlan::try_from(bad).is_err());
        }
        let id = Hash64::from_u64_word(1);
        let committed = wire.commit(id);
        assert_ne!(committed, wire.commit(Hash64::from_u64_word(2)));
        plan.windows[1].load[6] += 1;
        assert_ne!(committed, FollowPlan::new(plan).unwrap().commit(id));
        plan.windows[2].width = 0;
        assert!(FollowPlan::new(plan).is_err());
    }
}
