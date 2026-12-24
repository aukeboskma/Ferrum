//! Room in the simulated PLC for addresses that are not STEP 7 addresses.
//!
//! The simulated PLC only knows S7. Every other address gets a place of its own in a data
//! block, so a device of any kind can be simulated without speaking its protocol. The place
//! stays the same for as long as the simulated PLC exists, so values survive a deployment.
//! Two addresses that overlap in the real device (a register and a bit of it) do not
//! overlap here.

use super::AREA_BYTES;
use skipper_core::DataType;
use skipper_model::TagAddress;
use skipper_s7::{Area, S7Address};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Address text and its size: the same register read as WORD and as INT is one place.
type Key = (String, usize);

struct Room {
    at: HashMap<Key, S7Address>,
    db: u16,
    next: usize,
}

#[derive(Clone)]
pub struct Places(Arc<Mutex<Room>>);

impl Default for Places {
    fn default() -> Self {
        Places(Arc::new(Mutex::new(Room {
            at: HashMap::new(),
            db: 1,
            next: 0,
        })))
    }
}

fn key(a: &TagAddress) -> Key {
    let size = match a.data_type() {
        DataType::Bool => 0,
        t => t.byte_size(),
    };
    (a.text(), size)
}

impl Places {
    /// The place of an address that has one.
    pub fn get(&self, a: &TagAddress) -> Option<S7Address> {
        if let Some(a) = a.s7() {
            return Some(a.clone());
        }
        let data_type = a.data_type();
        let place = self.0.lock().ok()?.at.get(&key(a)).cloned()?;
        Some(S7Address { data_type, ..place })
    }

    /// The place of an address, making one when needed. `None` when the memory is full.
    pub fn take(&self, a: &TagAddress) -> Option<S7Address> {
        if let Some(found) = self.get(a) {
            return Some(found);
        }
        let data_type = a.data_type();
        let len = data_type.byte_size().next_multiple_of(2);
        let mut room = self.0.lock().ok()?;
        if room.next + len > AREA_BYTES {
            room.db = room.db.checked_add(1)?;
            room.next = 0;
        }
        let place = S7Address {
            area: Area::DataBlock,
            db: room.db,
            start: room.next as u32,
            bit: 0,
            data_type,
        };
        room.next += len;
        room.at.insert(key(a), place.clone());
        Some(place)
    }
}
