//! Local consistency record for the isolated native inventory. The source
//! of authority on reopen is the authenticated selected history. Neither
//! counts nor entries read from storage can authorize a migration.
use super::*;
use borsh::BorshDeserialize;
use std::io::{self, Read, Write};

const MAGIC: &[u8; 8] = b"PREUTXO1";
const INVALID: &str = "native precut checkpoint differs from selected history";

pub struct PrecutReplayV1<'a> {
    pub view: PrecutAcceptanceV1,
    pub consent: PrecutConsentV1,
    pub witness: PrecutWitnessV1<'a>,
}

impl PrecutInventoryV1 {
    /// The storage owner must publish this atomically with the selected
    /// checkpoint. Never persist witness bytes or use outpoint map order
    /// as acceptance order.
    pub fn write_checkpoint(&self, mut writer: impl Write) -> io::Result<()> {
        writer.write_all(MAGIC)?;
        self.context.serialize(&mut writer)?;
        (self.order.len() as u64).serialize(&mut writer)?;
        for index in &self.order {
            let (consent, inclusion) = self.accepted.get(index).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, INVALID))?;
            (inclusion, consent.signing_digest()).serialize(&mut writer)?;
        }
        Ok(())
    }

    /// The caller supplies a complete, ordered stream at the selected
    /// checkpoint. A missing segment must be an error, never an empty
    /// segment. The disk count never controls allocation or iteration.
    pub fn restore_checkpoint<'a>(
        context: PrecutContextV1,
        mut reader: impl Read,
        selected: impl IntoIterator<Item = Result<PrecutReplayV1<'a>, &'static str>>,
        mut lookup: impl FnMut(PrecutPointV1, TransactionOutpoint) -> Result<Option<UtxoEntry>, &'static str>,
        rights: &impl PrecutRightsV1,
    ) -> Result<Self, &'static str> {
        let mut restored = Self::new(context)?;
        let mut magic = [0; 8];
        reader.read_exact(&mut magic).map_err(|_| INVALID)?;
        if &magic != MAGIC || PrecutContextV1::deserialize_reader(&mut reader).map_err(|_| INVALID)? != context {
            return Err(INVALID);
        }
        let count = u64::deserialize_reader(&mut reader).map_err(|_| INVALID)?;
        for item in selected {
            let PrecutReplayV1 { view, consent, witness } = item?;
            if restored.order.len() as u64 >= count
                || <(PrecutPointV1, Hash64)>::deserialize_reader(&mut reader).map_err(|_| INVALID)?
                    != (view.inclusion, consent.signing_digest())
            {
                return Err(INVALID);
            }
            let old = lookup(context.base, consent.outpoint).map_err(|_| UTXOS_UNAVAILABLE)?;
            let current = lookup(view.selected_parent, consent.outpoint).map_err(|_| UTXOS_UNAVAILABLE)?;
            restored.accept(consent, witness, view, |_| Ok(old.as_ref()), |_| Ok(current.as_ref()), rights)?;
        }
        let mut trailing = [0];
        if count != restored.order.len() as u64 || reader.read(&mut trailing).map_err(|_| INVALID)? != 0 {
            return Err(INVALID);
        }
        Ok(restored)
    }
}
