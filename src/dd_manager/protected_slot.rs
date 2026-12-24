//! Heap-pinned Sylvan GC root wrappers for long-lived struct fields.

use std::ptr::NonNull;

use sylvan_sys_prismulti::MTBDD;
use sylvan_sys_prismulti::mtbdd::{Sylvan_mtbdd_protect, Sylvan_mtbdd_unprotect};

use crate::dd_manager::dd;

/// Heap-allocated Sylvan root slot with a stable address across moves.
///
/// Uses `NonNull<MTBDD>` (rather than `Box<MTBDD>`) so moving the wrapper does
/// not assert `noalias` exclusive ownership over memory also referenced by
/// Sylvan's external protection table, and keeps the slot `!Send + !Sync`.
#[derive(Debug)]
pub struct ProtectedSlot {
    slot: NonNull<MTBDD>,
}

impl ProtectedSlot {
    /// Allocates a protected heap slot for one Sylvan node.
    pub fn new(initial: MTBDD) -> Self {
        let raw = Box::into_raw(Box::new(initial));
        unsafe {
            Sylvan_mtbdd_protect(raw);
            Self {
                slot: NonNull::new_unchecked(raw),
            }
        }
    }

    #[inline]
    /// Returns the current node value.
    pub fn get(&self) -> MTBDD {
        unsafe { *self.slot.as_ptr() }
    }

    #[inline]
    /// Updates the node value in place.
    pub fn set(&mut self, value: MTBDD) {
        unsafe {
            *self.slot.as_ptr() = value;
        }
    }

    #[inline]
    /// Replaces the current value and returns the previous node.
    pub fn replace(&mut self, value: MTBDD) -> MTBDD {
        unsafe { std::ptr::replace(self.slot.as_ptr(), value) }
    }

    #[inline]
    /// Returns a raw const pointer to the protected slot.
    pub fn as_ptr(&self) -> *const MTBDD {
        self.slot.as_ptr() as *const MTBDD
    }

    #[inline]
    /// Returns a raw mutable pointer to the protected slot.
    pub fn as_mut_ptr(&mut self) -> *mut MTBDD {
        self.slot.as_ptr()
    }
}

impl Drop for ProtectedSlot {
    fn drop(&mut self) {
        unsafe {
            let ptr = self.slot.as_ptr();
            Sylvan_mtbdd_unprotect(ptr);
            drop(Box::from_raw(ptr));
        }
    }
}

/// Heap-pinned Sylvan-protected root for a [`super::BddNode`].
#[derive(Debug)]
pub struct ProtectedBddSlot {
    slot: ProtectedSlot,
}

impl ProtectedBddSlot {
    /// Creates a protected slot for a BDD node.
    pub fn new(initial: super::BddNode) -> Self {
        Self {
            slot: ProtectedSlot::new(initial.0),
        }
    }

    #[inline]
    /// Returns the current BDD value.
    pub fn get(&self) -> super::BddNode {
        super::BddNode(self.slot.get())
    }

    #[inline]
    /// Updates the BDD value.
    pub fn set(&mut self, value: super::BddNode) {
        self.slot.set(value.0);
    }

    #[inline]
    /// Replaces and returns the previous BDD value.
    pub fn replace(&mut self, value: super::BddNode) -> super::BddNode {
        super::BddNode(self.slot.replace(value.0))
    }
}

/// Heap-pinned Sylvan-protected root for a [`super::VarSet`].
#[derive(Debug)]
pub struct ProtectedVarSetSlot {
    slot: ProtectedSlot,
}

impl ProtectedVarSetSlot {
    /// Creates a protected slot for a variable set.
    pub fn new(initial: super::VarSet) -> Self {
        Self {
            slot: ProtectedSlot::new(initial.0),
        }
    }

    #[inline]
    /// Returns the current variable set.
    pub fn get(&self) -> super::VarSet {
        super::VarSet(self.slot.get())
    }

    #[inline]
    /// Updates the variable set value.
    pub fn set(&mut self, value: super::VarSet) {
        self.slot.set(value.0);
    }

    #[inline]
    /// Replaces and returns the previous variable set.
    pub fn replace(&mut self, value: super::VarSet) -> super::VarSet {
        super::VarSet(self.slot.replace(value.0))
    }
}

impl Default for ProtectedVarSetSlot {
    fn default() -> Self {
        Self::new(dd::var_set_empty())
    }
}

/// Heap-pinned Sylvan-protected root for an [`super::AddNode`].
#[derive(Debug)]
pub struct ProtectedAddSlot {
    slot: ProtectedSlot,
}

impl ProtectedAddSlot {
    /// Creates a protected slot for an ADD node.
    pub fn new(initial: super::AddNode) -> Self {
        Self {
            slot: ProtectedSlot::new(initial.0),
        }
    }

    #[inline]
    /// Returns the current ADD value.
    pub fn get(&self) -> super::AddNode {
        super::AddNode(self.slot.get())
    }

    #[inline]
    /// Updates the ADD value.
    pub fn set(&mut self, value: super::AddNode) {
        self.slot.set(value.0);
    }

    #[inline]
    /// Replaces and returns the previous ADD value.
    pub fn replace(&mut self, value: super::AddNode) -> super::AddNode {
        super::AddNode(self.slot.replace(value.0))
    }
}

impl Default for ProtectedAddSlot {
    fn default() -> Self {
        Self::new(dd::add_zero())
    }
}

/// Heap-pinned Sylvan-protected root for a [`super::BddMap`].
#[derive(Debug)]
pub struct ProtectedMapSlot {
    slot: ProtectedSlot,
}

impl ProtectedMapSlot {
    /// Creates a protected slot for a substitution map.
    pub fn new(initial: super::BddMap) -> Self {
        Self {
            slot: ProtectedSlot::new(initial.0),
        }
    }

    #[inline]
    /// Returns the current substitution map.
    pub fn get(&self) -> super::BddMap {
        super::BddMap(self.slot.get())
    }

    #[inline]
    /// Updates the substitution map value.
    pub fn set(&mut self, value: super::BddMap) {
        self.slot.set(value.0);
    }

    #[inline]
    /// Replaces and returns the previous substitution map.
    pub fn replace(&mut self, value: super::BddMap) -> super::BddMap {
        super::BddMap(self.slot.replace(value.0))
    }
}

impl Default for ProtectedMapSlot {
    fn default() -> Self {
        Self::new(dd::bdd_map_empty())
    }
}
