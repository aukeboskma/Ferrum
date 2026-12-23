//! # skipper-sim
//!
//! A small simulated dairy plant, so that the historian, the data warehouse
//! and the screens can be tested without PLCs.
//!
//! * Two fermentation tanks (`FT01`, `FT02`) make yoghurt and quark in
//!   batches: fill, heat, ferment, cool, empty, followed by a CIP.
//! * A pasteuriser (`PA01`) runs start-up, pasteurise and push-out.
//! * Work orders (work id) hold two to four batches (batch id) of one product.
//! * Each unit keeps its context the way the PLCs do today: tags for the work
//!   id, batch id, product and step number. [`skipper_events::tracker`] turns
//!   those into batch events, exactly as the runtime will do for real PLCs.
//! * Values are logged with a deadband and a maximum interval, like the
//!   runtime does, so the data has the same shape as real history.
//! * Optional extra tags (random walks) add load.
//!
//! Everything is deterministic for a given seed.

mod plant;
mod rng;

pub use plant::{Plant, PlantConfig, SimTag, TagKind};
