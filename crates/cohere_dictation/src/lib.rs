//! Core library for `cohere-dictation`.
//!
//! All logic lives in this crate so that it can be tested without a process
//! boundary. The `cli` crate only parses arguments and prints results.

mod adapter;
mod app;
mod domain;
mod service;

pub use crate::adapter::{list_microphones, record};
pub use crate::app::dictate;
pub use crate::domain::Error;
pub use transcribe_cpp::TranscriptStyle;
