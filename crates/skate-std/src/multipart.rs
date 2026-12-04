//! `multipart/form-data`, the encoding a form with a file input sends
//! (RFC 7578): read into fields and files for `decodeForm`, and written
//! from them for `setForm`. The body is already in memory, bounded by
//! the profile's `limits.body`, so nothing here streams.
//!
//! Names and file names are read as the Fetch standard's parser reads
//! them: up to the closing `"`, with `%22`, `%0D` and `%0A` (which a
//! browser writes for `"` and line breaks) turned back. Nothing else is
//! changed: a file name of `../../etc/passwd` arrives as it was sent.

/// One part of a form: a field's text, or a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text {
        name: String,
        text: String,
    },
    File {
        name: String,
        /// The file's name, as the browser sent it.
        file_name: String,
        /// The part's `content-type`, `application/octet-stream` when it
        /// gave none, as RFC 7578 says.
        content_type: String,
        contents: Vec<u8>,
    },
}

/// Why a body isn't a multipart form, and the byte the reader stopped at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid {
    pub reason: String,
    pub at: usize,
}

fn invalid(reason: impl Into<String>, at: usize) -> Invalid {
    Invalid {
        reason: reason.into(),
        at,
    }
}

/// The `boundary` parameter of a `multipart/form-data` content type.
pub fn boundary(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|param| {
        let (key, value) = param.split_once('=')?;
        if !key.trim().eq_ignore_ascii_case("boundary") {
            return None;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// The parts of `body`, in the order sent, delimited by `boundary`, and
/// at most `max_parts` of them. A part costs little to send and
/// something to keep, so a body of nothing but empty parts is refused
/// rather than read, as Go's reader learned to.
pub fn parse(body: &[u8], boundary: &str, max_parts: usize) -> Result<Vec<Part>, Invalid> {
    let delimiter = format!("--{boundary}").into_bytes();
    // The first delimiter starts the body, or a line after a preamble.
    let mut at = if body.starts_with(&delimiter) {
        delimiter.len()
    } else {
        let mut line = delimiter.clone();
        line.splice(0..0, *b"\r\n");
        match find(body, &line, 0) {
            Some(found) => found + line.len(),
            None => {
                return Err(invalid(
                    format!("it doesn't start with its boundary, `--{boundary}`"),
                    0,
                ));
            }
        }
    };
    // Every later delimiter starts a line.
    let mut next = b"\r\n".to_vec();
    next.extend_from_slice(&delimiter);
    let mut parts = Vec::new();
    loop {
        // `--` after a delimiter closes the body; anything may follow.
        if body[at..].starts_with(b"--") {
            return Ok(parts);
        }
        // Whitespace may pad the delimiter's line before it ends.
        while matches!(body.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        if !body[at..].starts_with(b"\r\n") {
            return Err(cut_short(body, at));
        }
        at += 2;
        if parts.len() == max_parts {
            return Err(invalid(
                crate::http::describe_too_many_fields(max_parts),
                at,
            ));
        }
        let start = at;
        // A part with no headers at all has its blank line at once.
        let (headers, contents_at) = if body[at..].starts_with(b"\r\n") {
            ("", at + 2)
        } else {
            let Some(end) = find(body, b"\r\n\r\n", at) else {
                return Err(cut_short(body, body.len()));
            };
            let headers = std::str::from_utf8(&body[at..end])
                .map_err(|e| invalid("a part's headers aren't UTF-8 text", at + e.valid_up_to()))?;
            (headers, end + 4)
        };
        let Some(contents_end) = find(body, &next, contents_at) else {
            return Err(cut_short(body, body.len()));
        };
        parts.push(part(
            headers,
            start,
            &body[contents_at..contents_end],
            contents_at,
        )?);
        at = contents_end + next.len();
    }
}

fn cut_short(body: &[u8], at: usize) -> Invalid {
    invalid(
        "it ends before the boundary that closes it, so it was cut short",
        at.min(body.len()),
    )
}

/// One part from its headers and contents; `start` and `contents_at`
/// are where each begins in the body.
fn part(headers: &str, start: usize, contents: &[u8], contents_at: usize) -> Result<Part, Invalid> {
    let mut disposition = None;
    let mut content_type = None;
    for line in headers.split("\r\n") {
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid(
                format!("a part's header `{line}` has no `:`"),
                start,
            ));
        };
        let name = name.trim();
        if name.eq_ignore_ascii_case("content-disposition") {
            disposition = Some(value.trim());
        } else if name.eq_ignore_ascii_case("content-type") {
            content_type = Some(value.trim());
        }
    }
    let Some(disposition) = disposition else {
        return Err(invalid(
            "a part has no `content-disposition`, so it isn't a form field",
            start,
        ));
    };
    let (kind, params) = disposition.split_once(';').unwrap_or((disposition, ""));
    if !kind.trim().eq_ignore_ascii_case("form-data") {
        return Err(invalid(
            format!(
                "a part's `content-disposition` is `{}`, and a form field's is `form-data`",
                kind.trim()
            ),
            start,
        ));
    }
    let params = parameters(params);
    let value = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    };
    let Some(name) = value("name") else {
        return Err(invalid("a part has no `name`, so it fills no field", start));
    };
    Ok(match value("filename") {
        Some(file_name) => Part::File {
            name,
            file_name,
            content_type: content_type
                .filter(|t| !t.is_empty())
                .unwrap_or("application/octet-stream")
                .to_string(),
            contents: contents.to_vec(),
        },
        None => Part::Text {
            name,
            text: String::from_utf8(contents.to_vec()).map_err(|e| {
                invalid(
                    "a field's text isn't UTF-8",
                    contents_at + e.utf8_error().valid_up_to(),
                )
            })?,
        },
    })
}

/// `name="avatar"; filename="cat.png"` as its keys and values.
fn parameters(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ';']);
        let Some(equals) = rest.find('=') else {
            return found;
        };
        let key = rest[..equals].trim().to_string();
        rest = &rest[equals + 1..];
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            let value = &quoted[..end];
            rest = quoted.get(end + 1..).unwrap_or("");
            // Whatever follows the closing quote, up to the next `;`,
            // belongs to no parameter.
            rest = rest.find(';').map_or("", |at| &rest[at..]);
            unescape(value)
        } else {
            let end = rest.find(';').unwrap_or(rest.len());
            let value = rest[..end].trim().to_string();
            rest = &rest[end..];
            value
        };
        found.push((key, value));
    }
}

/// A browser's escapes in a name turned back: `%22`, `%0D`, `%0A`.
fn unescape(text: &str) -> String {
    text.replace("%22", "\"")
        .replace("%0D", "\r")
        .replace("%0A", "\n")
}

/// A name as a browser escapes it to write it between quotes.
fn escape(text: &str) -> String {
    text.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > haystack.len() || needle.is_empty() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// `parts` written as a body, with a boundary none of them contains:
/// the body and its content type.
pub fn write(parts: &[Part]) -> (Vec<u8>, String) {
    let boundary = loop {
        let mut random = [0u8; 12];
        let _ = aws_lc_rs::rand::fill(&mut random);
        let boundary = format!(
            "skate-{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let clashes = parts.iter().any(|part| {
            let contents = match part {
                Part::Text { text, .. } => text.as_bytes(),
                Part::File { contents, .. } => contents,
            };
            find(contents, boundary.as_bytes(), 0).is_some()
        });
        if !clashes {
            break boundary;
        }
    };
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match part {
            Part::Text { name, text } => {
                body.extend_from_slice(
                    format!(
                        "content-disposition: form-data; name=\"{}\"\r\n\r\n",
                        escape(name)
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(text.as_bytes());
            }
            Part::File {
                name,
                file_name,
                content_type,
                contents,
            } => {
                body.extend_from_slice(
                    format!(
                        "content-disposition: form-data; name=\"{}\"; filename=\"{}\"\r\ncontent-type: {}\r\n\r\n",
                        escape(name),
                        escape(file_name),
                        content_type.replace(['\r', '\n'], " ")
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(contents);
            }
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `decodeForm`'s default `maxFields`.
    const PARTS: usize = 1000;

    fn text(name: &str, text: &str) -> Part {
        Part::Text {
            name: name.into(),
            text: text.into(),
        }
    }

    fn file(name: &str, file_name: &str, contents: &[u8]) -> Part {
        Part::File {
            name: name.into(),
            file_name: file_name.into(),
            content_type: "image/png".into(),
            contents: contents.to_vec(),
        }
    }

    /// The boundary text in a file, after `\r` or `\n` alone, isn't a
    /// delimiter: only a whole `\r\n--boundary` is. With `\r\n` pairs
    /// and bytes that aren't UTF-8 beside it, the file comes back byte
    /// for byte, where a reader splitting on the boundary alone, or on
    /// lines, or reading the part as text, would cut or change it.
    #[test]
    fn a_file_holding_near_delimiters_comes_back_whole() {
        let contents: &[u8] = b"\xff\x00\r\n\r\n\n--XyZ\r--XyZ--\r\n-XyZ\xfe";
        let body = [
            &b"--XyZ\r\ncontent-disposition: form-data; name=\"caption\"\r\n\r\nA cat\r\n"[..],
            b"--XyZ\r\nContent-Disposition: form-data; name=\"picture\"; filename=\"cat.png\"\r\nContent-Type: image/png\r\n\r\n",
            contents,
            b"\r\n--XyZ--\r\n",
        ]
        .concat();
        assert_eq!(
            parse(&body, "XyZ", PARTS),
            Ok(vec![
                text("caption", "A cat"),
                file("picture", "cat.png", contents)
            ])
        );
    }

    #[test]
    fn written_parts_read_back() {
        let parts = vec![
            text("caption", "line one\r\nline two"),
            file("picture", "a \"quoted\" name.png", b"\x89PNG\r\n\x1a\n\xff"),
            file("picture", "../../etc/passwd", b""),
        ];
        let (body, content_type) = write(&parts);
        let boundary = boundary(&content_type).expect("a boundary");
        assert_eq!(parse(&body, &boundary, PARTS), Ok(parts));
    }

    /// A browser's escapes are turned back, and nothing else is: a path
    /// arrives as sent.
    #[test]
    fn names_arrive_as_sent() {
        let body = b"--b\r\ncontent-disposition: form-data; name=\"f\"; filename=\"a%22b\\\\c/../d.png\"\r\n\r\nx\r\n--b--";
        let [
            Part::File {
                file_name,
                content_type,
                ..
            },
        ] = &parse(body, "b", PARTS).expect("read")[..]
        else {
            panic!("one file");
        };
        assert_eq!(file_name, "a\"b\\\\c/../d.png");
        assert_eq!(content_type, "application/octet-stream");
    }

    /// Each refusal says which, so they can be told apart. A body is
    /// read with up to `max_parts` parts and refused with one more.
    #[test]
    fn a_body_that_isnt_a_form_says_why() {
        assert_eq!(boundary("multipart/form-data"), None);
        assert_eq!(
            boundary("multipart/form-data; charset=utf-8; boundary=\"a b\""),
            Some("a b".into())
        );
        let reason = |body: &[u8]| parse(body, "b", PARTS).map_err(|e| (e.reason, e.at));
        assert_eq!(
            reason(b"no boundary here"),
            Err(("it doesn't start with its boundary, `--b`".into(), 0))
        );
        let cut = b"--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\nhalf";
        assert_eq!(
            reason(cut),
            Err((
                "it ends before the boundary that closes it, so it was cut short".into(),
                cut.len()
            ))
        );
        let many: Vec<u8> = (0..=PARTS)
            .flat_map(|_| b"--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\n\r\n".to_vec())
            .chain(b"--b--".to_vec())
            .collect();
        assert_eq!(
            reason(&many).map_err(|(reason, _)| reason),
            Err("it has more than 1000 fields, the `maxFields` it was read with (for a form that sends more, raise it: `maxFields = 2000`)".to_string())
        );
        let exactly: Vec<u8> = (0..PARTS)
            .flat_map(|_| b"--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\n\r\n".to_vec())
            .chain(b"--b--".to_vec())
            .collect();
        assert_eq!(parse(&exactly, "b", PARTS).map(|p| p.len()), Ok(PARTS));
        // A raised limit reads the body refused above, and a lowered
        // one refuses the body read above.
        assert_eq!(parse(&many, "b", PARTS + 1).map(|p| p.len()), Ok(PARTS + 1));
        assert_eq!(
            parse(&exactly, "b", PARTS - 1).map_err(|e| e.reason),
            Err("it has more than 999 fields, the `maxFields` it was read with (for a form that sends more, raise it: `maxFields = 1998`)".to_string())
        );
        // The `\xff` is byte 49: `--b\r\n`, then 40 of headers and 4 of
        // the blank line.
        assert_eq!(
            reason(b"--b\r\ncontent-disposition: form-data; name=\"a\"\r\n\r\n\xff\r\n--b--"),
            Err(("a field's text isn't UTF-8".into(), 49))
        );
    }
}
