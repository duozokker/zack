//! Page history, temporal facts, graph, retrieval and portable exports.
//! Every function runs on the caller's transaction and never commits.
pub mod export;
pub mod facts;
pub mod graph;
pub mod index;
mod links;
pub mod pages;
pub mod scope;
pub mod search;
mod wire;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
