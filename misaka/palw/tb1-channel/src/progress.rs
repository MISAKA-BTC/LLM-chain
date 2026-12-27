//! One in-memory transport continuation. All stages consume the previous
//! stage. Only a short socket read/write can return an unfinished exchange.
//! No session can be serialized, cloned or resumed after a terminal error.
use super::*;

enum Next {
    Offer(Zeroizing<Vec<u8>>),
    Exchange(Box<mlkem768::MlKem768KeyPair>, [u8; 64]),
    Confirm(Keys, [u8; 64], Zeroizing<Vec<u8>>),
    Sealed(Keys, [u8; 64]),
    Receipt(Keys, [u8; 64]),
    Done,
}

/// Bound to the original connection by its owner. Keep on the holder,
/// never in a socket worker, and drop on cancellation or disconnect.
pub struct Progress {
    context: [u8; 64],
    bytes: usize,
    sending: bool,
    domain: &'static [u8],
    next: Next,
    output: Vec<u8>,
    written: usize,
    input: Zeroizing<Vec<u8>>,
    filled: usize,
}

impl Next {
    fn width(&self, bytes: usize) -> usize {
        match self {
            Self::Offer(_) => PK + SIG,
            Self::Exchange(..) => CT + SIG,
            Self::Confirm(..) | Self::Receipt(..) => CONFIRM,
            Self::Sealed(..) => bytes + aead::AES_256_GCM.tag_len(),
            Self::Done => 0,
        }
    }
}

impl Progress {
    pub(super) fn begin<K: ChannelSigner>(
        record: &Record,
        local: &K,
        peer: &K::Public,
        body: Option<Zeroizing<Vec<u8>>>,
        domain: &'static [u8],
    ) -> io::Result<Self> {
        let sending = body.is_some();
        let context = context(record, local, peer, sending);
        let mut output = Vec::new();
        let next = if let Some(body) = body {
            if body.len() != record.bytes {
                return Err(invalid("VSS body length differs from record"));
            }
            Next::Offer(body)
        } else {
            let kem = Box::new(mlkem768::generate_key_pair(random()?));
            let offer = digest(&[b"offer", &context, kem.pk()]);
            output.extend_from_slice(kem.pk());
            local.write_signature(&mut output, &offer, domain)?;
            Next::Exchange(kem, offer)
        };
        let input = Zeroizing::new(vec![0; next.width(record.bytes)]);
        Ok(Self { context, bytes: record.bytes, sending, domain, next, output, written: 0, input, filled: 0 })
    }

    // Flush before consuming the next peer frame, including the last
    // receipt. A partial write never regenerates a signature or a nonce.
    fn pump(&mut self, stream: &mut (impl Read + Write)) -> io::Result<()> {
        while self.written < self.output.len() {
            match stream.write(&self.output[self.written..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.written += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        if !self.output.is_empty() {
            stream.flush()?;
            self.output.clear();
            self.written = 0;
        }
        while self.filled < self.input.len() {
            match stream.read(&mut self.input[self.filled..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub(super) fn run<K: ChannelSigner>(
        mut self,
        record: &Record,
        stream: &mut (impl Read + Write),
        local: &K,
        peer: &K::Public,
        accept: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<Option<Self>> {
        let mut accept = Some(accept);
        loop {
            match self.pump(stream) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(Some(self)),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => other?,
            }
            let mut frame = self.input.as_slice();
            self.next = match self.next {
                Next::Offer(body) => {
                    let pk = MlKem768PublicKey::from(read::<PK>(&mut frame)?);
                    let offer = digest(&[b"offer", &self.context, pk.as_slice()]);
                    K::verify(&mut frame, peer, &offer, self.domain)?;
                    if !mlkem768::validate_public_key(&pk) {
                        return Err(invalid("invalid TB1 ML-KEM public key"));
                    }
                    let (ct, secret) = mlkem768::encapsulate(&pk, random()?);
                    let transcript = digest(&[b"exchange", &offer, ct.as_slice()]);
                    let keys = Keys::new(secret, &transcript)?;
                    self.output.extend_from_slice(ct.as_slice());
                    local.write_signature(&mut self.output, &transcript, self.domain)?;
                    Next::Confirm(keys, transcript, body)
                }
                Next::Exchange(kem, offer) => {
                    let ct = MlKem768Ciphertext::from(read::<CT>(&mut frame)?);
                    let transcript = digest(&[b"exchange", &offer, ct.as_slice()]);
                    K::verify(&mut frame, peer, &transcript, self.domain)?;
                    let keys = Keys::new(mlkem768::decapsulate(kem.private_key(), &ct), &transcript)?;
                    self.output.extend_from_slice(hmac::sign(&keys.confirm, &transcript).as_ref());
                    Next::Sealed(keys, transcript)
                }
                Next::Confirm(keys, transcript, mut body) => {
                    hmac::verify(&keys.confirm, &transcript, &self.input)
                        .map_err(|_| invalid("TB1 receiver key confirmation failed"))?;
                    let receipt = digest(&[b"accepted", &transcript, &body]);
                    // The consumed state gives this one-record key exactly one seal.
                    keys.traffic
                        .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(transcript), &mut *body)
                        .map_err(|_| invalid("TB1 encryption failed"))?;
                    self.output.extend_from_slice(&body);
                    Next::Receipt(keys, receipt)
                }
                Next::Sealed(keys, transcript) => {
                    let body = keys
                        .traffic
                        .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(transcript), &mut self.input)
                        .map_err(|_| invalid("TB1 data authentication failed"))?;
                    if body.len() != record.bytes {
                        return Err(invalid("invalid TB1 record length"));
                    }
                    // A local error (even WouldBlock) ends the exchange. It
                    // cannot be mistaken for transport backpressure.
                    let commit = accept.take().ok_or_else(|| invalid("repeated TB1 record delivery"))?;
                    commit(body)?;
                    let receipt = digest(&[b"accepted", &transcript, body]);
                    self.output.extend_from_slice(hmac::sign(&keys.confirm, &receipt).as_ref());
                    Next::Done
                }
                Next::Receipt(keys, receipt) => {
                    hmac::verify(&keys.confirm, &receipt, &self.input).map_err(|_| invalid("TB1 record acknowledgement failed"))?;
                    return Ok(None);
                }
                Next::Done => return Ok(None),
            };
            self.input = Zeroizing::new(vec![0; self.next.width(record.bytes)]);
            self.filled = 0;
        }
    }
}

fn context<K: ChannelSigner>(record: &Record, local: &K, peer: &K::Public, sending: bool) -> [u8; 64] {
    let here = K::public_bytes(local.local_public());
    let there = K::public_bytes(peer);
    if sending { record.context(here, there) } else { record.context(there, here) }
}

impl Record {
    /// Start a bootstrap exchange with a durably reserved outgoing body,
    /// or no body on the receiving endpoint.
    pub fn begin_bootstrap(
        &self,
        local: &MLDSA87KeyPair,
        peer: &MLDSA87VerificationKey,
        body: Option<Zeroizing<Vec<u8>>>,
    ) -> io::Result<Progress> {
        Progress::begin(self, local, peer, body, SIGN_CONTEXT)
    }

    /// Some means continue on the same stream. None means authenticated
    /// completion. Recheck enrollment before every call.
    pub fn advance_bootstrap(
        &self,
        progress: Progress,
        stream: &mut (impl Read + Write),
        local: &MLDSA87KeyPair,
        peer: &MLDSA87VerificationKey,
        sending: bool,
        accept: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<Option<Progress>> {
        if progress.domain != SIGN_CONTEXT
            || progress.sending != sending
            || progress.bytes != self.bytes
            || progress.context != context(self, local, peer, sending)
        {
            return Err(invalid("TB1 continuation changed its enrolled record"));
        }
        progress.run(self, stream, local, peer, accept)
    }
}

impl Record {
    /// Common-duty callers reopen the selected route before each step.
    /// Read the immutable outgoing record once per new connection.
    pub fn advance_common(
        &self,
        progress: Option<Progress>,
        stream: &mut (impl Read + Write),
        local: &MLDSA87KeyPair,
        peer: &MLDSA87VerificationKey,
        sending: bool,
        outgoing: impl FnOnce() -> io::Result<Zeroizing<Vec<u8>>>,
        accept: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<Option<Progress>> {
        let progress = match progress {
            Some(state) => {
                if state.domain != COMMON_SIGN_CONTEXT
                    || state.sending != sending
                    || state.context != context(self, local, peer, sending)
                {
                    return Err(invalid("common VSS continuation differs from selected route"));
                }
                state
            }
            None => Progress::begin(self, local, peer, sending.then(outgoing).transpose()?, COMMON_SIGN_CONTEXT)?,
        };
        progress.run(self, stream, local, peer, accept)
    }
}
