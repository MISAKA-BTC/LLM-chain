//!
//! [`Generator`] Iterator implementation that produces pending transactions.
//!

use crate::result::Result;
use crate::tx::{Generator, PendingTransaction};

pub struct PendingTransactionIterator {
    generator: Generator,
    failed: bool,
}

impl PendingTransactionIterator {
    pub fn new(generator: &Generator) -> Self {
        Self { generator: generator.clone(), failed: false }
    }
}

impl Iterator for PendingTransactionIterator {
    type Item = Result<PendingTransaction>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let next = self.generator.generate_transaction();
        self.failed = next.is_err();
        next.transpose()
    }
}
