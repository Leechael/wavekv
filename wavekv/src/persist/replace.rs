//! How a file gets new content without a moment at which a crash leaves neither the old nor the new.
//!
//! `formal/rattle` proves that no step comes before the one that it needs. Its contracts have
//! to change with this file.

use super::{Replacement, Saved, Snapshot};

pub(crate) fn replace<F: Replacement>(file: &mut F) -> Result<(), F::Error> {
    file.write()?;
    file.sync()?;
    file.set_aside()?;
    file.publish()?;
    file.settle()
}

/// Write a snapshot. The result allows to cut the log.
pub(crate) fn save<S: Snapshot>(snapshot: &mut S) -> Result<Saved, S::Error> {
    replace(snapshot)?;
    Ok(Saved(()))
}
