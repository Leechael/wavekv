//! The order in which an op reaches the log, the memory and a snapshot.
//!
//! The types make a wrong order hard to write. Only an op that the log has taken is
//! [`Logged`], and only a `Logged` op is applied. Only a snapshot that is on disk under its name
//! gives a [`Saved`], and the log is cut only in exchange for one.
//!
//! The two files below decide the order, and do nothing to a file themselves. What they
//! rely on are the promises of the traits here, which `WriteAheadLog` and `PendingSnapshot` have to keep.

mod journal;
mod replace;

pub(crate) use self::replace::{replace, save};
use crate::ops::StateOp;

/// The write-ahead log, as far as the order needs it.
pub(crate) trait Log {
    type Error;

    /// The ops that the log holds, oldest first.
    fn read(&self) -> Result<Vec<StateOp>, Self::Error>;

    /// Add `ops` behind those that the log holds. They survive the end of the process.
    fn append(&mut self, ops: &[StateOp]) -> Result<(), Self::Error>;

    /// What was appended survives the loss of the machine, too.
    fn sync(&mut self) -> Result<(), Self::Error>;

    /// Hold `ops` and nothing else, and be synced. After an error the log holds either these
    /// or what it held before.
    fn replace(&mut self, ops: &[StateOp], saved: Saved) -> Result<(), Self::Error>;
}

/// New content for a file that has to be there, whole, whenever the machine stops.
pub(crate) trait Replacement {
    type Error;

    /// Write the new content to a temporary file.
    fn write(&mut self) -> Result<(), Self::Error>;

    /// Force the temporary file to disk.
    fn sync(&mut self) -> Result<(), Self::Error>;

    /// Let go of the old file. Its content stays until `publish`, if under another name.
    fn set_aside(&mut self) -> Result<(), Self::Error>;

    /// Give the temporary file its real name.
    fn publish(&mut self) -> Result<(), Self::Error>;

    /// Force the folder to disk, and with it the new name.
    fn settle(&mut self) -> Result<(), Self::Error>;
}

/// A replacement after which the log isn't needed anymore.
pub(crate) trait Snapshot: Replacement {}

/// The log of a node, and what has to stay in it when the snapshot in flight is done.
pub(crate) struct Journal<L> {
    /// Absent if the node lives in memory only.
    log: Option<L>,
    /// The ops since the snapshot in flight was encoded.
    tail: Option<Vec<StateOp>>,
}

/// Ops that the log has, or that no log is kept for.
#[must_use]
pub(crate) struct Logged(Vec<StateOp>);

/// A snapshot is on disk under its name.
#[must_use]
pub(crate) struct Saved(());

impl<L> Journal<L> {
    pub(crate) fn log(&self) -> Option<&L> {
        self.log.as_ref()
    }

    pub(crate) fn in_flight(&self) -> bool {
        self.tail.is_some()
    }

    #[cfg(test)]
    pub(crate) fn log_mut(&mut self) -> Option<&mut L> {
        self.log.as_mut()
    }
}
