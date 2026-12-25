//! KORA core — Keep Offline, Reason Anywhere.
//!
//! A local-first, three-language (Turkish, Arabic, English) personal assistant.
//! The language model is never the security authority: every action passes
//! through [`policy`], and nothing leaves the computer unless online mode was
//! switched on by a click and the text passed [`sensitive`].

pub mod assistant;
pub mod config;
pub mod fold;
pub mod journal;
pub mod lang;
pub mod live;
pub mod llm;
pub mod policy;
pub mod quick;
pub mod models;
pub mod reminders;
pub mod sensitive;
pub mod system;

pub use assistant::{Assistant, Outcome, Pending};
