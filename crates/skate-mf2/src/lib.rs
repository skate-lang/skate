//! Message files: [W3C Message Resources] files, each value a
//! [Unicode MessageFormat 2] message.
//!
//! ```text
//! @locale en
//! ---
//!
//! # Greets a visitor who has signed before.
//! welcomeBack = Welcome back, {$name}!
//!
//! [entry]
//! count =
//!   .input {$count :integer}
//!   .match $count
//!   one {{{$count} entry}}
//!   *   {{{$count} entries}}
//! ```
//!
//! [`parse_resource`] reads a file into a [`Resource`] whose every node
//! has its range in the file and the exact text it was read from, and
//! reports what's wrong as [`skate_diagnostics::Diagnostic`]s. It knows
//! nothing about Skate's own rules for message files (which metadata, which
//! functions, how keys become names): the checker adds those. So a tool
//! can read a message file, show or change its messages, and write it back
//! with [`Resource::write`] or [`Resource::replace_message`], keeping
//! every comment and blank line.
//!
//! [W3C Message Resources]: https://github.com/w3c/message-resources
//! [Unicode MessageFormat 2]: https://github.com/unicode-org/message-format-wg

pub mod locale;
pub mod message;
pub mod plural;
pub mod resource;
pub mod write;

pub use message::{Message, MessageError, parse_message};
pub use resource::{Entry, Item, Resource, parse_resource};
pub use write::write_value;
