//! The library behind the `hypha` command.
//!
//! Every operation returns a value to print or a [`HyphaError`]; only [`cli`] and [`api`]
//! know about output.

pub mod api;
pub mod auth;
pub mod cache;
pub mod cli;
pub mod config;
pub mod content;
mod env;
pub mod error;
mod files;
mod git;
pub mod mycelium;
pub mod scan;
pub mod session;
pub mod sink;
pub mod site;
pub mod skill_admin;
pub mod spore;
pub mod state;
pub mod synapse;
mod time;
pub mod trust;
pub mod visitor;
pub mod workdir;

pub use error::{ErrorCode, HyphaError, Result};
pub use session::Session;
pub use sink::{AfDataSink, EventSink, HyphaEvent, NoopSink};
