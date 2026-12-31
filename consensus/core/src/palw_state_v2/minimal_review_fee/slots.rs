//! Fixed bytes reserved at admission keep late service debts independent of
//! live Court/role seats. Empty slots carry no payment or spending authority.
use super::*;
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, Default)]
pub(super) struct PaidIndex {
    filled: u8,
    allocations: [Hash64; 2],
    transactions: [Hash64; 2],
}
impl PaidIndex {
    pub fn len(&self) -> usize {
        usize::from(self.filled)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Hash64, &Hash64)> {
        self.allocations.iter().zip(&self.transactions).take(self.len())
    }
    pub fn get(&self, id: &Hash64) -> Option<&Hash64> {
        self.iter().find_map(|(a, t)| (a == id).then_some(t))
    }
    pub fn contains_key(&self, id: &Hash64) -> bool {
        self.get(id).is_some()
    }
    pub fn insert(&mut self, allocation: Hash64, transaction: Hash64) -> Result<(), PalwStateV2Error> {
        if self.filled >= 2 || self.contains_key(&allocation) || [allocation, transaction].contains(&Hash64::default()) {
            return Err(INVALID);
        }
        let i = self.len();
        self.allocations[i] = allocation;
        self.transactions[i] = transaction;
        self.filled += 1;
        Ok(())
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.filled > 2
            || self.iter().any(|(a, t)| *a == Hash64::default() || *t == Hash64::default())
            || self.allocations[self.len()..].iter().chain(&self.transactions[self.len()..]).any(|x| *x != Hash64::default())
            || self.filled == 2 && (self.allocations[0] == self.allocations[1] || self.transactions[0] == self.transactions[1])
        {
            return Err(invalid("noncanonical fixed fee payment index"));
        }
        Ok(())
    }
}
impl<'a> IntoIterator for &'a PaidIndex {
    type Item = (&'a Hash64, &'a Hash64);
    type IntoIter = std::iter::Take<std::iter::Zip<std::slice::Iter<'a, Hash64>, std::slice::Iter<'a, Hash64>>>;
    fn into_iter(self) -> Self::IntoIter {
        self.allocations.iter().zip(&self.transactions).take(self.len())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct ClaimSlot {
    pub value: Option<Hash64>,
}
impl BorshSerialize for ClaimSlot {
    fn serialize<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        BorshSerialize::serialize(&self.value.is_some(), w)?;
        BorshSerialize::serialize(&self.value.unwrap_or_default(), w)
    }
}
impl BorshDeserialize for ClaimSlot {
    fn deserialize_reader<R: io::Read>(r: &mut R) -> io::Result<Self> {
        let present = bool::deserialize_reader(r)?;
        let claim = Hash64::deserialize_reader(r)?;
        if present == (claim == Hash64::default()) {
            return Err(invalid("noncanonical fixed claim slot"));
        }
        Ok(Self { value: present.then_some(claim) })
    }
}
impl NativeWireScanV1 for ClaimSlot {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        bool::scan_native_wire_v1(r)?;
        Hash64::scan_native_wire_v1(r)
    }
}
crate::palw_native_resource_v1::native_struct!(ClaimSlot;value);

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct ReleaseSlot {
    pub value: Option<(PalwBlockContextV2, u64)>,
}
pub(super) fn empty_point() -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: Hash64::default(), daa_score: 0, blue_score: 0, subsidy: 0 }
}
impl BorshSerialize for ReleaseSlot {
    fn serialize<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        BorshSerialize::serialize(&self.value.is_some(), w)?;
        let (point, clock) = self.value.unwrap_or((empty_point(), 0));
        BorshSerialize::serialize(&point, w)?;
        BorshSerialize::serialize(&clock, w)
    }
}
impl BorshDeserialize for ReleaseSlot {
    fn deserialize_reader<R: io::Read>(r: &mut R) -> io::Result<Self> {
        let present = bool::deserialize_reader(r)?;
        let point = PalwBlockContextV2::deserialize_reader(r)?;
        let clock = u64::deserialize_reader(r)?;
        if !present && (point != empty_point() || clock != 0) {
            return Err(invalid("nonzero empty release slot"));
        }
        Ok(Self { value: present.then_some((point, clock)) })
    }
}
impl NativeWireScanV1 for ReleaseSlot {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        bool::scan_native_wire_v1(r)?;
        PalwBlockContextV2::scan_native_wire_v1(r)?;
        u64::scan_native_wire_v1(r)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct PaymentSlot {
    pub offer: Hash64,
    pub lease: Hash64,
    pub role: ReviewRoleV1,
    pub paid: bool,
    pub payment: MinimalReviewFeePaymentV1,
}
impl PaymentSlot {
    pub fn new(offer: Hash64, lease: Hash64, role: ReviewRoleV1) -> Self {
        Self { offer, lease, role, paid: false, payment: MinimalReviewFeePaymentV1::empty() }
    }
    pub fn validate(&self) -> io::Result<()> {
        if [self.offer, self.lease].contains(&Hash64::default())
            || !self.paid && self.payment != MinimalReviewFeePaymentV1::empty()
            || self.paid
                && (self.payment.offer() != self.offer
                    || self.payment.opening.lease != self.lease
                    || self.payment.opening.instruction.role != self.role)
        {
            return Err(invalid("fixed fee slot changes its original account or role"));
        }
        Ok(())
    }
}
pub(super) fn payment_key(offer: Hash64, role: ReviewRoleV1) -> Vec<u8> {
    key(PAID, digest(b"MISAKA/PALW/MinimalGC2/fee-receipt-slot/v2", &(offer, role)))
}
pub(super) fn replace_lock(
    b: &mut TransitionBuilder<'_>,
    lease: Hash64,
    old: TransactionOutpoint,
    new: TransactionOutpoint,
    offer: Hash64,
) -> Result<(), PalwStateV2Error> {
    let old_key = lock_key(old);
    let new_key = lock_key(new);
    if old_key.len() != new_key.len()
        || old == new
        || read::<Hash64>(&b.state, old_key.clone()).map_err(|_| INVALID)? != Some(offer)
        || read::<Hash64>(&b.state, new_key.clone()).map_err(|_| INVALID)?.is_some()
    {
        return Err(INVALID);
    }
    let start = b.entries.len();
    b.write_kernel_row(TABLE, old_key, None)?;
    b.write_kernel_row_encoded_v1(TABLE, &new_key, Some(&offer))?;
    super::super::fast_cycle::charge_retained_rows(b, lease, start)
}
crate::palw_native_resource_v1::native_struct!(PaidIndex;filled,allocations,transactions);
crate::palw_native_resource_v1::wire::wire_struct!(PaidIndex;u8,[Hash64;2],[Hash64;2]);
crate::palw_native_resource_v1::native_struct!(ReleaseSlot;value);
crate::palw_native_resource_v1::native_struct!(PaymentSlot;offer,lease,role,paid,payment);
crate::palw_native_resource_v1::wire::wire_struct!(PaymentSlot;Hash64,Hash64,ReviewRoleV1,bool,MinimalReviewFeePaymentV1);

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn prebooked_payment_and_release_rows_do_not_grow_when_filled() {
        let empty = PaymentSlot::new(h(1), h(2), ReviewRoleV1::GateC);
        let mut paid = empty.clone();
        paid.paid = true;
        paid.payment = MinimalReviewFeePaymentV1::empty();
        paid.payment.opening.instruction.offer = h(1);
        paid.payment.opening.lease = h(2);
        paid.payment.opening.instruction.role = ReviewRoleV1::GateC;
        paid.payment.opening.transaction = h(3);
        paid.payment.accepted.block = h(4);
        empty.validate().unwrap();
        paid.validate().unwrap();
        assert_eq!(borsh::to_vec(&empty).unwrap().len(), borsh::to_vec(&paid).unwrap().len());
        let unclosed = ReleaseSlot::default();
        let closed = ReleaseSlot { value: Some((PalwBlockContextV2 { block: h(9), daa_score: 4, blue_score: 8, subsidy: 0 }, 100)) };
        let a = borsh::to_vec(&unclosed).unwrap();
        let b = borsh::to_vec(&closed).unwrap();
        assert_eq!(a.len(), b.len());
        assert_eq!(borsh::from_slice::<ReleaseSlot>(&b).unwrap(), closed);
        let mut forged = b;
        forged[0] = 0;
        assert!(borsh::from_slice::<ReleaseSlot>(&forged).is_err());
        let no_claim = borsh::to_vec(&ClaimSlot::default()).unwrap();
        let claim = ClaimSlot { value: Some(h(12)) };
        let mut bound = borsh::to_vec(&claim).unwrap();
        assert_eq!(no_claim.len(), bound.len());
        assert_eq!(borsh::from_slice::<ClaimSlot>(&bound).unwrap(), claim);
        bound[0] = 0;
        assert!(borsh::from_slice::<ClaimSlot>(&bound).is_err());
    }
    #[test]
    fn empty_slots_never_claim_money_and_fixed_index_is_one_use() {
        let mut empty = PaymentSlot::new(h(1), h(2), ReviewRoleV1::G14);
        empty.payment.opening.service_sompi = 1;
        assert!(empty.validate().is_err());
        let mut index = PaidIndex::default();
        let size = borsh::to_vec(&index).unwrap().len();
        index.insert(h(3), h(4)).unwrap();
        assert!(index.insert(h(3), h(5)).is_err());
        index.insert(h(6), h(7)).unwrap();
        index.validate().unwrap();
        assert_eq!(index.get(&h(6)), Some(&h(7)));
        assert_eq!(borsh::to_vec(&index).unwrap().len(), size);
        assert!(index.insert(h(8), h(9)).is_err());
        let mut noncanonical = PaidIndex::default();
        noncanonical.transactions[1] = h(10);
        assert!(noncanonical.validate().is_err());
    }
}
