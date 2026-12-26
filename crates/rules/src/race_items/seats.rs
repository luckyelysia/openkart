//! Race state and snapshots have eight columns on the existing wire, even in
//! smaller races. Only a full story fleet carries a ninth column.
use serde::{Deserialize, Serialize};
use std::ops::{Deref, DerefMut};

pub(super) const GRID_SEATS: usize = 8;
pub const STORY_SEATS: usize = crate::scenario_ai::MAX_DRIVERS + 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SeatRows<T> {
    Grid([T; GRID_SEATS]),
    Story([T; STORY_SEATS]),
}

impl<T: Default> Default for SeatRows<T> {
    fn default() -> Self {
        Self::Grid(Default::default())
    }
}

impl<T> SeatRows<T> {
    pub(super) fn from_fn(count: usize, f: impl FnMut(usize) -> T) -> Self {
        if count == STORY_SEATS {
            Self::Story(std::array::from_fn(f))
        } else {
            Self::Grid(std::array::from_fn(f))
        }
    }
}

impl<T> Deref for SeatRows<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Self::Grid(rows) => rows,
            Self::Story(rows) => rows,
        }
    }
}

impl<T> DerefMut for SeatRows<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Grid(rows) => rows,
            Self::Story(rows) => rows,
        }
    }
}
