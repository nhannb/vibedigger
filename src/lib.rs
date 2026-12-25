pub mod check;
pub mod config;
pub mod connections;
pub mod contracts;
pub mod db;
pub mod jobs;
pub mod library;
pub mod preferences;
pub mod providers;
pub mod rules;
pub mod web;

/// The program's name, taken from Cargo.toml.
pub const APP_NAME: &str = env!("CARGO_PKG_NAME");
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
