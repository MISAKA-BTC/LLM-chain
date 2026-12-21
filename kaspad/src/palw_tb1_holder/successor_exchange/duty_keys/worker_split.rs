//! v3 worker custody. A split request is not a signed packet. The private
//! journal decides whether a request can be relayed again after a restart.
use super::*;

impl Worker {
    fn split_pin(&self) -> String {
        format!("resident-duty-key-{}.worker-split", self.id)
    }

    pub(super) fn split_worker(&self) -> io::Result<bool> {
        let enabled = bounded_packet(&self.root.join("worker-mode"), 64)?;
        let pin = bounded_packet(&self.journal.join(self.split_pin()), 64)?;
        if enabled.is_none() && pin.is_none() {
            return Ok(false);
        }
        let exchange = self.root.join("exchange");
        if self.terms.version != 3
            || enabled.as_deref() != Some(self.id.as_byte_slice())
            || pin.is_some_and(|v| v != self.id.as_byte_slice())
            || !std::fs::symlink_metadata(&exchange)?.is_dir()
            || bounded_packet(&exchange.join("policy-id"), 64)?.as_deref() != Some(self.id.as_byte_slice())
            || self.root.join("owner-mode").try_exists()?
            || self.root.join("resident-duty-owner-87.seed").try_exists()?
        {
            return Err(invalid("separate duty worker custody, role or policy pin changed"));
        }
        Ok(true)
    }

    pub(super) fn arm_split(&self, index: usize, intent: &Intent) -> io::Result<bool> {
        self.check_unsigned_key02(intent)?;
        let mode = self.name(index, "worker-split");
        if !self.split_worker()? {
            if bounded_packet(&self.journal.join(mode), 64)?.is_some() {
                return Err(invalid("split duty cannot revert to local signing"));
            }
            return Ok(false);
        }
        retain_once(&self.journal, &self.split_pin(), self.id.as_byte_slice())?;
        retain_once(&self.journal, &mode, intent.action()?.as_byte_slice())?;
        Ok(true)
    }

    // None means signing has not started. WouldBlock means the request has
    // already been exported. An incoming response still needs native checks.
    pub(super) fn split_reply(&self, index: usize, intent: &Intent, publish: bool) -> io::Result<Option<Vec<u8>>> {
        if self.terms.version != 3 {
            return Ok(None);
        }
        let Some(stamp) = bounded_packet(&self.journal.join(self.name(index, "worker-split")), 64)? else {
            self.check_unsigned_key02(intent)?;
            return Ok(None);
        };
        let action = intent.action()?;
        if stamp != action.as_byte_slice()
            || !self.split_worker()?
            || bounded_packet(&self.journal.join(self.split_pin()), 64)?.as_deref() != Some(self.id.as_byte_slice())
        {
            return Err(invalid("SigningStateUncertain: separate duty work lost its original binding"));
        }
        let Some(request) = self.key02_request(index)? else {
            self.check_unsigned_key02(intent)?;
            return Ok(None);
        };
        if request.len() != local_keys::COMMON_ROLE_KEY_PROOF_BYTES || !request.starts_with(b"TB1KPF01") {
            return Err(invalid("invalid original worker request"));
        }
        let raw = &request[8..8 + common_keys::BODY_LEN];
        let body: CommonDutyKeyBinding = borsh::from_slice(raw)?;
        self.check_owner_request(index, intent, &body, &request)?;
        let name = format!("common-role-keys-{}-{}", intent.assignment, intent.seat);
        if bounded_packet(&self.root.join(name), common_keys::BODY_LEN)?.as_deref() != Some(raw) {
            return Err(invalid("SigningStateUncertain: worker request lacks its original body"));
        }
        let exchange = self.root.join("exchange");
        let name = format!("{action}.request");
        match bounded_packet(&exchange.join(&name), request.len())? {
            Some(existing) if existing != request => return Err(invalid("conflicting duty request in exchange")),
            Some(_) => (),
            None if publish => retain_once(&exchange, &name, &request)?,
            // Re-enter the signing boundary to recheck admission before export.
            None => return Ok(None),
        }
        let reply =
            bounded_packet(&exchange.join(format!("{action}.packet")), common_keys::PAYLOAD_LEN)?.ok_or(io::ErrorKind::WouldBlock)?;
        if !local_keys::matches_key02_request(&request, &reply) {
            return Err(invalid("separate owner packet differs from retained request"));
        }
        Ok(Some(reply))
    }
}
