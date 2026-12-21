//! The lock each key's callers take in turn.

use std::sync::{Arc, Mutex, PoisonError};

use crate::cache::constants::IDLE_FLIGHT_HOLDERS;
use crate::cache::models::ResultCache;

/// The lock every caller answering `key` takes in turn.
pub(crate) fn flight(cache: &ResultCache, key: &str) -> Arc<Mutex<()>> {
    let mut flights = cache.flights.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(flights.entry(key.to_owned()).or_default())
}

/// Forgets `key`'s lock once no other caller holds it.
pub(crate) fn land(cache: &ResultCache, key: &str, lock: Arc<Mutex<()>>) {
    let mut flights = cache.flights.lock().unwrap_or_else(PoisonError::into_inner);
    if Arc::strong_count(&lock) == IDLE_FLIGHT_HOLDERS {
        flights.remove(key);
    }
}
