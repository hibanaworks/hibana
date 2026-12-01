/// Immutable source interval and resident I/O slot for a scoped borrow.
/// A reentry origin is an immutable snapshot, consumed by the actor's commit.
/// The borrow owns no independent protocol progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OperationRegion {
    start: u16,
    end: u16,
    lane: u16,
    mask: u16,
    reentry: crate::global::const_dsl::ScopeId,
    // A resident retirement may hold two regions. Byte storage preserves all
    // epoch bits without imposing eight-byte alignment on each 18-byte region.
    reentry_epoch: [u8; 8],
}

impl OperationRegion {
    pub(crate) const WHOLE: Self = Self {
        start: 0,
        end: u16::MAX,
        lane: 256,
        mask: u16::MAX,
        reentry: crate::global::const_dsl::ScopeId::none(),
        reentry_epoch: [0; 8],
    };

    pub(crate) fn parallel(start: usize, end: usize, lane: usize) -> Option<Self> {
        if start >= end || lane > u8::MAX as usize {
            return None;
        }
        Some(Self {
            start: u16::try_from(start).ok()?,
            end: u16::try_from(end).ok()?,
            lane: lane as u16,
            mask: u16::MAX,
            reentry: crate::global::const_dsl::ScopeId::none(),
            reentry_epoch: [0; 8],
        })
    }

    pub(crate) fn bind_reentry(
        &mut self,
        origin: Option<(crate::global::const_dsl::ScopeId, u64)>,
    ) {
        if let Some((scope, epoch)) = origin {
            self.reentry = scope;
            self.reentry_epoch = epoch.to_ne_bytes();
        }
    }

    pub(crate) fn reentry(self) -> Option<(crate::global::const_dsl::ScopeId, u64)> {
        (!self.reentry.is_none()).then_some((self.reentry, u64::from_ne_bytes(self.reentry_epoch)))
    }

    pub(crate) fn bind_mask(&mut self, mask: u16) {
        if self.is_whole() || mask == u16::MAX {
            crate::invariant();
        }
        self.mask = mask;
    }

    pub(crate) fn mask(self) -> u16 {
        if self.is_whole() || self.mask == u16::MAX {
            crate::invariant();
        }
        self.mask
    }

    pub(crate) const fn is_whole(self) -> bool {
        self.lane == 256
    }

    pub(crate) const fn lane(self, primary: usize) -> usize {
        if self.is_whole() {
            primary
        } else {
            self.lane as usize
        }
    }

    pub(crate) const fn contains(self, source: usize) -> bool {
        self.start as usize <= source && source < self.end as usize
    }

    pub(crate) fn bounds(self) -> core::ops::Range<usize> {
        usize::from(self.start)..usize::from(self.end)
    }
}
