//! One-shot, synchronous callbacks for tests whose actions borrow local endpoints.
use std::{cell::Cell, ptr::NonNull};

#[derive(Clone, Copy)]
struct Armed {
    state: NonNull<()>,
    invoke: unsafe fn(NonNull<()>),
}

#[derive(Default)]
pub(super) struct ScopedAction(Cell<Option<Armed>>);

impl ScopedAction {
    pub(super) fn is_empty(&self) -> bool {
        self.0.get().is_none()
    }

    pub(super) fn during<F: FnOnce(), R>(&self, action: F, body: impl FnOnce() -> R) -> R {
        unsafe fn invoke<F: FnOnce()>(state: NonNull<()>) {
            // SAFETY: during installs this function only for its matching live
            // Option<F>. fire removes the entry before calling it.
            let action = unsafe { &mut *state.cast::<Option<F>>().as_ptr() };
            action.take().expect("callback already consumed")();
        }

        struct Disarm<'a>(&'a Cell<Option<Armed>>);
        impl Drop for Disarm<'_> {
            fn drop(&mut self) {
                self.0.set(None);
            }
        }

        assert!(self.is_empty(), "another callback is already armed");
        let mut local = Some(action);
        self.0.set(Some(Armed {
            state: NonNull::from(&mut local).cast(),
            invoke: invoke::<F>,
        }));
        // The guard is private and drops before local, including on unwind.
        let _disarm = Disarm(&self.0);
        let result = body();
        assert!(self.is_empty(), "registered callback did not run");
        result
    }

    pub(super) fn fire(&self) -> bool {
        if let Some(armed) = self.0.take() {
            // SAFETY: the only writer is during, which holds the typed slot
            // live for body. This handle is thread-local or behind an Rc.
            unsafe { (armed.invoke)(armed.state) };
            true
        } else {
            false
        }
    }
}
