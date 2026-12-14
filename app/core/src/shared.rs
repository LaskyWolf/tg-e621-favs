//! Small pieces of shared state the engine uses in many places.
use std::hash::Hash;
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock};

use indexmap::IndexMap;

use crate::outcomes::AutoRule;

/// A lock that stays usable when a task panicked while holding it: the engine's state is plain data, and a stuck page
/// is worse than a half-finished update.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forgets the oldest entries past `size`, so thumbnails can't fill the memory.
#[derive(Debug)]
pub struct Limited<K, V> {
    size: usize,
    entries: IndexMap<K, V>,
}

impl<K: Hash + Eq, V> Limited<K, V> {
    pub fn new(size: usize) -> Self {
        Self { size, entries: IndexMap::new() }
    }

    pub fn insert(&mut self, key: K, value: V) {
        self.entries.insert(key, value);
        if self.entries.len() > self.size {
            self.entries.shift_remove_index(0);
        }
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.keys()
    }
}

/// The automatic-favorite rule in force, which the page can change while a check runs.
#[derive(Debug, Default)]
pub struct Rule(RwLock<AutoRule>);

impl Rule {
    pub fn new(rule: AutoRule) -> Self {
        Self(RwLock::new(rule))
    }

    pub fn get(&self) -> AutoRule {
        *self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(&self, rule: AutoRule) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = rule;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_entries_go_first_past_the_size() {
        let mut cache = Limited::new(2);
        for key in ["a", "b", "c"] {
            cache.insert(key, key);
        }
        assert_eq!(cache.keys().copied().collect::<Vec<_>>(), ["b", "c"]);
    }
}
