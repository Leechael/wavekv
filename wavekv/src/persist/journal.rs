//! What the log holds while a node writes, and while a snapshot takes over from it.
//!
//! `formal/rattle` proves from this file that the snapshot and the log together give back all
//! that was applied, as long as the log has lost nothing. Its contracts have to change with it.

use super::{Journal, Log, Logged, Saved};
use crate::ops::StateOp;

impl Logged {
    pub(crate) fn into_ops(self) -> Vec<StateOp> {
        self.0
    }
}

impl<L: Log> Journal<L> {
    pub(crate) fn new(log: Option<L>) -> Self {
        Self { log, tail: None }
    }

    pub(crate) fn read(&self) -> Result<Logged, L::Error> {
        match &self.log {
            Some(log) => Ok(Logged(log.read()?)),
            None => Ok(Logged(Vec::new())),
        }
    }

    /// Append `ops`, and force them to disk unless that is to `defer`.
    ///
    /// Either way they go to the tail of a snapshot in flight: what replaces the log must carry
    /// what the log holds, not what the disk has confirmed.
    pub(crate) fn append(&mut self, ops: Vec<StateOp>, defer: bool) -> Result<Logged, L::Error> {
        if ops.is_empty() {
            return Ok(Logged(ops));
        }
        if let Some(log) = self.log.as_mut() {
            log.append(&ops)?;
            if !defer {
                log.sync()?;
            }
            if let Some(tail) = self.tail.as_mut() {
                tail.extend_from_slice(&ops);
            }
        }
        Ok(Logged(ops))
    }

    pub(crate) fn sync(&mut self) -> Result<(), L::Error> {
        match self.log.as_mut() {
            Some(log) => log.sync(),
            None => Ok(()),
        }
    }

    /// Start to collect the tail of a snapshot that was encoded just now. Refused while another
    /// one is in flight, whose tail would be lost.
    pub(crate) fn begin(&mut self) -> bool {
        if self.tail.is_some() {
            return false;
        }
        if self.log.is_some() {
            self.tail = Some(Vec::new());
        }
        true
    }

    /// Cut the log down to the tail if the snapshot was saved, and leave it alone if not.
    pub(crate) fn finish(&mut self, saved: Option<Saved>) -> Result<(), L::Error> {
        let tail = self.tail.take();
        match (self.log.as_mut(), tail, saved) {
            (Some(log), Some(tail), Some(saved)) => log.replace(&tail, saved),
            _ => Ok(()),
        }
    }
}
