//!
//! [`Generator`] async [`Stream`] implementation that produces pending transactions.
//!

use std::pin::Pin;
use std::task::{Context, Poll};

use crate::result::Result;
use crate::tx::{Generator, PendingTransaction};
use futures::Stream;

pub struct PendingTransactionStream {
    generator: Generator,
    failed: bool,
}

impl PendingTransactionStream {
    pub fn new(generator: &Generator) -> Self {
        Self { generator: generator.clone(), failed: false }
    }
}

impl Stream for PendingTransactionStream {
    type Item = Result<PendingTransaction>;
    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.failed {
            return Poll::Ready(None);
        }
        let next = self.generator.generate_transaction();
        self.failed = next.is_err();
        Poll::Ready(next.transpose())
    }
}
