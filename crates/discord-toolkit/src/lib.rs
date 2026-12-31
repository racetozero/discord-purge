//! The `discord` and `discord-purge` commands.
//!
//! `discord` is a general client for a Discord user account; its `purge`
//! subcommand is the whole of `discord-purge`, which stays as its own command
//! with the same flags and output.

mod auth;
pub mod cli;
pub mod legacy;
mod output;
mod purge;
mod resources;
mod search_cmd;
mod skill;
mod update;
