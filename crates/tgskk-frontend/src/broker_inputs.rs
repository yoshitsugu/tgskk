//! Input ownership for authenticated Windows broker clients.

use std::collections::{HashMap, hash_map::Entry};

pub struct KeyActivation {
    pub previous: Option<u64>,
}

pub struct BrokerInputs<T> {
    sessions: HashMap<u64, T>,
    foreground: Option<u64>,
    processed_keys: u64,
}

impl<T> Default for BrokerInputs<T> {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            foreground: None,
            processed_keys: 0,
        }
    }
}

impl<T> BrokerInputs<T> {
    pub fn insert(&mut self, id: u64, value: impl FnOnce() -> T) -> bool {
        match self.sessions.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(value());
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    #[must_use]
    pub fn get(&self, id: u64) -> Option<&T> {
        self.sessions.get(&id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut T> {
        self.sessions.get_mut(&id)
    }

    pub fn remove(&mut self, id: u64) {
        if self.foreground == Some(id) {
            self.foreground = None;
        }
        self.sessions.remove(&id);
    }

    #[must_use]
    pub fn any(&self, predicate: impl FnMut(&T) -> bool) -> bool {
        self.sessions.values().any(predicate)
    }

    pub fn key(&mut self, id: u64) -> Option<KeyActivation> {
        if !self.sessions.contains_key(&id) {
            return None;
        }
        self.processed_keys = self.processed_keys.wrapping_add(1);
        let previous = self
            .foreground
            .replace(id)
            .filter(|previous| *previous != id);
        Some(KeyActivation { previous })
    }

    #[must_use]
    pub fn processed_keys(&self) -> u64 {
        self.processed_keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_changes_only_for_registered_active_keys() {
        let mut inputs = BrokerInputs::default();
        assert!(inputs.insert(1, || "first"));
        assert!(inputs.insert(2, || "second"));
        assert!(!inputs.insert(2, || unreachable!()));
        assert_eq!(inputs.get_mut(2), Some(&mut "second"));
        assert_eq!(inputs.key(1).unwrap().previous, None);
        assert!(inputs.key(3).is_none());
        assert_eq!(inputs.key(1).unwrap().previous, None);
        assert_eq!(inputs.key(2).unwrap().previous, Some(1));
        assert_eq!(inputs.processed_keys(), 3);

        inputs.remove(1);
        assert_eq!(inputs.key(2).unwrap().previous, None);
        inputs.remove(2);
        assert!(inputs.insert(4, || "next"));
        assert_eq!(inputs.key(4).unwrap().previous, None);
        assert_eq!(inputs.processed_keys(), 5);
    }
}
