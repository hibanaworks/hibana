//! Deferred destruction shares the actor's one cursor borrow. Queue links live
//! in its existing operation slots; no borrow can disappear during an I/O call.

use super::{
    OperationKernel, OperationRetirement, ResidentActor, ResidentOperation, ResidentView,
    Transport, public_types::RetiredOperation,
};
use crate::endpoint::carrier::{OperationRegion, WaiterTransfer};

use core::{cell::Cell, ptr::NonNull};

type QueueHead<'r> = Cell<Option<NonNull<ResidentOperation<'r>>>>;

fn containing(a: OperationRegion, b: OperationRegion) -> OperationRegion {
    let left = a.bounds();
    let right = b.bounds();
    if right.start <= left.start && left.end <= right.end {
        b
    } else if left.start <= right.start && right.end <= left.end {
        a
    } else {
        crate::invariant()
    }
}

impl RetiredOperation {
    fn single(role: u8, region: OperationRegion, kind: OperationRetirement) -> Self {
        Self {
            role,
            region,
            kind,
            finish_after_release: None,
        }
    }

    fn add(mut self, role: u8, region: OperationRegion, kind: OperationRetirement) -> Self {
        use OperationRetirement::{Parallel, Release};
        if role != self.role {
            crate::invariant();
        }
        // Nested fragments share a first-lane slot. Only endings of nested
        // fragments absorb one another. A future's ordinary cleanup is a
        // separate obligation, even when the containing fragment is complete.
        match (self.kind, kind) {
            (Parallel, Parallel) | (Release, Release) => {
                self.region = containing(self.region, region);
            }
            (Parallel, Release) => {
                self.finish_after_release = Some(self.region);
                self.region = region;
                self.kind = Release;
            }
            (Release, Parallel) => {
                self.finish_after_release = Some(match self.finish_after_release {
                    None => region,
                    Some(outer) => containing(outer, region),
                });
            }
        }
        if let Some(outer) = self.finish_after_release {
            let child = self.region.bounds();
            let parent = outer.bounds();
            if !(parent.start <= child.start && child.end <= parent.end) {
                crate::invariant();
            }
        }
        self
    }
}

impl<'r> ResidentOperation<'r> {
    fn enqueue(
        &self,
        head: &QueueHead<'r>,
        role: u8,
        region: OperationRegion,
        kind: OperationRetirement,
    ) {
        if let Some(previous) = self.retired.get() {
            self.retired.set(Some(previous.add(role, region, kind)));
        } else {
            self.retired
                .set(Some(RetiredOperation::single(role, region, kind)));
            self.retired_next
                .set(head.replace(Some(NonNull::from(self))));
        }
    }

    fn unlink<'a>(
        &'a self,
        head: &'a QueueHead<'r>,
        record: RetiredOperation,
    ) -> FinishAfterRelease<'a, 'r> {
        head.set(self.retired_next.take());
        self.retired.set(None);
        FinishAfterRelease {
            head,
            slot: self,
            role: record.role,
            region: record.finish_after_release,
        }
    }
}

// Keep the unfinished parent off the queue while cleanup has this slot
// mutably borrowed. A callback may reconcile other slots or unwind. In either
// case the next drain must still check completion of the parent fragment.
struct FinishAfterRelease<'a, 'r> {
    head: &'a QueueHead<'r>,
    slot: &'a ResidentOperation<'r>,
    role: u8,
    region: Option<OperationRegion>,
}

impl Drop for FinishAfterRelease<'_, '_> {
    fn drop(&mut self) {
        if let Some(region) = self.region {
            self.slot
                .enqueue(self.head, self.role, region, OperationRetirement::Parallel);
        }
    }
}

impl<'r, T: Transport + 'r> ResidentActor<'r, T> {
    pub(crate) fn defer_operation(
        &self,
        view: &ResidentView<'r, T>,
        region: OperationRegion,
        kind: OperationRetirement,
    ) {
        if (region.is_whole() && kind == OperationRetirement::Parallel)
            || view.public_header.actor() != core::ptr::NonNull::from(&self.public_header)
        {
            crate::invariant();
        }
        let operation = crate::invariant_some(view.operation(region.lane(view.primary_lane)));
        operation.enqueue(
            &self.context.retired_operations,
            view.public_header.role(),
            region,
            kind,
        );
    }

    pub(crate) fn drain_retirements(&self) -> bool {
        loop {
            if let Some(ptr) = self.context.retired_operations.get() {
                // SAFETY: only pinned operation slots in this actor are queued.
                let operation = unsafe { ptr.as_ref() };
                let retired = crate::invariant_some(operation.retired.get());
                let view = crate::invariant_some(self.views.get(retired.role));
                let mut waiters = WaiterTransfer::empty();
                let Some(()) = self.try_with_kernel(view, retired.region, |kernel| {
                    let _finish = operation.unlink(&self.context.retired_operations, retired);
                    kernel.finish_retired_operation(retired.kind, &mut waiters);
                }) else {
                    return false;
                };
                drop(waiters);
            } else if let Some(ptr) = self.context.retired_views.get() {
                // SAFETY: retirement enqueues only pinned records in this actor.
                let view = unsafe { ptr.as_ref() };
                let mut waiters = WaiterTransfer::empty();
                let Some(()) = self.try_with_kernel(view, OperationRegion::WHOLE, |kernel| {
                    self.context.retired_views.set(view.retired_next.take());
                    kernel.clear_endpoint_waiter(&mut waiters);
                    kernel.retire_view();
                }) else {
                    return false;
                };
                drop(waiters);
            } else {
                return true;
            }
        }
    }
}

impl<'r, T: Transport + 'r> OperationKernel<'_, 'r, T> {
    fn finish_retired_operation(
        &mut self,
        kind: OperationRetirement,
        waiters: &mut WaiterTransfer,
    ) {
        match kind {
            OperationRetirement::Release => self.release_public_operation(waiters),
            OperationRetirement::Parallel => self.finish_parallel(waiters),
        }
    }

    /// An external callback can destroy another borrow while this kernel owns
    /// the cursor. Reborrow only the affected I/O; never acquire another cursor
    /// or reconstruct a shared reference over a protected actor Drop.
    pub(crate) fn reconcile_retirements(&mut self) -> bool {
        let mut reconciled = false;
        loop {
            if let Some(ptr) = self.context.retired_operations.get() {
                // SAFETY: the queue contains this actor's pinned operation slots.
                let operation = unsafe { ptr.as_ref() };
                let retired = crate::invariant_some(operation.retired.get());
                let view = crate::invariant_some(self.views.get(retired.role));
                if core::ptr::eq(operation.state.get(), self.operation) {
                    crate::invariant();
                }
                let mut waiters = WaiterTransfer::empty();
                let finish = operation.unlink(&self.context.retired_operations, retired);
                {
                    let io = if core::ptr::eq(&view.public_header, self.public_header) {
                        &mut *self.io
                    } else {
                        // SAFETY: this is a different view; the common cursor
                        // borrow excludes any other mutable kernel entry.
                        unsafe { &mut *view.io.get() }
                    };
                    let mut sibling = OperationKernel {
                        public_header: &view.public_header,
                        waiter: &operation.waiter,
                        context: self.context,
                        progress: self.progress,
                        io,
                        // SAFETY: the queued operation is distinct from the
                        // current one, under the common cursor borrow.
                        operation: unsafe { &mut *operation.state.get() },
                        operations: view.operations.as_slice(),
                        lanes: &view.lanes,
                        views: self.views,
                        region: retired.region,
                        held: self.held,
                    };
                    sibling.finish_retired_operation(retired.kind, &mut waiters);
                }
                drop(finish);
                drop(waiters);
            } else if let Some(ptr) = self.context.retired_views.get() {
                // SAFETY: only this actor's pinned view records enter this queue.
                let view = unsafe { ptr.as_ref() };
                if view.public_header.actor() != self.public_header.actor()
                    || core::ptr::eq(&view.public_header, self.public_header)
                {
                    crate::invariant();
                }
                self.context.retired_views.set(view.retired_next.take());
                let mut waiters = WaiterTransfer::empty();
                {
                    let operation = view.primary_operation();
                    let mut sibling = OperationKernel {
                        public_header: &view.public_header,
                        waiter: &operation.waiter,
                        context: self.context,
                        progress: self.progress,
                        // SAFETY: the retired view is disjoint from this view.
                        io: unsafe { &mut *view.io.get() },
                        // SAFETY: this is a distinct view's operation cell;
                        // the common cursor borrow is retained.
                        operation: unsafe { &mut *operation.state.get() },
                        operations: view.operations.as_slice(),
                        lanes: &view.lanes,
                        views: self.views,
                        region: OperationRegion::WHOLE,
                        held: None,
                    };
                    sibling.clear_endpoint_waiter(&mut waiters);
                    sibling.retire_view();
                }
                drop(waiters);
            } else {
                return reconciled;
            }
            reconciled = true;
        }
    }
}

#[cfg(all(test, hibana_repo_tests))]
mod tests {
    use super::*;

    #[test]
    fn a_nested_finish_survives_unwind_and_callback_insertions() {
        let slot = ResidentOperation::new();
        let sibling = ResidentOperation::new();
        let head = Cell::new(None);
        let child = OperationRegion::parallel(3, 5, 1).unwrap();
        let parent = OperationRegion::parallel(2, 8, 1).unwrap();
        let outer = OperationRegion::parallel(1, 9, 1).unwrap();
        let other = OperationRegion::parallel(10, 12, 2).unwrap();
        slot.enqueue(&head, 0, child, OperationRetirement::Release);
        slot.enqueue(&head, 0, parent, OperationRetirement::Parallel);
        let record = slot.retired.get().unwrap();
        assert!(record.kind == OperationRetirement::Release);
        assert_eq!(record.region, child);

        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _pending = slot.unlink(&head, record);
            assert!(head.get().is_none());
            sibling.enqueue(&head, 0, other, OperationRetirement::Parallel);
            slot.enqueue(&head, 0, outer, OperationRetirement::Parallel);
            panic!("simulated cleanup callback unwind");
        }));
        assert!(unwound.is_err());
        assert_eq!(head.get(), Some(NonNull::from(&slot)));
        let next = slot.retired.get().unwrap();
        assert!(next.kind == OperationRetirement::Parallel);
        assert_eq!(next.region, outer);
        assert!(next.finish_after_release.is_none());
        drop(slot.unlink(&head, next));
        assert_eq!(head.get(), Some(NonNull::from(&sibling)));
        drop(sibling.unlink(&head, sibling.retired.get().unwrap()));
        assert!(head.get().is_none());
    }
}
