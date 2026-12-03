//! One private VSS record per authenticated exchange. No session keys,
//! counters or resumption tickets survive a transport close or restart.
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair, MLDSA87Signature, MLDSA87VerificationKey};
use libcrux_ml_kem::mlkem768::{self, MlKem768Ciphertext, MlKem768PublicKey};
use ring::{
    aead, hkdf, hmac,
    rand::{SecureRandom, SystemRandom},
};
use sha3::{Digest, Sha3_512};
use std::io::{self, Read, Write};
use zeroize::Zeroizing;

const DOMAIN: &[u8] = b"MISAKA/private/TB1/VSS/channel/v1";
const COMMON_SIGN_CONTEXT: &[u8] = b"MISAKA/TB1/common/channel/ML-DSA-87/v1";
const SIGN_CONTEXT: &[u8] = b"MISAKA/TB1/VSS/channel/v1";
const PK: usize = 1184;
const CT: usize = 1088;
const SIG: usize = MLDSA87Signature::len();
const CONFIRM: usize = 32;

// Keep the existing wire suite fixed even if the dependency's aliases change.
const _: () = assert!(SIG == 4627 && MLDSA87VerificationKey::len() == 2592);

#[derive(Clone, Copy)]
pub enum Phase {
    Dealer = 1,
    CrossCheck = 2,
}

/// The native caller supplies both roster identities, the share width and
/// the expected round. The stream carries no peer-selected allocation sizes.
pub struct Record {
    round: [u8; 64],
    dealer: u32,
    sender: u32,
    recipient: u32,
    phase: Phase,
    sequence: u64,
    bytes: usize,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut out = [0; N];
    SystemRandom::new().fill(&mut out).map_err(|_| io::Error::other("TB1 entropy unavailable"))?;
    Ok(out)
}
fn digest(parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha3_512::new();
    h.update(DOMAIN);
    for part in parts {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    h.finalize().into()
}
fn read<const N: usize>(stream: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    stream.read_exact(&mut b)?;
    Ok(b)
}
// Local configuration chooses the authentication suite before reading any peer bytes.
trait ChannelSigner {
    type Public;
    fn public_bytes(public: &Self::Public) -> &[u8];
    fn local_public(&self) -> &Self::Public;
    fn write_signature(&self, stream: &mut impl Write, msg: &[u8; 64], context: &[u8]) -> io::Result<()>;
    fn verify(stream: &mut impl Read, public: &Self::Public, msg: &[u8; 64], context: &[u8]) -> io::Result<()>;
}

impl ChannelSigner for MLDSA87KeyPair {
    type Public = MLDSA87VerificationKey;
    fn public_bytes(public: &Self::Public) -> &[u8] {
        public.as_slice()
    }
    fn local_public(&self) -> &Self::Public {
        &self.verification_key
    }
    fn write_signature(&self, stream: &mut impl Write, msg: &[u8; 64], context: &[u8]) -> io::Result<()> {
        let sig =
            ml_dsa_87::sign(&self.signing_key, msg, context, random()?).map_err(|_| invalid("TB1 handshake signing failed"))?;
        stream.write_all(sig.as_slice())
    }
    fn verify(stream: &mut impl Read, public: &Self::Public, msg: &[u8; 64], context: &[u8]) -> io::Result<()> {
        let sig = MLDSA87Signature::new(read::<SIG>(stream)?);
        ml_dsa_87::portable::verify(public, msg, context, &sig).map_err(|_| invalid("TB1 handshake signature differs"))
    }
}

struct Keys {
    traffic: aead::LessSafeKey,
    confirm: hmac::Key,
}
impl Keys {
    fn new(secret: [u8; 32], transcript: &[u8; 64]) -> io::Result<Self> {
        let secret = Zeroizing::new(secret);
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, transcript).extract(secret.as_ref());
        let traffic = prk.expand(&[b"AES-256-GCM sender"], &aead::AES_256_GCM).map_err(|_| invalid("TB1 traffic key derivation"))?;
        let confirm =
            prk.expand(&[b"receiver finished"], hmac::HMAC_SHA256).map_err(|_| invalid("TB1 confirmation key derivation"))?;
        Ok(Self { traffic: aead::LessSafeKey::new(traffic.into()), confirm: confirm.into() })
    }
}

impl Record {
    pub fn new(round: [u8; 64], dealer: u32, sender: u32, recipient: u32, phase: Phase, sequence: u64, f: usize) -> io::Result<Self> {
        if sender == recipient || (matches!(phase, Phase::Dealer) && sender != dealer) {
            return Err(invalid("invalid VSS channel endpoints"));
        }
        let fields = match phase {
            Phase::Dealer => f.checked_add(1).and_then(|v| v.checked_mul(2)).ok_or_else(|| invalid("VSS width"))?,
            Phase::CrossCheck => 2,
        };
        let bytes =
            fields.checked_mul(66).filter(|&v| v <= u16::MAX as usize).ok_or_else(|| invalid("VSS record exceeds channel limit"))?;
        Ok(Self { round, dealer, sender, recipient, phase, sequence, bytes })
    }
    fn context(&self, sender: &[u8], recipient: &[u8]) -> [u8; 64] {
        digest(&[
            b"record",
            &self.round,
            &self.dealer.to_be_bytes(),
            &self.sender.to_be_bytes(),
            &self.recipient.to_be_bytes(),
            &[self.phase as u8],
            &self.sequence.to_be_bytes(),
            &(self.bytes as u32).to_be_bytes(),
            sender,
            recipient,
        ])
    }

    /// Send only after verifying the intended holder's signature on its
    /// fresh KEM key and confirmation of this particular encapsulation.
    pub fn send(
        &self,
        stream: &mut (impl Read + Write),
        sender: &MLDSA87KeyPair,
        recipient: &MLDSA87VerificationKey,
        body: &[u8],
    ) -> io::Result<()> {
        self.send_record(stream, sender, recipient, body, SIGN_CONTEXT)
    }

    pub fn send_common(
        &self,
        stream: &mut (impl Read + Write),
        sender: &MLDSA87KeyPair,
        recipient: &MLDSA87VerificationKey,
        body: &[u8],
    ) -> io::Result<()> {
        self.send_record(stream, sender, recipient, body, COMMON_SIGN_CONTEXT)
    }

    fn send_record<K: ChannelSigner>(
        &self,
        stream: &mut (impl Read + Write),
        sender: &K,
        recipient: &K::Public,
        body: &[u8],
        signature_context: &[u8],
    ) -> io::Result<()> {
        if body.len() != self.bytes {
            return Err(invalid("VSS body length differs from record"));
        }
        let context = self.context(K::public_bytes(sender.local_public()), K::public_bytes(recipient));
        let pk = MlKem768PublicKey::from(read::<PK>(stream)?);
        let offer = digest(&[b"offer", &context, pk.as_slice()]);
        K::verify(stream, recipient, &offer, signature_context)?;
        if !mlkem768::validate_public_key(&pk) {
            return Err(invalid("invalid TB1 ML-KEM public key"));
        }
        let (ct, secret) = mlkem768::encapsulate(&pk, random()?);
        let transcript = digest(&[b"exchange", &offer, ct.as_slice()]);
        let keys = Keys::new(secret, &transcript)?;
        stream.write_all(ct.as_slice())?;
        sender.write_signature(stream, &transcript, signature_context)?;
        stream.flush()?;
        hmac::verify(&keys.confirm, &transcript, &read::<CONFIRM>(stream)?)
            .map_err(|_| invalid("TB1 receiver key confirmation failed"))?;
        let mut encrypted = Zeroizing::new(body.to_vec());
        // This fresh encapsulation supplies a one-record traffic key. Retrying
        // the same Record runs the handshake again; this key is never retained.
        keys.traffic
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(transcript), &mut *encrypted)
            .map_err(|_| invalid("TB1 encryption failed"))?;
        stream.write_all(&encrypted)?;
        stream.flush()?;
        let receipt = digest(&[b"accepted", &transcript, body]);
        hmac::verify(&keys.confirm, &receipt, &read::<CONFIRM>(stream)?).map_err(|_| invalid("TB1 record acknowledgement failed"))
    }

    /// A new ephemeral KEM key binds every call, including retries. The
    /// authenticated data record is the sender's explicit proof of key use.
    pub fn receive<T>(
        &self,
        stream: &mut (impl Read + Write),
        recipient: &MLDSA87KeyPair,
        sender: &MLDSA87VerificationKey,
        accept: impl FnOnce(&[u8]) -> io::Result<T>,
    ) -> io::Result<T> {
        self.receive_record(stream, recipient, sender, accept, SIGN_CONTEXT)
    }

    pub fn receive_common<T>(
        &self,
        stream: &mut (impl Read + Write),
        recipient: &MLDSA87KeyPair,
        sender: &MLDSA87VerificationKey,
        accept: impl FnOnce(&[u8]) -> io::Result<T>,
    ) -> io::Result<T> {
        self.receive_record(stream, recipient, sender, accept, COMMON_SIGN_CONTEXT)
    }

    fn receive_record<K: ChannelSigner, T>(
        &self,
        stream: &mut (impl Read + Write),
        recipient: &K,
        sender: &K::Public,
        accept: impl FnOnce(&[u8]) -> io::Result<T>,
        signature_context: &[u8],
    ) -> io::Result<T> {
        let context = self.context(K::public_bytes(sender), K::public_bytes(recipient.local_public()));
        let kem = mlkem768::generate_key_pair(random()?);
        let offer = digest(&[b"offer", &context, kem.pk()]);
        stream.write_all(kem.pk())?;
        recipient.write_signature(stream, &offer, signature_context)?;
        stream.flush()?;
        let ct = MlKem768Ciphertext::from(read::<CT>(stream)?);
        let transcript = digest(&[b"exchange", &offer, ct.as_slice()]);
        K::verify(stream, sender, &transcript, signature_context)?;
        let keys = Keys::new(mlkem768::decapsulate(kem.private_key(), &ct), &transcript)?;
        stream.write_all(hmac::sign(&keys.confirm, &transcript).as_ref())?;
        stream.flush()?;
        let mut sealed = Zeroizing::new(vec![0; self.bytes + aead::AES_256_GCM.tag_len()]);
        stream.read_exact(&mut sealed)?;
        keys.traffic
            .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::from(transcript), &mut sealed)
            .map_err(|_| invalid("TB1 data authentication failed"))?;
        sealed.truncate(self.bytes);
        let accepted = accept(&sealed)?;
        let receipt = digest(&[b"accepted", &transcript, &sealed]);
        stream.write_all(hmac::sign(&keys.confirm, &receipt).as_ref())?;
        stream.flush()?;
        Ok(accepted)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{os::unix::net::UnixStream, thread, time::Duration};

    // Flip a byte at a chosen outgoing stream position and retain the exact
    // transmitted bytes. Each peer still performs the real handshake.
    struct Wire {
        socket: UnixStream,
        flip: Option<usize>,
        sent: Vec<u8>,
    }
    impl Read for Wire {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.socket.read(out)
        }
    }
    impl Write for Wire {
        fn write(&mut self, input: &[u8]) -> io::Result<usize> {
            let mut b = input.to_vec();
            if let Some(i) = self.flip.and_then(|n| n.checked_sub(self.sent.len())).filter(|&i| i < b.len()) {
                b[i] ^= 1
            }
            let n = self.socket.write(&b)?;
            self.sent.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.socket.flush()
        }
    }

    /// A captured or adversarial peer transcript; outgoing bytes remain
    /// inspectable so a failed handshake cannot conceal premature disclosure.
    struct ScriptedPeer {
        incoming: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl Read for ScriptedPeer {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(out)
        }
    }
    impl Write for ScriptedPeer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.sent.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn exchange(
        receiver_seq: u64,
        sender_flip: Option<usize>,
        receiver_flip: Option<usize>,
        wrong_key: bool,
        reject: bool,
    ) -> (bool, bool, Vec<u8>, Vec<u8>) {
        let (a, b) = UnixStream::pair().unwrap();
        for s in [&a, &b] {
            s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        }
        let record = |seq| Record::new([7; 64], 2, 0, 1, Phase::CrossCheck, seq, 1).unwrap();
        let sk = ml_dsa_87::generate_key_pair([1; 32]);
        let rk = ml_dsa_87::generate_key_pair([2; 32]);
        let spk = sk.verification_key.clone();
        let rpk = if wrong_key { ml_dsa_87::generate_key_pair([3; 32]).verification_key } else { rk.verification_key.clone() };
        let body = [17; 132];
        let join = thread::spawn(move || {
            let mut wire = Wire { socket: b, sent: vec![], flip: receiver_flip };
            let ok =
                record(receiver_seq)
                    .receive(&mut wire, &rk, &spk, |data| {
                        if data == body && !reject { Ok(()) } else { Err(invalid("test payload mismatch")) }
                    })
                    .is_ok();
            (ok, wire.sent)
        });
        let mut wire = Wire { socket: a, sent: vec![], flip: sender_flip };
        let ok = record(0).send(&mut wire, &sk, &rpk, &body).is_ok();
        drop(wire.socket);
        let (accepted, offered) = join.join().unwrap();
        (ok, accepted, wire.sent, offered)
    }
    #[test]
    fn fresh_session_authenticates_both_holders_and_one_record() {
        let (a, b, one, offer) = exchange(0, None, None, false, false);
        let (c, d, two, next) = exchange(0, None, None, false, false);
        assert!(a && b && c && d);
        assert_eq!(one.len(), CT + SIG + 132 + 16);
        assert_eq!(offer.len(), PK + SIG + 2 * CONFIRM);
        assert_ne!(&offer[..PK], &next[..PK]);
        assert_ne!(&one[CT + SIG..], &two[CT + SIG..]);
        assert!(!one.windows(132).any(|b| b == [17; 132]));
    }

    #[test]
    fn a_valid_signature_does_not_make_a_noncanonical_kem_key_valid() {
        let sender = ml_dsa_87::generate_key_pair([1; 32]);
        let recipient = ml_dsa_87::generate_key_pair([2; 32]);
        let record = Record::new([7; 64], 2, 0, 1, Phase::CrossCheck, 0, 1).unwrap();
        // All-ones encodes ML-KEM polynomial coefficients outside its modulus.
        let invalid_key = MlKem768PublicKey::from([0xff; PK]);
        assert!(!mlkem768::validate_public_key(&invalid_key));
        let context = record.context(sender.verification_key.as_slice(), recipient.verification_key.as_slice());
        let offer = digest(&[b"offer", &context, invalid_key.as_slice()]);
        let mut incoming = invalid_key.as_slice().to_vec();
        recipient.write_signature(&mut incoming, &offer, SIGN_CONTEXT).unwrap();
        let mut peer = ScriptedPeer { incoming: io::Cursor::new(incoming), sent: vec![] };
        let error = record.send(&mut peer, &sender, &recipient.verification_key, &[17; 132]).unwrap_err();
        assert_eq!(error.to_string(), "invalid TB1 ML-KEM public key");
        assert!(peer.sent.is_empty(), "reject before encapsulation and before sending private fields");
    }

    #[test]
    fn replayed_receiver_confirmation_cannot_release_a_second_record() {
        let (sent, received, first, captured) = exchange(0, None, None, false, false);
        assert!(sent && received);
        let sender = ml_dsa_87::generate_key_pair([1; 32]);
        let recipient = ml_dsa_87::generate_key_pair([2; 32]);
        let record = Record::new([7; 64], 2, 0, 1, Phase::CrossCheck, 0, 1).unwrap();
        let mut peer = ScriptedPeer { incoming: io::Cursor::new(captured), sent: vec![] };
        let error = record.send(&mut peer, &sender, &recipient.verification_key, &[17; 132]).unwrap_err();
        assert_eq!(error.to_string(), "TB1 receiver key confirmation failed");
        assert_eq!(peer.sent.len(), CT + SIG, "no private record before confirmation of the new encapsulation");
        assert_ne!(&peer.sent[..CT], &first[..CT], "retry uses fresh encapsulation randomness even for a replayed offer");
    }
    #[test]
    fn mismatched_context_keys_and_confirmation_withhold_private_fields() {
        for (seq, flip, wrong) in [(1, None, false), (0, None, true), (0, Some(PK), false), (0, Some(PK + SIG), false)] {
            let (sent, received, wire, _) = exchange(seq, None, flip, wrong, false);
            assert!(!sent && !received);
            assert!(wire.len() <= CT + SIG);
        }
        for offset in [0, CT, CT + SIG, CT + SIG + 132] {
            let (_, received, _, _) = exchange(0, Some(offset), None, false, false);
            assert!(!received);
        }
    }
    #[test]
    fn sender_waits_for_authenticated_acceptance() {
        let (sent, received, _, reply) = exchange(0, None, None, false, true);
        assert!(!sent && !received);
        assert_eq!(reply.len(), PK + SIG + CONFIRM);
        let (sent, received, _, _) = exchange(0, None, Some(PK + SIG + CONFIRM), false, false);
        assert!(!sent && received);
    }

    #[test]
    fn common_channel_authenticates_only_the_common_duty_domain() {
        let record = || Record::new([53; 64], 0, 0, 1, Phase::Dealer, 0, 1).unwrap();
        let fields = [17; 4 * 66];
        for (common_sender, common_receiver) in [(true, true), (true, false), (false, true)] {
            let (mut a, mut b) = UnixStream::pair().unwrap();
            let sender = ml_dsa_87::generate_key_pair([1; 32]);
            let receiver = ml_dsa_87::generate_key_pair([2; 32]);
            let sender_pub = sender.verification_key.clone();
            let receiver_pub = receiver.verification_key.clone();
            let peer = thread::spawn(move || {
                let check = |body: &[u8]| if body == fields { Ok(()) } else { Err(invalid("unexpected fields")) };
                if common_receiver {
                    record().receive_common(&mut b, &receiver, &sender_pub, check)
                } else {
                    record().receive(&mut b, &receiver, &sender_pub, check)
                }
            });
            let sent = if common_sender {
                record().send_common(&mut a, &sender, &receiver_pub, &fields)
            } else {
                record().send(&mut a, &sender, &receiver_pub, &fields)
            };
            drop(a);
            let expected = common_sender && common_receiver;
            assert_eq!(sent.is_ok(), expected);
            assert_eq!(peer.join().unwrap().is_ok(), expected);
        }
    }

    #[test]
    fn context_encoding_binds_direction_phase_and_field_count() {
        let s = MLDSA87VerificationKey::new([17; MLDSA87VerificationKey::len()]);
        let r = MLDSA87VerificationKey::new([34; MLDSA87VerificationKey::len()]);
        let hash = Record::new([7; 64], 2, 0, 1, Phase::CrossCheck, 0, 1).unwrap().context(s.as_slice(), r.as_slice());
        // Independently reproduced by test-vectors/context_reference.py from
        // the unchanged 5392-byte preimage. The former e7f7b189... vector used
        // 1952-byte ML-DSA-65 keys; this fixture already used ML-DSA-87 (2592).
        assert_eq!(
            hash,
            [
                68, 19, 35, 198, 52, 38, 117, 236, 15, 68, 116, 241, 182, 188, 193, 175, 118, 43, 208, 6, 44, 22, 148, 62, 126, 196,
                61, 154, 247, 28, 5, 155, 213, 189, 152, 158, 178, 1, 244, 187, 243, 196, 65, 98, 108, 54, 22, 0, 76, 210, 148, 33,
                109, 184, 252, 2, 238, 42, 108, 123, 225, 158, 213, 134
            ]
        );
        assert_ne!(Record::new([7; 64], 2, 1, 0, Phase::CrossCheck, 0, 1).unwrap().context(r.as_slice(), s.as_slice()), hash);
        assert!(Record::new([7; 64], 2, 0, 1, Phase::Dealer, 0, 1).is_err());
        assert!(Record::new([7; 64], 2, 2, 1, Phase::Dealer, 0, usize::MAX).is_err());
    }
    #[test]
    fn process_peers_exchange_private_dealer_fields() {
        use std::net::{TcpListener, TcpStream};
        use std::process::{Command, Stdio};
        const CHILD: &str = "MISAKA_TB1_CHANNEL_TEST_ADDR";
        let record = Record::new([47; 64], 0, 0, 1, Phase::Dealer, 0, 1).unwrap();
        let fields = [39; 4 * 66];
        let timeout = Some(Duration::from_secs(5));
        if let Some(addr) = std::env::var_os(CHILD) {
            let mut socket = TcpStream::connect(addr.to_str().unwrap()).unwrap();
            socket.set_read_timeout(timeout).unwrap();
            socket.set_write_timeout(timeout).unwrap();
            let recipient = ml_dsa_87::generate_key_pair([4; 32]);
            let sender = ml_dsa_87::generate_key_pair([3; 32]).verification_key;
            record
                .receive(&mut socket, &recipient, &sender, |body| {
                    if body == fields { Ok(()) } else { Err(invalid("test dealer fields differ")) }
                })
                .unwrap();
            return;
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::process_peers_exchange_private_dealer_fields"])
            .env(CHILD, listener.local_addr().unwrap().to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        let mut socket = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < Duration::from_secs(5) => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("channel test peer: {e}")
                }
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(timeout).unwrap();
        socket.set_write_timeout(timeout).unwrap();
        let sender = ml_dsa_87::generate_key_pair([3; 32]);
        let recipient = ml_dsa_87::generate_key_pair([4; 32]).verification_key;
        let sent = record.send(&mut socket, &sender, &recipient, &fields);
        drop(socket);
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "sender: {sent:?}, peer: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        sent.unwrap();
    }
}
