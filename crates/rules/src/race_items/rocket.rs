//! The firing kart and the struck kart consult different parts of the item table.
use super::{roll, Bonus, Item};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Kart,
    Pet,
}

/// The firing kart selects the number of reticles once on press.
/// Both capabilities check for a row, even if its stored value is zero.
pub(super) fn double_launch(item: Item, kart: Option<&Bonus>) -> bool {
    let key = match item {
        Item::Rocket => "useTwoRocket",
        Item::GoldRocket | Item::FoxTailRocket => "useTwoGoldRocket",
        _ => return false,
    };
    kart.is_some_and(|b| b.chance.contains_key(key))
}

/// Only direct ordinary and coke rockets use this equipment check.
/// The pet rolls first. A kart row still spends its roll if its column is
/// missing, and an active shield wins without suppressing either draw.
pub(super) fn block(
    kart: Option<&Bonus>,
    pet: Option<u32>,
    protected: bool,
    rng: &mut u32,
) -> Option<Block> {
    let block = if pet.is_some_and(|p| roll(rng, 100) < p) {
        Block::Pet
    } else if kart.is_some_and(|b| b.applies("rocket", roll(rng, 100))) {
        Block::Kart
    } else {
        return None;
    };
    (!protected).then_some(block)
}
