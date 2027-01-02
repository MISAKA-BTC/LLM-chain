//! An observation cannot consume or replenish a signing or dispatch right.
//! An unavailable history is not evidence that an earlier payment was lost.
use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Confirmed {
    selected_block: Hash64,
    pub(super) settlement: Receipt,
    recipient: Hash64,
    amount: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    batch: Vec<CasePaymentLine>,
}

const SEEN: &str = "observed-payment.json";

fn observation(binding: Hash64, signed: &Transaction) -> Result<Hash64, CliError> {
    digest(&("case-payment-observed-v1", binding, encode(signed)?))
}

// This bounded diagnostic is optional for older journals. Even if absent,
// the original stage holds and consumed dispatch rights remain mandatory.
fn recorded(path: &Path, binding: Hash64, signed: Option<&Transaction>) -> Result<bool, CliError> {
    let Some(stamp) = signing_journal::read::<Hash64>(&path.join(SEEN), 512)? else {
        return Ok(false);
    };
    if stamp != observation(binding, signed.ok_or_else(held)?)? {
        return Err(held());
    }
    Ok(true)
}

pub(super) fn was_selected(out: &Outbox<'_>, signed: Option<&Transaction>) -> Result<bool, CliError> {
    recorded(out.directory, out.binding, signed)
}

fn retain(out: &Outbox<'_>, node: &NodeView, g: &Grant, tx: &Transaction) -> CliResult {
    let _writer = node.writer()?;
    out.check(g)?;
    signing_journal::retain(&out.directory.join(SEEN), &observation(out.binding, tx)?, 512)
}

// Never infer a retry from WouldBlock alone. It is also used for mismatches.
pub(super) fn history<T>(read: std::io::Result<T>) -> Result<Option<T>, CliError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(e) if source_history_unavailable(&e) => Ok(None),
        Err(e) => Err(error(e)),
    }
}

// Every consumer must re-open the saved transaction and its selected
// carrier before relying on the continuation. Never use the stamp here.
pub(super) async fn paid_carrier(
    read: &Read<'_>,
    g: &Grant,
    dir: &Path,
    persist: bool,
    pass: &mut Pass,
) -> Result<Option<Transaction>, CliError> {
    let node = read.node;
    let o = &read.report;
    let s = o.status.as_ref().map_err(|_| held())?;
    let Charge::Paid { settlement, .. } = s.charge else { return Err(held()) };
    let out = pass.record(Outbox::open(g, dir, false))?;
    let saved = pass.record(Saved::read(&out, g))?;
    let tx = pass.record(saved.payment.ok_or_else(held))?;
    let result = if !g.batch.is_empty() {
        let registration = pass.record(saved.reg.as_ref().ok_or_else(held))?;
        Box::pin(check_selected_batch_payment(&node.client, &node.params, o, &tx, registration, g.terms_id, &g.batch)).await.map(Some)
    } else if g.scope.is_some() {
        let registration = pass.record(saved.reg.as_ref().ok_or_else(held))?;
        Box::pin(check_selected_scoped_case_payment_with_fees(&node.client, &node.params, o, &tx, registration, g.terms_id))
            .await
            .map(Some)
    } else {
        check_selected_case_payment(&node.client, &node.params, o, &tx).await.map(|()| None)
    };
    match history(result)? {
        Some(Some(receipt)) => pass.record(g.match_scoped_receipt(receipt))?,
        Some(None) => (),
        None => {
            read.current().await?;
            return Ok(None);
        }
    }
    read.connection_current().await?;
    if persist {
        pass.record(retain(&out, node, g, &tx))?;
    }
    pass.confirmed = Some(Confirmed {
        selected_block: o.query.selected_parent,
        settlement,
        recipient: s.recipient,
        amount: if g.batch.is_empty() {
            s.unit_amount
        } else {
            g.batch.iter().try_fold(0u64, |n, line| n.checked_add(line.amount)).ok_or_else(held)?
        }
        .to_string(),
        batch: g.batch.clone(),
    });
    Ok(Some(tx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_candidate_or_binding_failure_never_becomes_a_history_retry() {
        assert_eq!(history(Ok(None::<u64>)).unwrap(), Some(None));
        let held = std::io::Error::new(std::io::ErrorKind::WouldBlock, "selected source history could not be obtained");
        assert!(history::<u64>(Err(held)).is_err());
    }

    #[test]
    fn prior_selection_requires_an_observation_bound_to_the_grant_and_signed_packet() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let h = Hash64::from_u64_word;
        let mut tx = Transaction::default();
        tx.finalize();
        assert!(!recorded(path, h(1), Some(&tx)).unwrap());
        signing_journal::retain(&path.join("send-payment.completed.json"), &encode(&tx).unwrap(), LIMIT).unwrap();
        assert!(!recorded(path, h(1), Some(&tx)).unwrap());
        signing_journal::retain(&path.join(SEEN), &observation(h(1), &tx).unwrap(), 512).unwrap();
        assert!(recorded(path, h(1), Some(&tx)).unwrap());
        assert!(recorded(path, h(2), Some(&tx)).is_err());
        assert!(recorded(path, h(1), None).is_err());
        tx.set_mass(77);
        assert!(recorded(path, h(1), Some(&tx)).is_err());
    }
}
