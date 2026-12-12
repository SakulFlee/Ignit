//! Timeline-ordered recording of the frame's GPU timestamp queries.
//!
//! The renderer reuses one query set for every frame, so an index that is left
//! unwritten resolves to the value an earlier frame stored there. That pairs a
//! begin timestamp from this frame with an end timestamp from another one and
//! produces negative or absurdly large stage durations. [`TimestampWrites`]
//! prevents it by writing every index exactly once per frame, in ascending
//! timeline order, even when an optional pass is skipped for the frame.

use std::ops::Range;

use wgpu::{CommandEncoder, QuerySet};

use crate::timestamp_readback::TS_COUNT;

/// Tracks which timestamp indices have already been written this frame.
#[derive(Debug)]
pub(crate) struct TimestampCursor {
    next: u32,
}

impl TimestampCursor {
    pub(crate) fn new() -> Self {
        Self { next: 0 }
    }

    /// Takes every index up to and including `index` that has not been taken.
    ///
    /// A skipped pass therefore closes its slots at the next recorded point,
    /// which turns them into zero-length stages instead of leaving stale values
    /// behind.
    fn take_until(&mut self, index: u32) -> Range<u32> {
        let start = self.next;
        let end = index.saturating_add(1).min(TS_COUNT).max(start);
        self.next = end;
        start..end
    }

    /// Takes every remaining index.
    fn take_remaining(&mut self) -> Range<u32> {
        let start = self.next;
        self.next = TS_COUNT;
        start..TS_COUNT
    }
}

/// Records a frame's timestamps into the reused query set.
#[derive(Debug)]
pub(crate) struct TimestampWrites<'a> {
    query_set: Option<&'a QuerySet>,
    cursor: TimestampCursor,
}

impl<'a> TimestampWrites<'a> {
    /// Timestamp writes are disabled when `query_set` is `None`.
    pub(crate) fn new(query_set: Option<&'a QuerySet>) -> Self {
        Self {
            query_set,
            cursor: TimestampCursor::new(),
        }
    }

    /// Writes every outstanding query up to and including `index` at the
    /// current point in the encoder.
    pub(crate) fn write_until(&mut self, encoder: &mut CommandEncoder, index: u32) {
        let Some(query_set) = self.query_set else {
            return;
        };

        for query in self.cursor.take_until(index) {
            encoder.write_timestamp(query_set, query);
        }
    }

    /// Writes every query index the frame has not written yet.
    ///
    /// Call this before resolving the query set so no index can carry a value
    /// from a previous frame.
    pub(crate) fn finish(&mut self, encoder: &mut CommandEncoder) {
        let Some(query_set) = self.query_set else {
            return;
        };

        for query in self.cursor.take_remaining() {
            encoder.write_timestamp(query_set, query);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take_all(indices: &[u32]) -> Vec<u32> {
        let mut cursor = TimestampCursor::new();
        let mut taken = Vec::new();
        for &index in indices {
            taken.extend(cursor.take_until(index));
        }
        taken.extend(cursor.take_remaining());
        taken
    }

    #[test]
    fn cursor_writes_every_index_once_in_order() {
        assert_eq!(
            take_all(&[1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 13]),
            (0..TS_COUNT).collect::<Vec<_>>()
        );
    }

    #[test]
    fn cursor_collapses_skipped_stages() {
        let mut cursor = TimestampCursor::new();

        assert_eq!(cursor.take_until(0).collect::<Vec<_>>(), vec![0]);
        // The G-buffer chain was skipped: the model pass closes 3, 4, 5 and 6.
        assert_eq!(
            cursor.take_until(6).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5, 6]
        );
        assert_eq!(cursor.take_until(6).count(), 0, "no index is written twice");
        assert_eq!(
            cursor.take_until(2).count(),
            0,
            "indices cannot go backwards"
        );
    }

    #[test]
    fn cursor_finishes_any_remaining_index() {
        let mut cursor = TimestampCursor::new();

        assert_eq!(cursor.take_until(9).count(), 10);
        assert_eq!(
            cursor.take_remaining().collect::<Vec<_>>(),
            vec![10, 11, 12, 13, 14]
        );
        assert_eq!(cursor.take_remaining().count(), 0);
    }

    #[test]
    fn cursor_ignores_indices_past_the_query_count() {
        let mut cursor = TimestampCursor::new();

        assert_eq!(
            cursor.take_until(u32::MAX).collect::<Vec<_>>(),
            (0..TS_COUNT).collect::<Vec<_>>()
        );
    }
}
