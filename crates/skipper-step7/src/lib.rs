//! STEP 7 Classic import for Skipper.
//!
//! Most of the plant's S7-300/400 programs live in STEP 7 Classic. Two exports from the
//! SIMATIC Manager give Skipper what it needs to address tags:
//!
//! * the symbol table (Symbol Editor > Export: `.SDF`, `.ASC` or `.SEQ`), see [`symbols`];
//! * AWL sources of UDTs, DBs and FBs (Generate Source), see [`awl`], from which every DB
//!   member gets its absolute address.
//!
//! [`units`] turns the layouts of a program with standard unit blocks into Skipper
//! templates and instances for tanks, lines and transfers, [`control_modules`] for its
//! valves, motors, I/O and controllers; [`unit_phases`] adds the phases, recipe and
//! interlock texts of production units; [`params`] lists its parameters.

pub mod awl;
pub mod commands;
pub mod control_modules;
pub mod params;
pub mod symbols;
pub mod unit_phases;
pub mod units;

mod cm_alarms;

pub use awl::{layouts, AwlError, DbLayout, Member, Source};
pub use symbols::{Symbol, Target};
