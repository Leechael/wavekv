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

#[cfg(test)]
pub(crate) mod crash {
    use super::{Replacement, Snapshot};
    use fs_err as fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    /// Takes the steps of `file`, and after each one keeps a copy of the folder as a crash at that
    /// moment would leave it. What wasn't synced may be lost in a crash, so until then there is a
    /// second copy, in which the new content is cut in half, under whatever name it has by then.
    pub(crate) struct Watched<F> {
        pub(crate) file: F,
        folder: PathBuf,
        tmp_path: PathBuf,
        unsynced: Option<Vec<u8>>,
        pub(crate) left: Vec<TempDir>,
    }

    impl<F> Watched<F> {
        pub(crate) fn new(file: F, folder: &Path, tmp_name: &str) -> Self {
            let mut watched = Self {
                file,
                folder: folder.to_path_buf(),
                tmp_path: folder.join(tmp_name),
                unsynced: None,
                left: Vec::new(),
            };
            watched.keep();
            watched
        }

        fn keep(&mut self) {
            self.left.push(self.copy(None));
            if let Some(content) = &self.unsynced {
                self.left.push(self.copy(Some(content)));
            }
        }

        fn copy(&self, torn: Option<&Vec<u8>>) -> TempDir {
            let to = tempfile::tempdir().unwrap();
            for file in fs::read_dir(&self.folder).unwrap() {
                let file = file.unwrap();
                let mut content = fs::read(file.path()).unwrap();
                if Some(&content) == torn {
                    content.truncate(content.len() / 2);
                }
                fs::write(to.path().join(file.file_name()), content).unwrap();
            }
            to
        }
    }

    impl<F: Replacement> Replacement for Watched<F> {
        type Error = F::Error;

        fn write(&mut self) -> Result<(), F::Error> {
            self.file.write()?;
            self.unsynced = Some(fs::read(&self.tmp_path).unwrap());
            self.keep();
            Ok(())
        }

        fn sync(&mut self) -> Result<(), F::Error> {
            self.file.sync()?;
            self.unsynced = None;
            self.keep();
            Ok(())
        }

        fn set_aside(&mut self) -> Result<(), F::Error> {
            self.file.set_aside()?;
            self.keep();
            Ok(())
        }

        fn publish(&mut self) -> Result<(), F::Error> {
            self.file.publish()?;
            self.keep();
            Ok(())
        }

        fn settle(&mut self) -> Result<(), F::Error> {
            self.file.settle()?;
            self.keep();
            Ok(())
        }
    }

    impl<F: Snapshot> Snapshot for Watched<F> {}
}
