//! Restore only. The selected journal can survive the accepting UTXO
//! edge. Reopen only outpoints actually named in that journal or the
//! matching paid ruling. An absent coin is not evidence of payment.
use super::*;
use crate::tx::TransactionOutpoint;

pub(super) fn visit(
    journal: &Journal,
    adverse: Option<Qf1RefutationReceipt>,
    mut witness: impl FnMut(&Carrier) -> io::Result<Option<TransactionOutpoint>>,
    mut retired: impl FnMut(TransactionOutpoint) -> io::Result<()>,
) -> io::Result<()> {
    journal.book.check_delivery_carriers(&journal.accepted)?;
    for event in &journal.accepted {
        let first = matches!(&event.record, Record::First(..));
        if first {
            // Only output zero is removed by the native admission.
            // Ordinary fee change may legitimately survive.
            retired(TransactionOutpoint::new(event.tx, 0))?;
        }
        // First discloses its dedicated input. Publish and Next only
        // spend their ordinary input, including an abandoned continuation
        // with no ruling. A later receipt cannot retire it a second time.
        let original = witness(event)?;
        if let Some(input) = original {
            if first {
                ruling::funding(event, input)?;
            } else if event.locked.is_some() || court::accepted::source(input)? != event.ordinary {
                return Err(invalid());
            }
            retired(input)?;
        }
        if let Some(receipt) = adverse.filter(|r| r.filing.transaction == event.tx) {
            // A one-part First discloses the dedicated input. A Next
            // discloses its own ordinary input, never the earlier First.
            let (input, _) = receipt.filing.funding.ok_or_else(invalid)?;
            if receipt.decision != event.at.block || ruling::funding(event, input)? != receipt.filing {
                return Err(invalid());
            }
            if let Some(point) = original {
                if point != input {
                    return Err(invalid());
                }
            } else {
                retired(input)?;
            }
        }
    }
    Ok(())
}

impl State {
    /// Visit all known retired points of the selected GC2CRT03 books,
    /// including released generations. Ledger validation handles the
    /// signed entries and source uniqueness before this custody read.
    pub fn visit_gc2_court_retired_v3(&self, retired: impl FnMut(TransactionOutpoint) -> io::Result<()>) -> io::Result<()> {
        self.visit_gc2_court_retired_with_inputs_v3(|_, _, _, _| Ok(None), retired)
    }

    /// The contributor is not necessarily the accepting block. A retained
    /// input is checked against the same signed First as the ruling.
    pub fn visit_gc2_court_retired_with_inputs_v3(
        &self,
        mut first_input: impl FnMut(Hash64, u64, u32, Hash64) -> io::Result<Option<TransactionOutpoint>>,
        retired: impl FnMut(TransactionOutpoint) -> io::Result<()>,
    ) -> io::Result<()> {
        self.visit_gc2_court_retired_with_carriers_v3(|_, (source, daa, order, id)| first_input(source, daa, order, id), retired)
    }

    /// Keep the signed terms paired with the exact contributor locator.
    /// A missing archived witness discloses no new retired input.
    pub fn visit_gc2_court_retired_with_carriers_v3(
        &self,
        mut first_input: impl FnMut(&Carrier, (Hash64, u64, u32, Hash64)) -> io::Result<Option<TransactionOutpoint>>,
        retired: impl FnMut(TransactionOutpoint) -> io::Result<()>,
    ) -> io::Result<()> {
        self.visit_gc2_court_retired_with_debits_v3(
            |event, first, locator| if first { first_input(event, locator) } else { Ok(None) },
            retired,
        )
    }

    /// Reopen a dedicated First or the sole ordinary input of a Publish
    /// or Next. Only the former also has a separate fee input.
    pub fn visit_gc2_court_retired_with_debits_v3(
        &self,
        mut witness: impl FnMut(&Carrier, bool, (Hash64, u64, u32, Hash64)) -> io::Result<Option<TransactionOutpoint>>,
        mut retired: impl FnMut(TransactionOutpoint) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        for (claim, raw) in rows(route, DOCKET) {
            let journal = decode(raw)?;
            let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
            if row.claim != claim || journal.book.times.claim != claim {
                return Err(invalid());
            }
            visit(
                &journal,
                row.adverse.map(|(_, r)| r),
                |event| {
                    witness(
                        event,
                        matches!(&event.record, Record::First(..)),
                        (event.source_block, event.source_daa, event.at.order, event.tx),
                    )
                },
                &mut retired,
            )?;
        }
        Ok(())
    }
}
