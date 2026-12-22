//! Session undo/redo stack, recent seed history, and host-persisted favorites.

use serde::{Deserialize, Serialize};
use tapiti_core::params::{Params, Size};

const MAX_UNDO: usize = 100;
const MAX_RECENT: usize = 24;
const MAX_FAVORITES: usize = 50;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub size: Size,
    pub seed: u32,
    pub preset: Option<String>,
    pub params: Params,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub name: String,
    pub size: String,
    pub seed: u32,
    #[serde(default)]
    pub preset: Option<String>,
    pub params: Params,
}

#[derive(Debug, Default)]
pub struct HistoryState {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub recent_seeds: Vec<u32>,
    pub favorites: Vec<FavoriteEntry>,
}

impl HistoryState {
    #[must_use]
    pub const fn with_favorites(favorites: Vec<FavoriteEntry>) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            recent_seeds: Vec::new(),
            favorites,
        }
    }

    #[must_use]
    pub const fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn push_undo(&mut self, snap: Snapshot) {
        self.undo.push(snap);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn pop_undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let prev = self.undo.pop()?;
        self.redo.push(current);
        Some(prev)
    }

    pub fn pop_redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        Some(next)
    }

    pub fn record_seed(&mut self, seed: u32) {
        if let Some(pos) = self.recent_seeds.iter().position(|&s| s == seed) {
            self.recent_seeds.remove(pos);
        }
        self.recent_seeds.insert(0, seed);
        self.recent_seeds.truncate(MAX_RECENT);
    }

    pub fn add_favorite(&mut self, entry: FavoriteEntry) {
        self.favorites.insert(0, entry);
        self.favorites.truncate(MAX_FAVORITES);
    }

    pub fn remove_favorite(&mut self, index: usize) {
        if index < self.favorites.len() {
            self.favorites.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tapiti_core::params::params_of_size;

    #[test]
    fn undo_redo_and_recent_seeds_roundtrip() {
        let mut h = HistoryState::default();
        let s1 = Snapshot {
            size: Size::Small,
            seed: 1,
            preset: None,
            params: params_of_size(Size::Small),
        };
        let s2 = Snapshot {
            size: Size::Medium,
            seed: 42,
            preset: Some("classic".into()),
            params: params_of_size(Size::Medium),
        };
        h.push_undo(s1);
        assert!(h.can_undo());
        let undone = h.pop_undo(s2).expect("undo");
        assert_eq!(undone.seed, 1);
        assert!(h.can_redo());
        let redone = h.pop_redo(undone).expect("redo");
        assert_eq!(redone.seed, 42);

        h.record_seed(7);
        h.record_seed(9);
        h.record_seed(7);
        assert_eq!(h.recent_seeds, vec![7, 9]);
    }
}
