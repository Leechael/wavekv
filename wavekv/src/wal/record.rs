//! Where a record of the log ends.
//!
//! `formal/rattle` proves from this file that a record is never taken from behind the end of the
//! log. Its contract has to change with it.

/// The bytes of a record's length field.
const LENGTH: u64 = 4;

/// Where the record at `at` ends, whose length field says `len`. `None` if the file is too
/// short for it, as after a torn write or if the length itself is damaged.
pub(super) fn record_end(at: u64, len: u32, file_len: u64) -> Option<u64> {
    let room = file_len.checked_sub(at)?.checked_sub(LENGTH)?;
    if len as u64 > room {
        return None;
    }
    Some(at + LENGTH + len as u64)
}
