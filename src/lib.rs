#![deny(unsafe_op_in_unsafe_fn)]

pub mod cli;
pub mod cng;
pub mod crypto;
pub mod discovery;
#[cfg(test)]
mod e2e_tests;
pub mod fs_ops;
pub mod i18n;
pub mod readiness;
pub mod runner;
pub mod schedule;
pub mod targets;
pub mod theme;
pub mod ui;
pub mod updater;
pub mod win;
