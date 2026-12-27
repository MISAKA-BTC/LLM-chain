//! Public KEY02/KEY06 worker custody. A split request is not a signed packet. The private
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
        if !self.terms.public_binding()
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
        self.check_unsigned_public(intent)?;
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
        if !self.terms.public_binding() {
            return Ok(None);
        }
        // Only an explicitly staged local request can re-enter the owner
        // boundary. It cannot be exported as a split custody request.
        if self.pending_owner(index, intent, OwnerMode::Local)?.is_some() {
            return Ok(None);
        }
        let Some(stamp) = bounded_packet(&self.journal.join(self.name(index, "worker-split")), 64)? else {
            self.check_unsigned_public(intent)?;
            return Ok(None);
        };
        let action = intent.action()?;
        if stamp != action.as_byte_slice()
            || !self.split_worker()?
            || bounded_packet(&self.journal.join(self.split_pin()), 64)?.as_deref() != Some(self.id.as_byte_slice())
        {
            return Err(invalid("SigningStateUncertain: separate duty work lost its original binding"));
        }
        let Some(request) = self.public_request_record(index)? else {
            self.check_unsigned_public(intent)?;
            return Ok(None);
        };
        let parsed = intent.public_request(&request)?;
        let body: CommonDutyKeyBinding = borsh::from_slice(parsed.body)?;
        self.check_owner_request(index, intent, &body, &request)?;
        let name = format!("common-role-keys-{}-{}", intent.assignment, intent.seat);
        parsed.check_journal(&self.root.join(name))?;
        let exchange = self.root.join("exchange");
        if !intent.proposal.is_empty() {
            let locator = Intent::schedule_locator(intent.parent_authority);
            let bytes = borsh::to_vec(intent)?;
            match bounded_packet(&exchange.join(&locator), 2048)? {
                Some(existing) if existing != bytes => return Err(invalid("conflicting duty schedule in exchange")),
                Some(_) => (),
                None if publish => retain_once(&exchange, &locator, &bytes)?,
                None => return Ok(None),
            }
        }
        let name = format!("{action}.request");
        match bounded_packet(&exchange.join(&name), request.len())? {
            Some(existing) if existing != request => return Err(invalid("conflicting duty request in exchange")),
            Some(_) => (),
            None if publish => retain_once(&exchange, &name, &request)?,
            // Re-enter the signing boundary to recheck admission before export.
            None => return Ok(None),
        }
        let reply =
            bounded_packet(&exchange.join(format!("{action}.packet")), intent.wire_format().1)?.ok_or(io::ErrorKind::WouldBlock)?;
        if !parsed.matches(&reply) {
            return Err(invalid("separate owner packet differs from retained request"));
        }
        Ok(Some(reply))
    }
}
