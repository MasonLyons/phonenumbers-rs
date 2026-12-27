//! A lock-free, insert-only cache from `'static` addresses to values built
//! on first use and kept for the life of the process.
//!
//! Engine caches are keyed by things that never move or die: `'static`
//! metadata patterns, format lists and region metadata. Their addresses
//! identify them, so a lookup is a multiply, an atomic load and a compare:
//! no lock, no thread-local access, no `RefCell` and no hashing of text.
//! Entries are never removed, and the values are immutable, so readers on
//! any number of threads share them without writing to shared memory.
//!
//! The slots are an open-addressed table of pointers to leaked entries. A
//! table more than half full sends new keys to an overflow map behind a
//! mutex: still correct, only slower, and out of reach of the metadata
//! (the tables are sized well above the number of keys it has).

use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::engine::FxHasher;

type Entry<T> = (u128, T);

pub(crate) struct StaticCache<T: 'static, const N: usize> {
    slots: [AtomicPtr<Entry<T>>; N],
    /// Number of filled slots; only changed under `overflow`'s lock.
    filled: AtomicUsize,
    /// Keys that found the table at its load limit; also the lock that
    /// serialises inserts.
    overflow: Mutex<HashMap<u128, &'static T, BuildHasherDefault<FxHasher>>>,
}

impl<T: Send + Sync + 'static, const N: usize> StaticCache<T, N> {
    const MASK: usize = {
        assert!(N.is_power_of_two() && N >= 2);
        N - 1
    };

    pub(crate) const fn new() -> Self {
        Self {
            slots: [const { AtomicPtr::new(ptr::null_mut()) }; N],
            filled: AtomicUsize::new(0),
            overflow: Mutex::new(HashMap::with_hasher(BuildHasherDefault::new())),
        }
    }

    #[inline]
    fn home(key: u128) -> usize {
        let folded = (key as u64) ^ ((key >> 64) as u64).rotate_left(29);
        let h = folded.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        // The high bits of the product mix in every bit of the key.
        (h >> 32) as usize & Self::MASK
    }

    /// The value for `key`, built by `build` the first time any thread asks
    /// for it. `build` runs without any lock held (so it may use other
    /// caches, this one included); if two threads race to build the same
    /// key, one result is kept and the other dropped.
    #[inline]
    pub(crate) fn get_or_insert_with(
        &'static self,
        key: u128,
        build: impl FnOnce() -> T,
    ) -> &'static T {
        let mut i = Self::home(key);
        for _ in 0..N {
            let p = self.slots[i].load(Ordering::Acquire);
            if p.is_null() {
                break;
            }
            // SAFETY: non-null slots point to leaked, never-freed entries.
            let entry: &'static Entry<T> = unsafe { &*p };
            if entry.0 == key {
                return &entry.1;
            }
            i = (i + 1) & Self::MASK;
        }
        self.slow(key, build)
    }

    #[cold]
    #[inline(never)]
    fn slow(&'static self, key: u128, build: impl FnOnce() -> T) -> &'static T {
        if let Some(found) = self.find_locked(key) {
            return found;
        }
        let value = build();
        let mut overflow = self.overflow.lock().unwrap_or_else(|e| e.into_inner());
        // Another thread may have inserted it while we were building.
        if let Some(&found) = overflow.get(&key) {
            return found;
        }
        let mut i = Self::home(key);
        loop {
            let p = self.slots[i].load(Ordering::Acquire);
            if p.is_null() {
                break;
            }
            // SAFETY: as above.
            let entry: &'static Entry<T> = unsafe { &*p };
            if entry.0 == key {
                return &entry.1;
            }
            i = (i + 1) & Self::MASK;
        }
        if self.filled.load(Ordering::Relaxed) < N / 2 {
            let entry: &'static Entry<T> = Box::leak(Box::new((key, value)));
            self.slots[i].store(ptr::from_ref(entry).cast_mut(), Ordering::Release);
            self.filled.fetch_add(1, Ordering::Relaxed);
            &entry.1
        } else {
            let value: &'static T = Box::leak(Box::new(value));
            overflow.insert(key, value);
            value
        }
    }

    /// Looks `key` up in the overflow map (taking its lock), if the table
    /// has reached its load limit.
    fn find_locked(&self, key: u128) -> Option<&'static T> {
        if self.filled.load(Ordering::Relaxed) < N / 2 {
            return None;
        }
        let overflow = self.overflow.lock().unwrap_or_else(|e| e.into_inner());
        overflow.get(&key).copied()
    }
}

/// A key for a `'static` string (or slice) and a small tag: its address,
/// its length and the tag, packed into 128 bits. A `'static` value is never
/// freed or moved, so its address identifies its contents for the life of
/// the process.
#[inline]
pub(crate) fn key_of(addr: *const u8, len: usize, tag: usize) -> u128 {
    debug_assert!(tag < 4);
    // Addresses and lengths fit in 64 bits each; the tag goes in the top
    // bits, above any length a slice can have.
    (addr as usize as u128) | ((len as u128) << 64) | ((tag as u128) << 126)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_once_and_overflows() {
        static CACHE: StaticCache<usize, 8> = StaticCache::new();
        let keys: Vec<u128> = (0..40u128).map(|k| k * 0x1_0000_0001).collect();
        let mut builds = 0;
        for &k in &keys {
            let v = *CACHE.get_or_insert_with(k, || {
                builds += 1;
                k as usize
            });
            assert_eq!(v, k as usize);
        }
        assert_eq!(builds, keys.len());
        // Every key is found again without rebuilding, in the table and in
        // the overflow map alike.
        for &k in &keys {
            let v = *CACHE.get_or_insert_with(k, || panic!("rebuilt {k}"));
            assert_eq!(v, k as usize);
        }
        assert_eq!(CACHE.filled.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn concurrent_inserts_agree() {
        static CACHE: StaticCache<u128, 256> = StaticCache::new();
        let seen: Vec<Vec<usize>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        (0..100u128)
                            .map(|k| ptr::from_ref(CACHE.get_or_insert_with(k, || k)) as usize)
                            .collect()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        // Every thread got the same entry for each key.
        for other in &seen[1..] {
            assert_eq!(other, &seen[0]);
        }
    }
}
