//! mkxp-z's `Disposable`: the flag that says a scene object was disposed, and
//! the registry of every live one, in the order they were made.
//!
//! The engine's `Disposable` base (`runtime/mkxp-z/src/util/disposable.h`) used
//! to keep both itself: a `bool disposed` and an `IntruListLink` into
//! `Graphics`'s intrusive list. This module is that state, and the engine's
//! class is a facade over it — `dispose()` still runs the element's own
//! `releaseResources` and `afterDispose` in C++ frames (they may `throw`, and a
//! Ruby `longjmp` must never cross a Rust frame), but the flag it reads and sets
//! and the list `Graphics::reset` walks are here.
//!
//! Two properties of the old list are kept because the engine depends on them:
//!
//! - **Creation order.** `Graphics::reset` disposes the live disposables in the
//!   order they were created, and a viewport's cascade relies on the same order
//!   for its children (that list is [`crate::scene::Scene`]'s, not this one).
//!   The registry therefore appends and never sorts.
//! - **The record is the identity.** A [`Disposable`] is not `Copy` and its
//!   address is what the engine holds; the registry keeps the address and the
//!   engine object's own address (`owner`), and hands the owners back.

use std::sync::atomic::{AtomicBool, Ordering};

/// One disposable object: what the engine's `Disposable` base was.
///
/// `owner` is the engine object's `Disposable *` subobject — the address the
/// engine casts back, never dereferenced here — and `disposed` is the flag
/// `disposed?` reads and `dispose` sets once `releaseResources` has run.
#[derive(Debug)]
pub struct Disposable {
    owner: usize,
    disposed: AtomicBool,
}

impl Disposable {
    /// A live disposable, owned by the engine object at `owner`.
    pub fn new(owner: usize) -> Self {
        Self {
            owner,
            disposed: AtomicBool::new(false),
        }
    }

    /// The engine object this record belongs to (`Disposable *`).
    pub fn owner(&self) -> usize {
        self.owner
    }

    /// Names the engine object after the record was allocated: a Rust-owned
    /// element's owner is the address of the record that holds it, which only
    /// exists once the box is in place.
    pub fn set_owner(&mut self, owner: usize) {
        self.owner = owner;
    }

    /// Whether it was disposed (`Disposable::isDisposed`).
    ///
    /// An atomic rather than a plain `bool`, because a frame reads it: the
    /// engine disposed under the graphics lock, but a frame's visibility test
    /// (`isVisible`, `nullOrDisposed`) runs without it.
    pub fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }

    /// Marks it disposed: after the engine's `releaseResources`, before its
    /// `afterDispose`, exactly where the flag was set before.
    pub fn mark_disposed(&self) {
        self.disposed.store(true, Ordering::SeqCst);
    }
}

/// One entry: the record's address, the engine object it stands for, and how
/// the engine reaches that object ([`crate::element::FACADE`] for a C++ facade's
/// `Disposable` subobject, [`crate::element::HOST`] for a record a Rust class
/// owns).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The [`Disposable`] record's address; its flag is what "live" means.
    pub key: usize,
    /// What the engine is handed: its `Disposable *` or the host's record.
    pub owner: usize,
    /// [`crate::element::FACADE`] or [`crate::element::HOST`].
    pub kind: i32,
}

/// Every live disposable, in the order they were made.
///
/// This is `Graphics`'s `IntruList<Disposable> dispList`, without the intrusive
/// links: the engine registers in the constructor and unregisters in the
/// destructor, and [`Registry::owners`] is what `Graphics::reset` iterates.
/// Disposing is *not* unregistering — a disposed object stays in the list until
/// it is destroyed, as it did before, so a second `dispose()` is still a no-op
/// rather than a missing entry.
#[derive(Debug, Default)]
pub struct Registry {
    entries: Vec<Entry>,
}

impl Registry {
    /// Appends a live disposable. Records are made one at a time from the
    /// engine's own thread, and a key is never registered twice.
    pub fn insert(&mut self, key: usize, owner: usize, kind: i32) {
        debug_assert!(
            !self.entries.iter().any(|entry| entry.key == key),
            "a disposable registered twice"
        );
        self.entries.push(Entry { key, owner, kind });
    }

    /// Forgets a record that is being destroyed. Unknown keys are ignored (a
    /// destructor never fails).
    pub fn remove(&mut self, key: usize) {
        self.entries.retain(|entry| entry.key != key);
    }

    /// The live entries, in creation order: what `Graphics::reset` walks and
    /// `disposables` hands to the engine.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The owners of the live disposables, in creation order.
    pub fn owners(&self) -> Vec<usize> {
        self.entries.iter().map(|entry| entry.owner).collect()
    }

    /// How many are live.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_set_once_and_read_back() {
        let d = Disposable::new(0x1000);
        assert_eq!(d.owner(), 0x1000);
        assert!(!d.is_disposed());
        d.mark_disposed();
        assert!(d.is_disposed());
        // Setting it again changes nothing: a second dispose is a no-op.
        d.mark_disposed();
        assert!(d.is_disposed());
    }

    #[test]
    fn the_registry_keeps_creation_order_across_removals() {
        let mut registry = Registry::default();
        assert!(registry.is_empty());
        registry.insert(0x10, 0x100, crate::element::FACADE);
        registry.insert(0x20, 0x200, crate::element::FACADE);
        registry.insert(0x30, 0x300, crate::element::HOST);
        assert_eq!(registry.owners(), vec![0x100, 0x200, 0x300]);
        assert_eq!(
            registry.entries()[2],
            Entry {
                key: 0x30,
                owner: 0x300,
                kind: crate::element::HOST
            }
        );
        assert_eq!(registry.len(), 3);

        // A destroyed record leaves; the others keep their relative order.
        registry.remove(0x20);
        assert_eq!(registry.owners(), vec![0x100, 0x300]);
        // Removing it again, or one that was never there, is nothing to do.
        registry.remove(0x20);
        registry.remove(0x99);
        assert_eq!(registry.owners(), vec![0x100, 0x300]);

        // A later record is appended, not sorted: it is the newest.
        registry.remove(0x30);
        registry.insert(0x40, 0x400, crate::element::FACADE);
        assert_eq!(registry.owners(), vec![0x100, 0x400]);
        assert_eq!(registry.len(), 2);
    }

    #[test]
    fn a_disposed_record_stays_registered_until_it_is_destroyed() {
        let mut registry = Registry::default();
        let record = Disposable::new(0x10);
        registry.insert(0x10, record.owner(), crate::element::HOST);
        record.mark_disposed();
        // `Graphics::reset` walks the live records, disposed ones included: its
        // `dispose()` early-returns for them, as the intrusive list's loop did.
        assert_eq!(registry.owners(), vec![0x10]);
        registry.remove(0x10);
        assert!(registry.owners().is_empty());
    }
}
