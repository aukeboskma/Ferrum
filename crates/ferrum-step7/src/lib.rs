//! STEP 7 Classic import for Ferrum.
//!
//! Most of the plant's S7-300/400 programs live in STEP 7 Classic. Two exports from the
//! SIMATIC Manager give Ferrum what it needs to address tags:
//!
//! * the symbol table (Symbol Editor > Export: `.SDF`, `.ASC` or `.SEQ`), see [`symbols`];
//! * AWL sources of UDTs, DBs and FBs (Generate Source), see [`awl`], from which every DB
//!   member gets its absolute address.
//!
//! [`plantmaster`] turns the layouts of a Tetra Pak PlantMaster program into Ferrum
//! templates and instances for tanks, lines and transfers; [`params`] lists its parameters.

pub mod awl;
pub mod params;
pub mod plantmaster;
pub mod symbols;

pub use awl::{layouts, AwlError, DbLayout, Member, Source};
pub use symbols::{Symbol, Target};
