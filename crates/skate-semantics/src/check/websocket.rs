//! A WebSocket's `close` with a code or a reason that can't go on the
//! wire, written as a literal (decisions: *WebSockets and pub/sub*, 15):
//! `socket.close(1006)`, `socket.close(5000)`, `CloseCode.abnormal`, a
//! reason over 123 bytes; and a group's `close` and `closeAll`, which
//! close each member the same way (29). The same values built while the program runs
//! panic in `close` (skate-std's `websocket.rs`, whose `unsendable` is
//! this file's `unsendable`).

use super::*;
use crate::collect::span;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// The most a close frame's reason may take, in bytes of UTF-8: the
/// control frame's 125 less the code's two.
const REASON_BYTES: usize = 123;

/// Why `code` can't go in a close frame (RFC 6455 §7.4), and the code to
/// send instead, if it can't.
fn unsendable(code: i128) -> Option<(&'static str, &'static str)> {
    let normal = "1000";
    let own = "4000";
    match code {
        1004 => Some(("1004 is reserved, with no meaning", normal)),
        1005 => Some((
            "1005 means a close carried no code, so it's only ever read in `onClose`",
            normal,
        )),
        1006 => Some((
            "1006 means the connection dropped without a close, so it's only ever read in `onClose`",
            normal,
        )),
        1015 => Some((
            "1015 means a TLS handshake failed, so it's only ever read",
            normal,
        )),
        1016..=2999 => Some((
            "codes from 1016 to 2999 are kept for the protocol and have no meaning yet",
            own,
        )),
        1000..=4999 => None,
        _ => Some(("a close code is from 1000 to 4999", own)),
    }
}

/// The value expression of an argument, named or not.
fn value_of(arg: &SyntaxNode) -> Option<SyntaxNode> {
    if arg.kind() == NAMED_ARG {
        return arg.children().find(|c| is_expr(c.kind()));
    }
    Some(arg.clone())
}

impl Checker<'_> {
    /// Checks `socket.close(code, reason)` (and the test client's, and a
    /// group's) when the code or the reason is written as a literal.
    /// `slots` are the call's arguments by parameter, `self` first; the
    /// code is at `code_at` and the reason after it.
    pub(super) fn check_close_call(&mut self, slots: &[Option<SyntaxNode>], code_at: usize) {
        let file = self.file();
        if let Some(Some(code)) = slots.get(code_at)
            && let Some(code) = value_of(code)
            && let Some((value, shown)) = self.close_code(&code)
            && let Some((why, instead)) = unsendable(value)
        {
            let range = trimmed_range(&code);
            // `CloseCode.abnormal` is answered in the same words.
            let instead = if code.kind() == FIELD_EXPR {
                "CloseCode.normal"
            } else {
                instead
            };
            let instead_named = if instead != "4000" {
                "close normally, with 1000 (`CloseCode.normal`)"
            } else {
                "use a code of your own, from 4000 to 4999"
            };
            self.analysis.diagnostics.push(
                Diagnostic::error("E0433", format!("{shown} can't be sent as a close code"))
                    .primary(span(file, range.clone()), why)
                    .note("A close code tells the other side why the connection ended: 1000 to 2999 are the protocol's, each with its meaning, and 4000 to 4999 are a program's own. `CloseCode` names the ones a server sends.")
                    .suggest(
                        instead_named,
                        [Edit::replace(span(file, range), instead)],
                        Applicability::NeedsReview,
                    ),
            );
        }
        if let Some(Some(reason)) = slots.get(code_at + 1)
            && let Some(reason) = value_of(reason)
            && reason.kind() == LITERAL
            && let Some(text) = string_value(reason.text().to_string().trim())
            && text.len() > REASON_BYTES
        {
            let range = trimmed_range(&reason);
            let mut cut = REASON_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            let shorter = &text[..cut];
            let quoted = format!("'{}'", shorter.replace('\\', "\\\\").replace('\'', "\\'"));
            self.analysis.diagnostics.push(
                Diagnostic::error(
                    "E0434",
                    format!(
                        "this close reason takes {} bytes, and a close holds at most {REASON_BYTES}",
                        text.len()
                    ),
                )
                .primary(
                    span(file, range.clone()),
                    format!("{} bytes of UTF-8", text.len()),
                )
                .note("A close is a control frame of at most 125 bytes, and its code takes two of them. A character outside ASCII takes two to four bytes.")
                .suggest(
                    "shorten it, and send any detail as a message before closing",
                    [Edit::replace(span(file, range), quoted)],
                    Applicability::NeedsReview,
                ),
            );
        }
    }

    /// The value of a close code written as a literal (`1006`, `-1`) or
    /// as one of `CloseCode`'s constants, and how to name it.
    fn close_code(&self, node: &SyntaxNode) -> Option<(i128, String)> {
        let text = node.text().to_string();
        let text = text.trim();
        if matches!(node.kind(), LITERAL | PREFIX_EXPR)
            && let Some(Lit::Int {
                negative,
                magnitude,
            }) = int_value(&text.replace(' ', ""))
        {
            let magnitude = i128::try_from(magnitude).ok()?;
            let value = if negative { -magnitude } else { magnitude };
            return Some((value, format!("{value}")));
        }
        if node.kind() != FIELD_EXPR {
            return None;
        }
        let base = node.children().find(|c| is_expr(c.kind()))?;
        let name = node.children().filter(|c| c.kind() == NAME_REF).last()?;
        let def = self
            .analysis
            .def(self.associated(&base, &name_text(&name))?);
        let value = match def.name.as_str() {
            "CloseCode.noStatus" => 1005,
            "CloseCode.abnormal" => 1006,
            _ => return None,
        };
        (self.program.info(def.file).module == "@skate.http.websocket")
            .then(|| (value, format!("`{}` ({value})", def.name)))
    }
}
