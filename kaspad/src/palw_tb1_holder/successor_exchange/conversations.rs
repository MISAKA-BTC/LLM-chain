//! One authenticated common-duty conversation per peer. Only the TCP
//! connection and the uncompleted record survive a yield. No selected
//! authority or reference to the live journals survives with them.
use super::{Hash64, TimedStream};
use misaka_palw_remote::tb1_exposure::successor_dealer::common::CommonProgress;
use std::{net::SocketAddr, time::Instant};

pub(super) struct Pending {
    pub tip: Hash64,
    pub address: SocketAddr,
    pub header: [u8; 4],
    pub index: Option<usize>,
    pub written: usize,
    pub stream: TimedStream,
    pub progress: Option<CommonProgress>,
}

#[derive(Default)]
pub(super) struct Conversations {
    lanes: [Option<Box<Pending>>; 4],
    cursor: usize,
}

impl Conversations {
    pub fn busy(&self, peer: usize) -> bool {
        self.lanes[peer].is_some()
    }

    pub fn pending(&self) -> bool {
        self.lanes.iter().any(Option::is_some)
    }

    pub fn pause(&mut self) -> Vec<usize> {
        let now = Instant::now();
        let mut expired = Vec::new();
        for lane in &mut self.lanes {
            if let Some(item) = lane
                && !item.stream.pause_for_history(now)
            {
                // Local work can consume the absolute framing window even
                // when the peer has never exhausted its I/O allowance.
                if let Some(index) = item.index && !item.stream.request_expired(now) {
                    expired.push(index);
                }
                *lane = None;
            }
        }
        expired
    }

    pub fn resume(&mut self) {
        for lane in &mut self.lanes {
            if let Some(item) = lane
                && !item.stream.resume_after_history()
            {
                *lane = None;
            }
        }
    }

    pub fn retain(&mut self, peers: &[SocketAddr; 4], open: &[Option<(u64, u64)>; 3]) {
        for (peer, lane) in self.lanes.iter_mut().enumerate() {
            if let Some(item) = lane
                && (peers[peer] != item.address || open[item.header[0] as usize].is_none())
            {
                *lane = None;
            }
        }
    }

    pub fn put(&mut self, peer: usize, item: Pending) {
        debug_assert!(self.lanes[peer].is_none());
        self.lanes[peer] = Some(Box::new(item));
    }

    pub fn take(&mut self) -> Option<Pending> {
        for _ in 0..self.lanes.len() {
            let peer = self.cursor;
            self.cursor = (peer + 1) % self.lanes.len();
            if let Some(item) = self.lanes[peer].take() {
                return Some(*item);
            }
        }
        None
    }
}
