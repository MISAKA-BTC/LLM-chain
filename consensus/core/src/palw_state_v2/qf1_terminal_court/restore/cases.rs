//! The fold carries at most one terminal update. Keep its optional
//! attachments tied to that exact verdict through both journal directions.
use super::*;

pub(super) fn relation(raw: &[u8]) -> io::Result<()> {
    Qf1TerminalRelation::from_code(borsh::from_slice(raw)?).ok_or_else(invalid)?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Journal {
    ruling: Option<(Qf1TerminalRuling, bool)>,
    source: Option<([u8; 64], bool, Qf1FilingSource)>,
    relation: Option<([u8; 64], bool)>,
    receipt: Option<(Hash64, Qf1RefutationReceipt)>,
    status: Option<(Hash64, bool, bool)>,
}

fn unique<T>(slot: &mut Option<T>, entry: T) -> io::Result<()> {
    if slot.replace(entry).is_some() {
        return Err(invalid());
    }
    Ok(())
}

impl Journal {
    pub(super) fn record(&mut self, k: &[u8], before: Option<&[u8]>, after: Option<&[u8]>) -> io::Result<()> {
        if k.len() != 65 {
            return Ok(());
        }
        let claim = id(&k[1..])?;
        if k[0] == b'O' {
            let flag = |raw: Option<&[u8]>| -> io::Result<bool> {
                Ok(raw.map(borsh::from_slice::<CourtStatus>).transpose()?.is_some_and(|s| s.refuted))
            };
            return unique(&mut self.status, (claim, flag(before)?, flag(after)?));
        }
        if !matches!(k[0], b'V' | b'K' | b'X' | b'F') {
            return Ok(());
        }
        if before.is_some() == after.is_some() {
            return Err(invalid());
        }
        let added = after.is_some();
        let raw = after.or(before).ok_or_else(invalid)?;
        match k[0] {
            b'V' => unique(&mut self.ruling, (borsh::from_slice(raw)?, added)),
            b'K' => unique(&mut self.source, (claim.as_bytes(), added, borsh::from_slice(raw)?)),
            b'X' => {
                relation(raw)?;
                unique(&mut self.relation, (claim.as_bytes(), added))
            }
            b'F' if added => unique(&mut self.receipt, (claim, borsh::from_slice(raw)?)),
            _ => Err(invalid()),
        }
    }

    pub(super) fn check(self, route: Option<&Route>, point: &PalwBlockContextV2) -> io::Result<()> {
        let Some((claim, prior, adverse)) = self.status else {
            return if self.source.is_none() && self.relation.is_none() && self.receipt.is_none() && self.ruling.is_none() {
                Ok(())
            } else {
                Err(invalid())
            };
        };
        let Some((ruling, added)) = self.ruling else {
            // The clocked contract adjudicates immediately. There is no
            // pending case to consume and the paid source is mandatory.
            let (owner, receipt) = self.receipt.ok_or_else(invalid)?;
            if self.source.is_some()
                || self.relation.is_some()
                || prior
                || !adverse
                || owner != claim
                || receipt.case != point.block
                || receipt.filing.funding.is_none()
                || !route.is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(CLOCKS, claim))))
            {
                return Err(invalid());
            }
            return Ok(());
        };
        if ruling.original != claim
            || adverse != (prior || (!added && ruling.refuted))
            || self.source.is_some_and(|(marker, created, _)| {
                marker != ruling.verdict || added != created || !ruling.refuted || (added && prior)
            })
            || self.relation.is_some_and(|pair| pair != (ruling.verdict, added))
        {
            return Err(invalid());
        }
        // An attachment already present on either selected side cannot
        // disappear from the delta. Its bytes are checked by apply_delta_entry.
        if let Some(r) = route {
            for (tag, present) in [(b'X', self.relation.is_some()), (b'K', self.source.is_some())] {
                if !present && r.aux.contains_key(&(TABLE, key(tag, &ruling.verdict))) {
                    return Err(invalid());
                }
            }
        }
        let expected = self.source.filter(|_| !added && !prior).map(|(_, _, filing)| {
            (claim, Qf1RefutationReceipt { case: ruling.case, decision: point.block, verdict_marker: ruling.verdict, filing })
        });
        if self.receipt != expected {
            return Err(invalid());
        }
        Ok(())
    }
}
