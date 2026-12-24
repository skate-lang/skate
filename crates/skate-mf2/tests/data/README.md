# Test data from the specifications

These files are unchanged copies from the repositories that publish them,
at the commits named here. An update to either is a change to Skate. To
update one, fetch the files at the new commit, update the commit here and
in `src/resource.rs`, and run the tests.

## `message-format-wg/`

The Unicode MessageFormat working group's conformance tests, from
`github.com/unicode-org/message-format-wg`, `test/tests/`, at commit
`16372a6a02f41728be472a5921ba7c91774edeac` (2026-10-19). Under the
Unicode License (`message-format-wg/LICENSE`).

`tests/conformance.rs` reads every test's `src` and checks that it
parses, or fails with the error the test expects: a syntax error, or a
data model error. It doesn't check the formatted result, because the
runtime formats messages. The date and time functions
(`functions/date.json`, `time.json`, and `datetime.json`) are left out.
They are Draft in MF2, and Skate won't support them before it supports
time zones.

## `message-resources/`

`resource.abnf`, the grammar of a message resource file, from
`github.com/w3c/message-resources` at commit
`8ad2f5913ce6132b10625fa21969d5fc974987ab` (2026-10-20, merged as pull
request 7), the revision that Skate pins. The hand-written cases in
`tests/resource.rs` follow it rule by rule.
