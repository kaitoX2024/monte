//! The index of orders a cancel can name now, kept beside the resting index
//! so `Cancel` and `CancelAllForActor` intents skip orders already leaving the
//! book instead of checking every resting order.

use super::{OrderManager, RestingOrderIndexKey};
use monte_core::{ActorId, InstrumentId, InternalOrderId};
use std::collections::{BTreeMap, BTreeSet};

impl OrderManager {
    /// The actor's orders on `instrument` that a cancel can name now, a
    /// subset of `Self::resting_order_ids` in the same order.
    pub(super) fn cancelable_order_ids(
        &self,
        actor_id: &ActorId,
        instrument: &InstrumentId,
    ) -> impl Iterator<Item = &InternalOrderId> {
        let key = RestingOrderIndexKey {
            actor_id: actor_id.clone(),
            instrument: instrument.clone(),
        };
        self.cancelable_order_ids_by_actor_instrument
            .get(&key)
            .into_iter()
            .flatten()
    }

    pub(super) fn set_cancelable(
        &mut self,
        key: &RestingOrderIndexKey,
        internal_order_id: &InternalOrderId,
        cancelable: bool,
    ) {
        if cancelable {
            self.cancelable_order_ids_by_actor_instrument
                .entry(key.clone())
                .or_default()
                .insert(internal_order_id.clone());
        } else if let Some(internal_order_ids) =
            self.cancelable_order_ids_by_actor_instrument.get_mut(key)
        {
            internal_order_ids.remove(internal_order_id);
            if internal_order_ids.is_empty() {
                self.cancelable_order_ids_by_actor_instrument.remove(key);
            }
        }
    }

    /// Index whether the order can be cancelled after its status changed.
    pub(super) fn index_cancelable(&mut self, internal_order_id: &InternalOrderId) {
        let Some(order) = self.orders.get(internal_order_id) else {
            return;
        };
        let cancelable = self.is_cancelable(order);
        let key = RestingOrderIndexKey::from_order(order);
        self.set_cancelable(&key, internal_order_id, cancelable);
    }

    /// Rebuild the cancelable index after a cancel identifier changed.
    pub(super) fn reindex_cancelable(&mut self) {
        self.cancelable_order_ids_by_actor_instrument = self.expected_cancelable_index();
    }

    fn expected_cancelable_index(
        &self,
    ) -> BTreeMap<RestingOrderIndexKey, BTreeSet<InternalOrderId>> {
        let mut index = BTreeMap::<_, BTreeSet<_>>::new();
        for (key, internal_order_ids) in &self.resting_order_ids_by_actor_instrument {
            for internal_order_id in internal_order_ids {
                if self
                    .orders
                    .get(internal_order_id)
                    .is_some_and(|order| self.is_cancelable(order))
                {
                    index
                        .entry(key.clone())
                        .or_default()
                        .insert(internal_order_id.clone());
                }
            }
        }
        index
    }

    /// In debug builds, that the cancelable index holds exactly the resting
    /// orders a cancel can name now.
    pub(super) fn debug_check_cancelable_index(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        debug_assert_eq!(
            self.cancelable_order_ids_by_actor_instrument,
            self.expected_cancelable_index(),
            "cancelable index out of sync with order statuses"
        );
    }
}
