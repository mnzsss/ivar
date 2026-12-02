//! The [`Git`](crate::git::Git) trait's methods and [`System`](crate::git::System)'s
//! implementation of them, one file per concern, spliced into `mod.rs` by macro.

#[macro_use]
mod history;
#[macro_use]
mod remote;
#[macro_use]
mod status;
#[macro_use]
mod write;
