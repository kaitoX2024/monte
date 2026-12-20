//! A level venue's message as one batch of level changes per side.
//!
//! A message names each price on a side at most once, listed in price order,
//! though not always best first: Binance lists asks best first and bids worst
//! first. A side whose changes are strictly ordered names distinct prices, so
//! each change's own quantity is what its price holds once the batch is
//! applied, and the batch can be applied in book order rather than in the
//! order it was listed. A side that repeats a price or lists it out of order
//! takes the change-by-change path instead.

use crate::{BookUpdate, FeedBookLevel, level_order};
use monte_core::Side;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;

/// How a batch lists one side's changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListedOrder {
    /// Strictly best first.
    BookOrder,
    /// Strictly worst first.
    ReverseBookOrder,
    /// Neither: a repeated price, a price out of order, or a NaN price.
    Unordered,
}

impl ListedOrder {
    /// Whether every change names its own price, so its quantity is final.
    pub(crate) fn distinct(self) -> bool {
        self != Self::Unordered
    }
}

/// How `updates` list each side's changes, as `[bids, asks]`, in one pass
/// over the batch. A side with no changes, or one, is in book order.
pub(crate) fn listed_orders(updates: &[BookUpdate]) -> [ListedOrder; 2] {
    // Per side: the last price seen, and how the side is listed so far,
    // `None` until it has a second price.
    let mut previous: [Option<f64>; 2] = [None, None];
    let mut listed: [Option<ListedOrder>; 2] = [None, None];
    for update in updates {
        let index = side_index(update.side);
        if listed[index] == Some(ListedOrder::Unordered) {
            continue;
        }
        let price = update.price;
        if let Some(previous) = previous[index] {
            // NaN compares equal under `level_order`, so it lands here too.
            let step = match level_order(update.side, previous, price) {
                Ordering::Less => ListedOrder::BookOrder,
                Ordering::Greater => ListedOrder::ReverseBookOrder,
                Ordering::Equal => ListedOrder::Unordered,
            };
            if *listed[index].get_or_insert(step) != step {
                listed[index] = Some(ListedOrder::Unordered);
            }
        } else if price.is_nan() {
            listed[index] = Some(ListedOrder::Unordered);
        }
        previous[index] = Some(price);
    }
    listed.map(|listed| listed.unwrap_or(ListedOrder::BookOrder))
}

/// Set each change's quantity on `levels`, given the changes best first and
/// at distinct prices.
///
/// Each change's price is worse than the last one's, so everything better
/// than where the last one was found stays better, and the search for the
/// next starts there. It gallops: a message's changes mostly sit close
/// together near the touch, so most are found a few levels on, without
/// searching the deep tail of a Binance side thousands of levels long.
///
/// A side a NaN price has left out of order is not merged: what a search of
/// it finds depends on where it starts.
pub(crate) fn set_in_book_order<'a>(
    levels: &mut VecDeque<FeedBookLevel>,
    spare: &mut Vec<FeedBookLevel>,
    side: Side,
    changes: impl Iterator<Item = &'a BookUpdate>,
) {
    let order = |level: &FeedBookLevel, to: &BookUpdate| level_order(side, level.price, to.price);
    let set = |level: Option<&FeedBookLevel>, change: &BookUpdate| {
        let price = level.map_or(change.price, |level| level.price);
        (!(change.qty_after <= 0.0)).then(|| FeedBookLevel::aggregate(price, change.qty_after))
    };
    let mergeable = |levels: &VecDeque<FeedBookLevel>| {
        let levels = levels.iter();
        levels.is_sorted_by(|a, b| level_order(side, a.price, b.price).is_lt())
    };
    set_sorted_levels(levels, spare, changes, order, set, mergeable);
}

/// Set `changes` on `levels`, both strictly sorted by `order`: `set` gives
/// what a change leaves of the level it finds, if any.
///
/// Adding or removing a level shifts those up to the nearer end. Once that
/// could cost more for the changes left than moving every level, they are
/// merged with the levels in one pass into `spare`, an empty buffer.
pub fn set_sorted_levels<T, C: Copy>(
    levels: &mut VecDeque<T>,
    spare: &mut Vec<T>,
    changes: impl Iterator<Item = C>,
    order: impl Fn(&T, C) -> Ordering,
    set: impl Fn(Option<&T>, C) -> Option<T>,
    mergeable: impl Fn(&VecDeque<T>) -> bool,
) {
    let (mut cursor, mut merge) = (0, None);
    let mut changes = changes.peekable();
    while let Some(&change) = changes.peek() {
        let found = search_from(levels.len(), cursor, |index| order(&levels[index], change));
        let level = set(found.ok().map(|index| &levels[index]), change);
        cursor = found.unwrap_or_else(|index| index);
        let shifted = cursor.min(levels.len() - cursor) + 1;
        let left = changes.size_hint().1.unwrap_or(1);
        if found.is_ok() != level.is_some()
            && left * shifted > MERGE_COST * levels.len()
            && *merge.get_or_insert_with(|| mergeable(levels))
        {
            break;
        }
        match (found, level) {
            (Ok(index), Some(level)) => levels[index] = level,
            (Err(index), Some(level)) => levels.insert(index, level),
            (Ok(index), None) => _ = levels.remove(index),
            (Err(_), None) => {}
        }
        changes.next();
    }
    if changes.peek().is_none() {
        return;
    }
    // SAFETY: `old` drops no level itself, and `take` reads each one out of it
    // once. A panic on the way leaks levels, and drops none twice.
    let mut old = ManuallyDrop::new(Vec::from(std::mem::take(levels)));
    let take = |level: &T| unsafe { std::ptr::read(level) };
    let mut merged = std::mem::take(spare);
    merged.reserve(old.len());
    let mut kept = 0;
    for change in changes {
        let found = search_from(old.len(), kept, |index| order(&old[index], change));
        let (Ok(index) | Err(index)) = found;
        merged.extend(old[kept..index].iter().map(take));
        merged.extend(set(found.ok().map(|index| &old[index]), change));
        kept = index + usize::from(found.is_ok());
        old[index..kept].iter().map(take).for_each(drop);
    }
    merged.extend(old[kept..].iter().map(take));
    unsafe { old.set_len(0) };
    (*levels, *spare) = (merged.into(), ManuallyDrop::into_inner(old));
}

/// What moving a level in a merge costs, in levels shifted in place.
const MERGE_COST: usize = 2;

/// A binary search of `len` sorted levels, `order` comparing the one at an
/// index, for a place at `from` or after it: probes 1, 2, 4, ... levels on
/// from `from` until one is past the place, then searches the last stretch.
fn search_from(len: usize, from: usize, order: impl Fn(usize) -> Ordering) -> Result<usize, usize> {
    // Every level before `low` is before the place; the level at `high`,
    // once probed, is not.
    let mut low = from;
    let mut high = from;
    let mut step = 1;
    while high < len {
        match order(high) {
            Ordering::Less => {
                low = high + 1;
                high = low + step;
                step *= 2;
            }
            Ordering::Equal => return Ok(high),
            Ordering::Greater => break,
        }
    }
    let mut high = high.min(len);
    while low < high {
        let middle = low + (high - low) / 2;
        match order(middle) {
            Ordering::Less => low = middle + 1,
            Ordering::Equal => return Ok(middle),
            Ordering::Greater => high = middle,
        }
    }
    Err(low)
}

/// `[bids, asks]`, for indexing per-side results by `Side`.
pub(crate) fn side_index(side: Side) -> usize {
    match side {
        Side::Buy => 0,
        Side::Sell => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BookOrder, Feed, MultiLevelBookUpdate, StaleOrderRemoval, set_found_level_quantity,
    };

    fn updates(changes: &[(Side, f64)]) -> Vec<BookUpdate> {
        changes
            .iter()
            .map(|&(side, price)| BookUpdate::new(1, side, price, 0.0, 1.0))
            .collect()
    }

    #[test]
    fn a_side_listed_best_first_is_in_book_order() {
        let batch = updates(&[(Side::Sell, 101.0), (Side::Buy, 99.0), (Side::Sell, 102.0)]);
        assert_eq!(
            listed_orders(&batch)[side_index(Side::Sell)],
            ListedOrder::BookOrder
        );
        assert_eq!(
            listed_orders(&batch)[side_index(Side::Buy)],
            ListedOrder::BookOrder
        );
    }

    #[test]
    fn bids_listed_from_the_lowest_price_are_in_reverse_book_order() {
        let batch = updates(&[(Side::Buy, 98.0), (Side::Buy, 99.0), (Side::Buy, 99.5)]);
        assert_eq!(
            listed_orders(&batch)[side_index(Side::Buy)],
            ListedOrder::ReverseBookOrder
        );
    }

    #[test]
    fn a_repeated_or_out_of_order_price_is_unordered() {
        let repeated = updates(&[(Side::Sell, 101.0), (Side::Sell, 101.0)]);
        assert_eq!(
            listed_orders(&repeated)[side_index(Side::Sell)],
            ListedOrder::Unordered
        );
        let zigzag = updates(&[
            (Side::Sell, 101.0),
            (Side::Sell, 103.0),
            (Side::Sell, 102.0),
        ]);
        assert_eq!(
            listed_orders(&zigzag)[side_index(Side::Sell)],
            ListedOrder::Unordered
        );
    }

    #[test]
    fn a_nan_price_is_unordered() {
        let alone = updates(&[(Side::Buy, f64::NAN)]);
        assert_eq!(
            listed_orders(&alone)[side_index(Side::Buy)],
            ListedOrder::Unordered
        );
        let later = updates(&[(Side::Buy, 99.0), (Side::Buy, f64::NAN)]);
        assert_eq!(
            listed_orders(&later)[side_index(Side::Buy)],
            ListedOrder::Unordered
        );
    }

    #[test]
    fn a_search_from_any_cursor_before_the_price_finds_what_a_full_search_does() {
        let asks = (0..37)
            .map(|i| FeedBookLevel::aggregate(100.0 + i as f64, 1.0))
            .collect::<VecDeque<_>>();
        let bids = asks.iter().rev().cloned().collect::<VecDeque<_>>();
        for (side, levels) in [(Side::Sell, &asks), (Side::Buy, &bids)] {
            for doubled in 190..=280 {
                let price = doubled as f64 / 2.0;
                let full = crate::level_search(levels, side, price);
                let bound = match full {
                    Ok(index) | Err(index) => index,
                };
                let order = |index: usize| level_order(side, levels[index].price, price);
                for from in 0..=bound {
                    assert_eq!(
                        search_from(levels.len(), from, order),
                        full,
                        "{side:?} {price} from {from}"
                    );
                }
            }
        }
    }

    /// A small xorshift generator, so the batches are random but repeatable.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, bound: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % bound
        }
    }

    /// The batch applied one change at a time, in the order listed, with
    /// every change's evidence read back from the book: what
    /// `apply_multi_level_book_update_uncrossed` must match however it gets
    /// there.
    fn apply_change_by_change(
        feed: &mut Feed,
        update: &MultiLevelBookUpdate,
    ) -> Vec<StaleOrderRemoval> {
        for change in &update.updates {
            feed.apply_book_update_untrimmed(change);
        }
        feed.trim_to_depth();
        let evidence = update
            .updates
            .iter()
            .filter_map(|change| feed.resting_level_evidence(change))
            .collect::<Vec<_>>();
        if crate::evidence_crosses_itself(&evidence) {
            return Vec::new();
        }
        evidence
            .into_iter()
            .filter_map(|evidence| feed.remove_stale_orders(update.timestamp, evidence))
            .collect()
    }

    /// Some levels hold named orders, which a level change replaces rather
    /// than sets in place.
    fn seeded_feed(rng: &mut Rng, max_book_depth_bps: Option<f64>) -> Feed {
        let level = |rng: &mut Rng, price: f64| match rng.below(4) {
            0 => FeedBookLevel::new(
                price,
                vec![BookOrder::new("a", 1.0), BookOrder::new("b", 2.0)],
            )
            .with_order_count(Some(2)),
            _ => FeedBookLevel::aggregate(price, 1.0 + rng.below(5) as f64),
        };
        let bids = (0..40)
            .map(|i| level(rng, 100.0 - 0.5 * i as f64))
            .collect::<Vec<_>>();
        let asks = (0..40)
            .map(|i| level(rng, 100.5 + 0.5 * i as f64))
            .collect::<Vec<_>>();
        Feed::from_levels("BINANCE.BTCUSDTP", bids, asks)
            .with_max_book_depth_bps(max_book_depth_bps)
    }

    /// Changes on both sides, listed best first, worst first, or shuffled
    /// with repeats, reaching through the other side and past the depth cap.
    fn random_batch(rng: &mut Rng, timestamp: u64) -> MultiLevelBookUpdate {
        let mut changes = Vec::new();
        for side in [Side::Buy, Side::Sell] {
            let mut prices = (0..rng.below(12))
                .map(|_| match side {
                    Side::Buy => 102.0 - 0.5 * rng.below(60) as f64,
                    Side::Sell => 98.0 + 0.5 * rng.below(60) as f64,
                })
                .collect::<Vec<_>>();
            match rng.below(3) {
                0 => {
                    prices.sort_by(|a, b| level_order(side, *a, *b));
                    prices.dedup();
                }
                1 => {
                    prices.sort_by(|a, b| level_order(side, *b, *a));
                    prices.dedup();
                }
                _ => {}
            }
            for price in prices {
                let quantity = match rng.below(3) {
                    0 => 0.0,
                    _ => 1.0 + rng.below(9) as f64,
                };
                changes.push(BookUpdate::new(timestamp, side, price, 0.0, quantity));
            }
        }
        // Interleave the sides, keeping each side's own listing order.
        let (mut bids, mut asks): (Vec<_>, Vec<_>) = changes
            .into_iter()
            .partition(|change| change.side == Side::Buy);
        bids.reverse();
        asks.reverse();
        let mut interleaved = Vec::new();
        while !bids.is_empty() || !asks.is_empty() {
            let from_bids = asks.is_empty() || (!bids.is_empty() && rng.below(2) == 0);
            interleaved.push(if from_bids { bids.pop() } else { asks.pop() }.unwrap());
        }
        MultiLevelBookUpdate::new(timestamp, interleaved)
    }

    #[test]
    fn a_merge_leaves_what_setting_each_change_in_place_leaves() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..300 {
            let depth = [3, 40, 1500][round % 3];
            let level = |i| FeedBookLevel::aggregate(100.0 - i as f64 / 64.0, 1.0);
            let mut levels = (0..depth).map(level).collect::<VecDeque<_>>();
            if round % 7 == 0 {
                let nan = FeedBookLevel::aggregate(f64::NAN, 1.0);
                levels.insert(rng.below(depth as u64) as usize, nan);
            }
            let (mut expected, mut spare) = (levels.clone(), Vec::new());
            // Batches in a row, so the side wraps and merges reuse a buffer.
            for _ in 0..4 {
                let mut changes = Vec::new();
                for _ in 0..rng.below(14) {
                    let price = 100.25 - rng.below(2 * depth as u64 + 40) as f64 / 128.0;
                    let quantity = rng.below(3) as f64 * 1.5;
                    changes.push(BookUpdate::new(1, Side::Buy, price, 0.0, quantity));
                }
                changes.sort_by(|a, b| level_order(Side::Buy, a.price, b.price));
                changes.dedup_by_key(|change| change.price);
                let mut cursor = 0;
                for change in &changes {
                    let order = |i: usize| level_order(Side::Buy, expected[i].price, change.price);
                    let found = search_from(expected.len(), cursor, order);
                    cursor = found.unwrap_or_else(|index| index);
                    set_found_level_quantity(&mut expected, found, change.price, change.qty_after);
                }
                set_in_book_order(&mut levels, &mut spare, Side::Buy, changes.iter());
                // Unlike `==`, the debug output holds a NaN price equal to itself.
                assert_eq!(format!("{levels:?}"), format!("{expected:?}"), "{round}");
            }
        }
    }

    #[test]
    fn a_batch_matches_applying_its_changes_one_at_a_time() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for max_book_depth_bps in [None, Some(50.0), Some(300.0)] {
            for _ in 0..200 {
                let mut feed = seeded_feed(&mut rng, max_book_depth_bps);
                let mut expected = feed.clone();
                for timestamp in 1..=20 {
                    let update = random_batch(&mut rng, timestamp);
                    let removals = feed.apply_multi_level_book_update_uncrossed(&update);
                    let expected_removals = apply_change_by_change(&mut expected, &update);
                    assert_eq!(removals, expected_removals, "batch {update:?}");
                    assert_eq!(feed, expected, "batch {update:?}");
                }
            }
        }
    }
}
