//! Message catalogs: [W3C Message Resources] files, each value a
//! [Unicode MessageFormat 2] message.
//!
//! [`parse_message`] reads one message, reporting its first syntax
//! error or every data model error.
//!
//! [W3C Message Resources]: https://github.com/w3c/message-resources
//! [Unicode MessageFormat 2]: https://github.com/unicode-org/message-format-wg

pub mod message;

pub use message::{Message, MessageError, parse_message};
