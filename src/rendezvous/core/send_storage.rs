//! Pending transport frames own exact byte snapshots in the caller's slab.
//!
//! Each nonempty packet occupies a disjoint interval with two unaligned u32
//! header words (next record and payload length). The sole token unlinks the
//! interval on destruction. No pointers into a moving endpoint or future are
//! retained, and no application or transport callback runs during allocation
//! or release.

use core::{cell::Cell, ops::Range};

const END: u32 = u32::MAX;
const HEADER: usize = 2 * size_of::<u32>();

pub(super) struct SendStorage {
    pub(super) base: *mut u8,
    pub(super) len: usize,
    head: Cell<u32>,
}

pub(crate) struct StoredSendFrame<'a> {
    store: &'a SendStorage,
    offset: u32,
}

pub(crate) struct SendScratch<'a, 'lease> {
    pub(super) store: &'a SendStorage,
    pub(crate) bytes: &'lease mut [u8],
}

impl<'a> SendScratch<'a, '_> {
    pub(crate) fn park(self, used: usize) -> Option<StoredSendFrame<'a>> {
        self.store.park(self.bytes, used)
    }
}

impl SendStorage {
    pub(super) fn new(base: *mut u8, len: usize) -> Self {
        Self {
            base,
            len,
            head: Cell::new(END),
        }
    }

    fn word(&self, at: usize) -> u32 {
        // SAFETY: only a live linked record is inspected, and the two header
        // words are outside every payload and every borrowable scratch span.
        unsafe { self.base.add(at).cast::<u32>().read_unaligned() }
    }

    fn set_link(&self, at: u32, next: u32) {
        // SAFETY: a live record owns this four-byte link, disjoint from payload.
        unsafe {
            self.base
                .add(at as usize)
                .cast::<u32>()
                .write_unaligned(next)
        }
    }

    fn extent(&self, at: u32) -> Range<usize> {
        let start = at as usize;
        let len = self.word(start + size_of::<u32>()) as usize;
        start..start + HEADER + len
    }

    pub(super) fn is_empty(&self) -> bool {
        self.head.get() == END
    }

    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let mut next = self.head.get();
        core::iter::from_fn(move || {
            if next == END {
                return None;
            }
            let at = next;
            next = self.word(at as usize);
            Some(self.extent(at))
        })
    }

    fn park<'a>(&'a self, scratch: &mut [u8], used: usize) -> Option<StoredSendFrame<'a>> {
        let scratch_offset = scratch.as_ptr().addr().checked_sub(self.base.addr())?;
        if scratch_offset.checked_add(scratch.len())? > self.len || used == 0 {
            return None;
        }
        let start = scratch.len().checked_sub(used.checked_add(HEADER)?)?;
        let offset = u32::try_from(scratch_offset.checked_add(start)?).ok()?;
        let len = u32::try_from(used).ok()?;
        if offset == END {
            return None;
        }
        scratch.copy_within(..used, start + HEADER);
        scratch[start..start + 4].copy_from_slice(&self.head.get().to_ne_bytes());
        scratch[start + 4..start + HEADER].copy_from_slice(&len.to_ne_bytes());
        self.head.set(offset);
        Some(StoredSendFrame {
            store: self,
            offset,
        })
    }
}

impl StoredSendFrame<'_> {
    pub(crate) fn bytes(&self) -> &[u8] {
        let span = self.store.extent(self.offset);
        let start = span.start + HEADER;
        // SAFETY: the token keeps its disjoint slab interval linked until Drop.
        // No payload bytes are written while a token owns that interval.
        unsafe { core::slice::from_raw_parts(self.store.base.add(start), span.end - start) }
    }
}

impl Drop for StoredSendFrame<'_> {
    fn drop(&mut self) {
        let mut at = self.store.head.get();
        let mut prev = END;
        while at != self.offset {
            if at == END {
                crate::invariant();
            }
            prev = at;
            at = self.store.word(at as usize);
        }
        let next = self.store.word(at as usize);
        if prev == END {
            self.store.head.set(next);
        } else {
            self.store.set_link(prev, next);
        }
    }
}
