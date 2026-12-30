//! The signing journal records consumption. Publishing the result also
//! requires a live issuer after the audit sync and at each socket write.
use super::{SignerError, SignerResponse};
use std::io;

pub(super) fn checked<P>(
    mut response: SignerResponse,
    acquire: impl FnOnce() -> io::Result<Option<P>>,
) -> (SignerResponse, Option<P>) {
    if response.result.is_ok() {
        match acquire() {
            Ok(lease) => return (response, lease),
            Err(e) => response.result = Err(SignerError::InternalError(e.to_string())),
        }
    }
    (response, None)
}

#[cfg(unix)]
pub(super) fn send(stream: &mut std::os::unix::net::UnixStream, response: SignerResponse) -> io::Result<()> {
    use kaspa_consensus_core::pq_accounts::trust_anchor::companion::permit;
    let (response, lease) = checked(response, permit);
    let body = borsh::to_vec(&response)?;
    let Some(lease) = lease else {
        return super::transport::write_frame(stream, &body);
    };
    stream.set_write_timeout(Some(std::time::Duration::from_secs(30)))?;
    guarded_frame(stream, &body, lease, permit)
}

// Once a frame has started, never append an error frame or replay its
// prefix. Any failed renewal closes the connection with an incomplete frame.
#[cfg(unix)]
fn guarded_frame<P>(
    out: &mut impl io::Write,
    body: &[u8],
    mut lease: P,
    mut acquire: impl FnMut() -> io::Result<Option<P>>,
) -> io::Result<()> {
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(body);
    let mut remaining = frame.as_slice();
    loop {
        // The previous permit may predate response serialization or a
        // blocking socket write. Renew before even the first length byte.
        let current = acquire()?.ok_or_else(|| io::Error::other("missing original signer binding"))?;
        drop(lease);
        lease = current;
        match out.write(remaining) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => remaining = remaining.get(n..).ok_or(io::ErrorKind::InvalidData)?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
            Err(e) => return Err(e),
        }
        if remaining.is_empty() {
            return out.flush();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn stop_during_audit_withholds_the_signed_response_and_preserves_an_existing_refusal() {
        let signed = SignerResponse { request_id: 7, result: Ok(vec![1, 2]) };
        let (refusal, lease) = checked::<()>(signed, || Err(io::Error::other("held")));
        assert!(lease.is_none());
        assert_eq!(refusal.request_id, 7);
        assert!(matches!(&refusal.result, Err(SignerError::InternalError(_))));
        assert_eq!(checked::<()>(refusal.clone(), || panic!("refusal needs no permit")).0, refusal);
    }

    #[test]
    fn withdrawal_during_signer_serialization_withholds_even_the_frame_prefix() {
        let mut out = Vec::new();
        assert!(guarded_frame(&mut out, b"consumed", (), || Ok(None)).is_err());
        assert!(out.is_empty());
        assert!(guarded_frame(&mut out, b"consumed", (), || Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(out.is_empty());
    }

    #[test]
    fn a_short_signer_write_requires_fresh_custody_before_sending_the_tail() {
        struct Split(Vec<u8>);
        impl io::Write for Split {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let n = bytes.len().min(4);
                self.0.extend_from_slice(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut out = Split(Vec::new());
        let body = b"result";
        let mut first = Some(());
        let denied =
            guarded_frame(&mut out, body, (), || first.take().map(Some).ok_or_else(|| io::Error::from(io::ErrorKind::Interrupted)));
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(out.0, (body.len() as u32).to_be_bytes());
        out.0.clear();
        let mut first = Some(());
        assert!(guarded_frame(&mut out, body, (), || Ok(first.take())).is_err());
        assert_eq!(out.0.len(), 4);
        out.0.clear();
        guarded_frame(&mut out, body, (), || Ok(Some(()))).unwrap();
        let mut expected = Vec::new();
        super::super::transport::write_frame(&mut expected, body).unwrap();
        assert_eq!(out.0, expected);
    }
}
