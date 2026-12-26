//! The rules of the workflow engine: what a workflow is, which step runs next, and what a step computes.
//!
//! This crate performs no input or output, so every rule can be tested without a database.

pub mod cron;
pub mod definition;
pub mod expression;
pub mod schedule;
pub mod step;
