//! Runs a prepared request through an upstream fetch and domain conversion.
//!
//! The application assembles a client, a source and a transform with
//! [`uncached::Pipeline`]. During a request it invokes the resulting
//! [`operation::Operation`], which returns a value with the facts about how it
//! was produced.

pub mod operation;
pub mod pipeline;
pub mod source;
pub mod transform;
pub mod uncached;

#[cfg(test)]
mod tests;
