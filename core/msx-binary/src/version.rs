// core/msx-binary/src/version.rs
//! The wire version a scene needs.
//!
//! NOTICE: see docs/format-spec.md, section "Records and versioning".
//!
//! Every file is written as at least `VERSION`. An encoder that writes bytes
//! a reader of an older version would misread calls `require` with the
//! version that introduced them, and `compile` puts the highest of those in
//! the header. The record is per thread and `compile` resets it first, so one
//! compile never sees another's.

use std::cell::Cell;

use crate::header::VERSION;

thread_local! {
    static NEEDED: Cell<u8> = const { Cell::new(VERSION) };
}

/// Starts a record for one compile.
pub(crate) fn begin() {
    NEEDED.with(|n| n.set(VERSION));
}

/// Notes that the bytes being written need at least `version`.
pub(crate) fn require(version: u8) {
    NEEDED.with(|n| n.set(n.get().max(version)));
}

/// The highest version required since `begin`.
pub(crate) fn needed() -> u8 {
    NEEDED.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_requirement_wins_and_begin_resets() {
        begin();
        assert_eq!(needed(), VERSION);
        require(3);
        assert_eq!(needed(), VERSION, "an older requirement keeps the floor");
        require(VERSION + 1);
        require(2);
        assert_eq!(needed(), VERSION + 1);
        begin();
        assert_eq!(needed(), VERSION);
    }
}
