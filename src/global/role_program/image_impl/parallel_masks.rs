//! Construction-only lane summaries for lexical parallel borrows. Rows live
//! after route bitmaps in the same immutable lane-byte column.
use super::{OperationIndex, projection::LocalRows};
use crate::global::const_dsl::{EffList, parallel_arm_ranges_from_enter};

pub(super) const HEADER_BYTES: usize = 6;
const MASK_BYTES: usize = (u8::MAX as usize + 1).div_ceil(8);

pub(super) struct MaskRow {
    view: u8,
    start: u16,
    stop: u16,
    len: u8,
    bits: [u8; MASK_BYTES],
}

impl MaskRow {
    pub(super) const fn len(&self) -> usize {
        HEADER_BYTES + self.len as usize
    }

    pub(super) const fn byte(&self, index: usize) -> u8 {
        match index {
            0 => self.view,
            1 => self.start as u8,
            2 => (self.start >> 8) as u8,
            3 => self.stop as u8,
            4 => (self.stop >> 8) as u8,
            5 => self.len,
            _ => {
                if index >= self.len() {
                    crate::invariant();
                }
                self.bits[index - HEADER_BYTES]
            }
        }
    }
}

/// Compiler iterator workspace. Nothing here is attached to a live session.
pub(super) struct MaskRows {
    arm_cursor: usize,
    range: Option<(usize, usize)>,
    views: [u8; MASK_BYTES],
    lanes: [[u8; MASK_BYTES]; 256],
    lengths: [u8; 256],
}

impl MaskRows {
    pub(super) const fn new() -> Self {
        Self {
            arm_cursor: 0,
            range: None,
            views: [0; MASK_BYTES],
            lanes: [[0; MASK_BYTES]; 256],
            lengths: [0; 256],
        }
    }

    pub(super) const fn next<const E: usize>(
        &mut self,
        effects: &EffList<E>,
        (rows, operations): (LocalRows<'_, E>, &OperationIndex<E>),
    ) -> Option<MaskRow> {
        loop {
            if let Some((start, stop)) = self.range {
                let mut byte = 0;
                while byte < self.views.len() {
                    let pending = self.views[byte];
                    if pending != 0 {
                        let bit = pending.trailing_zeros() as usize;
                        self.views[byte] &= !(1 << bit);
                        let view = byte * 8 + bit;
                        let result = MaskRow {
                            view: view as u8,
                            start: start as u16,
                            stop: stop as u16,
                            len: self.lengths[view],
                            bits: self.lanes[view],
                        };
                        self.lanes[view] = [0; MASK_BYTES];
                        self.lengths[view] = 0;
                        return Some(result);
                    }
                    byte += 1;
                }
                self.range = None;
            }
            let Some((start, stop)) = Self::next_arm(effects, &mut self.arm_cursor) else {
                return None;
            };
            let local = rows.range(effects, start, stop);
            if local.is_absent_or_zero_len() {
                continue;
            }
            self.range = Some((start, stop));
            let mut step = local.start();
            let end = local.end();
            while step < end {
                let key = operations.view_lane_key(step);
                let view = (key >> 8) as usize;
                let lane = key as u8 as usize;
                self.views[view / 8] |= 1 << (view % 8);
                self.lanes[view][lane / 8] |= 1 << (lane % 8);
                let len = (lane / 8 + 1) as u8;
                if len > self.lengths[view] {
                    self.lengths[view] = len;
                }
                step += 1;
            }
        }
    }

    const fn next_arm<const E: usize>(
        effects: &EffList<E>,
        cursor: &mut usize,
    ) -> Option<(usize, usize)> {
        let markers = effects.scope_markers();
        while *cursor / 2 < markers.len() {
            let marker = *cursor / 2;
            let Some((left_start, left_stop, right_start, right_stop)) =
                parallel_arm_ranges_from_enter(markers, marker)
            else {
                *cursor = 2 * (marker + 1);
                continue;
            };
            let (start, stop) = if (*cursor).is_multiple_of(2) {
                (left_start, left_stop)
            } else {
                (right_start, right_stop)
            };
            *cursor += 1;
            if start < stop {
                if stop > effects.len() || stop > u16::MAX as usize {
                    crate::invariant();
                }
                return Some((start, stop));
            }
        }
        None
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(super) const fn next_reference<const E: usize>(
        &mut self,
        effects: &EffList<E>,
        role: u8,
    ) -> Option<MaskRow> {
        while let Some((start, stop)) = Self::next_arm(effects, &mut self.arm_cursor) {
            let mut bits = [0; MASK_BYTES];
            let mut len = 0;
            let mut event = start;
            while event < stop {
                let atom = effects.atom_at(event);
                if atom.from == role || atom.to == role {
                    let lane = atom.lane as usize;
                    bits[lane / 8] |= 1 << (lane % 8);
                    let used = (lane / 8 + 1) as u8;
                    if used > len {
                        len = used;
                    }
                }
                event += 1;
            }
            if len != 0 {
                return Some(MaskRow {
                    view: role,
                    start: start as u16,
                    stop: stop as u16,
                    len,
                    bits,
                });
            }
        }
        None
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(super) const fn reference_byte_len<const E: usize>(
        effects: &EffList<E>,
        role: u8,
    ) -> usize {
        let mut cursor = Self::new();
        let mut bytes = 0;
        while let Some(row) = cursor.next_reference(effects, role) {
            bytes += row.len();
        }
        bytes
    }

    pub(super) const fn byte_len<const E: usize>(
        effects: &EffList<E>,
        (rows, operations): (LocalRows<'_, E>, &OperationIndex<E>),
    ) -> usize {
        let mut cursor = 0;
        let mut bytes = 0;
        while let Some((start, stop)) = Self::next_arm(effects, &mut cursor) {
            let local = rows.range(effects, start, stop);
            if local.is_absent_or_zero_len() {
                continue;
            }
            // The first operation for a view adds its header. Additional
            // operations only increase the byte count if their lane extends it.
            let mut lengths = [0u8; 256];
            let mut step = local.start();
            let end = local.end();
            while step < end {
                let key = operations.view_lane_key(step);
                let length = key as u8 / 8 + 1;
                let previous = &mut lengths[(key >> 8) as usize];
                if length > *previous {
                    if *previous == 0 {
                        bytes += HEADER_BYTES;
                    }
                    bytes += (length - *previous) as usize;
                    *previous = length;
                }
                step += 1;
            }
        }
        bytes
    }
}
