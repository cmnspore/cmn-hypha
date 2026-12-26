//! Commands of an author: describe a spore, release it, and host those of others.

mod bond_sync;
mod draft;
mod payload;
mod release;
mod replicate;

pub use bond_sync::{BondSync, BondSyncOutcome, bond_sync};
pub use draft::{BondChange, Hatch, bond_clear, bond_remove, bond_set, hatch};
pub use payload::prune_blobs;
pub(crate) use payload::purge;
pub(crate) use release::listing;
pub use release::{Delivery, Release, release};
pub use replicate::{declared_bonds, replicate};
