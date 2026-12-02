//! A column of cards of unequal heights, of which only those in view are built: a board with
//! hundreds of cards costs a redraw what the dozen on screen cost.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{AnyElement, App, List, ListAlignment, ListOffset, ListState, Window, list, px};

/// How far above and below what is in view cards are built, so that scrolling shows no gap.
const OVERDRAW: f32 = 200.;

/// What a card list keeps from one frame to the next: where it is scrolled and how high its
/// cards are. A screen holds one for each of its lists.
#[derive(Clone)]
pub struct CardListModel {
    state: ListState,
    cards: Rc<RefCell<Vec<u64>>>,
}

impl Default for CardListModel {
    fn default() -> Self {
        Self::new()
    }
}

impl CardListModel {
    pub fn new() -> Self {
        Self { state: ListState::new(0, ListAlignment::Top, px(OVERDRAW)), cards: Rc::default() }
    }

    /// Say what the cards are, in order, before drawing them. Each is told by what it shows: one
    /// that shows something else is measured again. The list keeps its place, and one at its top
    /// stays there: a card added above the first is seen.
    pub fn set<K: Hash>(&self, cards: impl IntoIterator<Item = K>) {
        let cards: Vec<u64> = cards
            .into_iter()
            .map(|card| {
                let mut hasher = DefaultHasher::new();
                card.hash(&mut hasher);
                hasher.finish()
            })
            .collect();
        let mut held = self.cards.borrow_mut();
        if let Some((old, count)) = replaced(&held, &cards) {
            let top = self.state.logical_scroll_top();
            self.state.splice(old, count);
            if top.item_ix == 0 && top.offset_in_item == px(0.) {
                self.state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            }
            *held = cards;
        }
    }

    /// The list, which fills what it is given; `card` builds the card at a position of those
    /// last [`set`](Self::set), when it comes into view.
    pub fn list(&self, card: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static) -> List {
        list(self.state.clone(), card)
    }
}

/// What differs between two lists: the old cards to take out, and how many new ones go there.
/// `None` when nothing differs.
fn replaced(old: &[u64], new: &[u64]) -> Option<(Range<usize>, usize)> {
    if old == new {
        return None;
    }
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    Some((head..old.len() - tail, new.len() - head - tail))
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it would bring in GPUI's own `test` attribute in place of Rust's.
    use gpui_kit::{ListOffset, px};

    use super::{CardListModel, replaced};

    #[test]
    fn a_list_at_its_top_shows_a_card_added_there_and_one_scrolled_keeps_its_place() {
        let cards = CardListModel::new();
        let first = |cards: &CardListModel| cards.state.logical_scroll_top().item_ix;
        cards.set([1, 2, 3]);
        // Scrolled, then brought back to the top.
        cards.state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        cards.set([9, 1, 2, 3]);
        assert_eq!(first(&cards), 0);
        // The third card is first in view: it stays so when one is added above.
        cards.state.scroll_to(ListOffset { item_ix: 2, offset_in_item: px(5.) });
        cards.set([8, 9, 1, 2, 3]);
        assert_eq!(first(&cards), 3);
    }

    #[test]
    fn only_the_cards_that_changed_are_replaced() {
        assert_eq!(replaced(&[1, 2, 3], &[1, 2, 3]), None);
        assert_eq!(replaced(&[], &[1, 2]), Some((0..0, 2)), "the first ones");
        assert_eq!(replaced(&[1, 2, 3], &[1, 3]), Some((1..2, 0)), "one moved to another column");
        assert_eq!(replaced(&[1, 2], &[9, 1, 2]), Some((0..0, 1)), "a new order at the top");
        assert_eq!(replaced(&[1, 2, 3], &[1, 8, 3]), Some((1..2, 1)), "one that shows something else");
        assert_eq!(replaced(&[1, 1, 1], &[1, 1]), Some((2..3, 0)), "alike cards are counted once");
        assert_eq!(replaced(&[1, 2, 3], &[]), Some((0..3, 0)));
    }
}
