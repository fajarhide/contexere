//! The vault: keys encrypted at rest to one age identity per machine (#1094).

pub mod adopt;
mod adopt_write;
pub mod identity;
pub mod store;

pub use identity::{Backend, backend, load, load_or_create, vault_dir};
