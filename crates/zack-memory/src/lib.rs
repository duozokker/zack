//! Page history, temporal facts and retrieval.
//! Every function runs on the caller's transaction and never commits.
pub mod facts;
pub mod index;
mod links;
pub mod meaning;
pub mod pages;
pub mod saved;
pub mod scope;
pub mod search;
mod wire;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
