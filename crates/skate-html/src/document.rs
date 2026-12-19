//! The checks on a whole XML document that no one literal can make:
//! exactly one root element, no text outside it, every namespace prefix
//! declared on an element around the name that uses it, and XML's own
//! namespaces declared under no other name. A literal
//! is checked when the program is, and its interpolations are escaped,
//! so the markup read here is always well-formed as a fragment; these
//! are the rules a fragment may still break when it's sent on its own.

use std::borrow::Cow;

use crate::references::XML_ENTITIES;

/// The XML namespace, which the `xml` prefix is bound to without a
/// declaration, and which no other prefix may name.
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace of `xmlns` declarations themselves, which nothing may
/// be declared as.
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";

/// An open element's name, and the prefixes its start tag declares with
/// their namespaces.
type Open<'a> = (&'a str, Vec<(&'a str, Cow<'a, str>)>);

/// Checks `markup`, an `xml` template's output, as a whole document.
/// Returns what's wrong, as a message that leads with the fix.
pub fn check_document(markup: &str) -> Result<(), String> {
    let mut reader = Reader {
        text: markup,
        at: 0,
    };
    let mut open: Vec<Open<'_>> = Vec::new();
    let mut root: Option<&str> = None;
    while reader.at < markup.len() {
        let rest = &markup[reader.at..];
        if rest.starts_with("<!--") {
            reader.skip_past("-->")?;
        } else if rest.starts_with("<?") {
            reader.skip_past("?>")?;
        } else if rest.starts_with("<![CDATA[") {
            let start = reader.at;
            reader.skip_past("]]>")?;
            if open.is_empty() {
                let content = &markup[start + "<![CDATA[".len()..reader.at - "]]>".len()];
                return Err(outside_root(content));
            }
        } else if rest.starts_with("</") {
            reader.at += 2;
            reader.read_name();
            reader.skip_past(">")?;
            open.pop();
        } else if rest.starts_with('<') {
            reader.at += 1;
            let name = reader.read_name();
            let (attributes, closed) = reader.read_attributes()?;
            match root {
                None => root = Some(name),
                Some(first) if open.is_empty() => {
                    return Err(format!(
                        "wrap the root elements in one element: a document has one, and this has `<{first}>` and then `<{name}>`"
                    ));
                }
                Some(_) => {}
            }
            let declared = read_declarations(&attributes)?;
            open.push((name, declared));
            check_prefix(name, name, &open)?;
            let mut expanded: Vec<(&str, &str, &str)> = Vec::new();
            for (attribute, _) in &attributes {
                if *attribute == "xmlns" || attribute.starts_with("xmlns:") {
                    continue;
                }
                check_prefix(attribute, name, &open)?;
                // Two attributes may not name the same namespace and local
                // name through different prefixes.
                if let Some((prefix, local)) = attribute.split_once(':') {
                    let uri = find_namespace(prefix, &open).unwrap_or_default();
                    if let Some((other, _, _)) =
                        expanded.iter().find(|(_, u, l)| *u == uri && *l == local)
                    {
                        return Err(format!(
                            "remove `{other}` or `{attribute}` from `<{name}>`: both prefixes name the namespace `{uri}`, so the element sets its `{local}` twice"
                        ));
                    }
                    expanded.push((attribute, uri, local));
                }
            }
            if closed {
                open.pop();
            }
        } else {
            let start = reader.at;
            reader.at += rest.find('<').unwrap_or(rest.len());
            let text = &markup[start..reader.at];
            if open.is_empty() && !text.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
                return Err(outside_root(text));
            }
        }
    }
    if root.is_none() {
        return Err(
            "give the document a root element, such as `<feed>…</feed>`: it has none, and a document is one element with everything else inside it"
                .to_string(),
        );
    }
    Ok(())
}

/// The message for text outside the root element.
fn outside_root(text: &str) -> String {
    let text = text.trim();
    let shown: String = text.chars().take(20).collect();
    let more = if shown.len() < text.len() { "…" } else { "" };
    format!(
        "move the text `{shown}{more}` inside the root element: a document has nothing but the root element, comments, and processing instructions at its top level"
    )
}

/// The prefixes a start tag declares (`xmlns:media="…"`), with their
/// namespaces.
fn read_declarations<'a>(
    attributes: &[(&'a str, &'a str)],
) -> Result<Vec<(&'a str, Cow<'a, str>)>, String> {
    let mut declared = Vec::new();
    for (attribute, value) in attributes {
        if *attribute != "xmlns" && !attribute.starts_with("xmlns:") {
            continue;
        }
        let namespace = read_references(value);
        if namespace == XMLNS_NAMESPACE {
            return Err(format!(
                "remove `{attribute}`: `{XMLNS_NAMESPACE}` is the namespace of `xmlns` declarations themselves, and nothing can be declared as it"
            ));
        }
        let Some(prefix) = attribute.strip_prefix("xmlns:") else {
            if namespace == XML_NAMESPACE {
                return Err(format!(
                    "remove `xmlns`, and write the prefix `xml:` on a name from `{XML_NAMESPACE}`: it's XML's own namespace, which only the prefix `xml` can name"
                ));
            }
            continue;
        };
        if prefix == "xmlns" {
            return Err(
                "remove `xmlns:xmlns`: the prefix `xmlns` is XML's own and can't be declared"
                    .to_string(),
            );
        }
        if prefix == "xml" && namespace != XML_NAMESPACE {
            return Err(format!(
                "remove `xmlns:xml`: the prefix `xml` always names `{XML_NAMESPACE}` and needs no declaration"
            ));
        }
        if prefix != "xml" && namespace == XML_NAMESPACE {
            return Err(format!(
                "remove `xmlns:{prefix}`, and write `xml:` where `{prefix}:` is used: `{XML_NAMESPACE}` is XML's own namespace, which only the prefix `xml` can name"
            ));
        }
        if value.is_empty() {
            return Err(format!(
                "give `xmlns:{prefix}` its namespace, `xmlns:{prefix}=\"…\"`, or remove it: a prefix can't be declared empty"
            ));
        }
        declared.push((prefix, namespace));
    }
    Ok(declared)
}

/// An attribute's value with its references read as the characters they
/// stand for, so a namespace is compared as a parser would read it
/// however it's written.
fn read_references(value: &str) -> Cow<'_, str> {
    if !value.contains('&') {
        return Cow::Borrowed(value);
    }
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let read = rest.find(';').and_then(|end| {
            let name = &rest[1..end];
            let text = match name.strip_prefix('#') {
                Some(number) => {
                    let code = match number.strip_prefix('x') {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)?.to_string()
                }
                None => XML_ENTITIES
                    .iter()
                    .find(|(entity, _)| *entity == name)
                    .map(|(_, text)| text.to_string())?,
            };
            Some((text, end + 1))
        });
        // A checked template has no `&` that isn't a reference.
        let (text, length) = read.unwrap_or_else(|| ("&".to_string(), 1));
        out.push_str(&text);
        rest = &rest[length..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Checks that `name`'s prefix, if it has one, is declared on an element
/// around it; `element` is the start tag it's on.
fn check_prefix(name: &str, element: &str, open: &[Open<'_>]) -> Result<(), String> {
    let Some((prefix, local)) = name.split_once(':') else {
        return Ok(());
    };
    if prefix.is_empty() || local.is_empty() || local.contains(':') {
        return Err(format!(
            "rename `{name}` in `<{element}>`: a name has at most one `:`, between a prefix and the rest, with something on each side"
        ));
    }
    if prefix == "xmlns" && element == name {
        return Err(format!(
            "rename `<{name}>`: the prefix `xmlns` is XML's own, for declaring others"
        ));
    }
    if find_namespace(prefix, open).is_none() {
        return Err(format!(
            "add `xmlns:{prefix}=\"…\"` to `<{element}>` or an element around it: `{prefix}:` in `{name}` isn't declared"
        ));
    }
    Ok(())
}

/// The namespace `prefix` names where the innermost open element is.
fn find_namespace<'a>(prefix: &str, open: &'a [Open<'_>]) -> Option<&'a str> {
    if prefix == "xml" {
        return Some(XML_NAMESPACE);
    }
    open.iter()
        .rev()
        .find_map(|(_, declared)| declared.iter().find(|(p, _)| *p == prefix))
        .map(|(_, uri)| uri.as_ref())
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

/// What [`check_document`] says when the markup isn't even well-formed as
/// a fragment, which a checked template never makes.
const NOT_MARKUP: &str = "build the document from `xml` templates: this isn't well-formed XML";

impl<'a> Reader<'a> {
    /// Moves past the next `end`.
    fn skip_past(&mut self, end: &str) -> Result<(), String> {
        let found = self.text[self.at..].find(end).ok_or(NOT_MARKUP)?;
        self.at += found + end.len();
        Ok(())
    }

    fn read_name(&mut self) -> &'a str {
        let rest = &self.text[self.at..];
        let end = rest
            .find(|c: char| is_space(c) || matches!(c, '/' | '>' | '='))
            .unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn skip_space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start_matches(is_space).len();
    }

    /// A start tag's attributes, after its name, and whether it closes
    /// itself; moves past its `>`.
    #[allow(clippy::type_complexity)]
    fn read_attributes(&mut self) -> Result<(Vec<(&'a str, &'a str)>, bool), String> {
        let mut attributes = Vec::new();
        loop {
            self.skip_space();
            let rest = &self.text[self.at..];
            if rest.starts_with("/>") {
                self.at += 2;
                return Ok((attributes, true));
            }
            if rest.starts_with('>') {
                self.at += 1;
                return Ok((attributes, false));
            }
            let name = self.read_name();
            if name.is_empty() {
                return Err(NOT_MARKUP.to_string());
            }
            self.skip_space();
            if !self.text[self.at..].starts_with('=') {
                return Err(NOT_MARKUP.to_string());
            }
            self.at += 1;
            self.skip_space();
            let quote = self.text[self.at..].chars().next().ok_or(NOT_MARKUP)?;
            if !matches!(quote, '"' | '\'') {
                return Err(NOT_MARKUP.to_string());
            }
            self.at += 1;
            let length = self.text[self.at..].find(quote).ok_or(NOT_MARKUP)?;
            attributes.push((name, &self.text[self.at..self.at + length]));
            self.at += length + 1;
        }
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_root_with_comments_and_instructions_around_it() {
        assert_eq!(
            check_document("<!-- a feed -->\n<?style x?>\n<feed><entry /></feed>\n"),
            Ok(())
        );
        assert_eq!(check_document("<a>x<![CDATA[<y>]]></a>"), Ok(()));
    }

    #[test]
    fn two_roots_none_or_text_outside() {
        assert_eq!(
            check_document("<entry></entry>\n<entry />").unwrap_err(),
            "wrap the root elements in one element: a document has one, and this has `<entry>` and then `<entry>`"
        );
        assert_eq!(
            check_document("<!-- only this -->").unwrap_err(),
            "give the document a root element, such as `<feed>…</feed>`: it has none, and a document is one element with everything else inside it"
        );
        assert_eq!(
            check_document("Fish &amp; chips <a />").unwrap_err(),
            "move the text `Fish &amp; chips` inside the root element: a document has nothing but the root element, comments, and processing instructions at its top level"
        );
        assert!(check_document("<a /><![CDATA[x]]>").is_err());
        // A tab, line feed, and carriage return are space outside it.
        assert_eq!(check_document(" \t\r\n<a />\n"), Ok(()));
    }

    #[test]
    fn prefixes_are_declared_around_their_use() {
        let declared = "<feed xmlns:media=\"http://search.yahoo.com/mrss/\"><entry><media:thumbnail url=\"x\" /></entry></feed>";
        assert_eq!(check_document(declared), Ok(()));
        // On the element itself, for its own name and its attributes.
        assert_eq!(
            check_document("<m:a xmlns:m=\"urn:m\" m:b=\"1\" />"),
            Ok(())
        );
        assert_eq!(
            check_document("<feed><media:thumbnail url=\"x\" /></feed>").unwrap_err(),
            "add `xmlns:media=\"…\"` to `<media:thumbnail>` or an element around it: `media:` in `media:thumbnail` isn't declared"
        );
        // A sibling's declaration doesn't reach.
        assert!(
            check_document("<r><a xmlns:m=\"urn:m\" /><m:b /></r>")
                .unwrap_err()
                .starts_with("add `xmlns:m=")
        );
        assert!(
            check_document("<r><a m:x=\"1\" /></r>")
                .unwrap_err()
                .starts_with("add `xmlns:m=\"…\"` to `<a>`")
        );
        // `xml:` needs none.
        assert_eq!(check_document("<a xml:lang=\"en\" />"), Ok(()));
    }

    #[test]
    fn declarations_and_names_namespaces_refuse() {
        assert!(
            check_document("<a xmlns:m=\"\" />")
                .unwrap_err()
                .starts_with("give `xmlns:m` its namespace")
        );
        assert!(check_document("<a xmlns:xmlns=\"urn:x\" />").is_err());
        assert!(check_document("<a xmlns:xml=\"urn:x\" />").is_err());
        assert_eq!(
            check_document(&format!("<a xmlns:xml=\"{XML_NAMESPACE}\" />")),
            Ok(())
        );
        assert!(
            check_document("<a:b:c xmlns:a=\"urn:a\" />")
                .unwrap_err()
                .starts_with("rename `a:b:c`")
        );
        assert_eq!(
            check_document(
                "<r xmlns:a=\"urn:x\" xmlns:b=\"urn:x\"><e a:href=\"1\" b:href=\"2\" /></r>"
            )
            .unwrap_err(),
            "remove `a:href` or `b:href` from `<e>`: both prefixes name the namespace `urn:x`, so the element sets its `href` twice"
        );
        // The same namespace written two ways is still the same one.
        assert!(
            check_document(
                "<r xmlns:a=\"urn:x\" xmlns:b=\"urn:&#x78;\"><e a:href=\"1\" b:href=\"2\" /></r>"
            )
            .unwrap_err()
            .starts_with("remove `a:href` or `b:href`")
        );
    }

    #[test]
    fn only_the_xml_prefix_names_xmls_namespace() {
        assert_eq!(
            check_document("<a xmlns:x=\"http://www.w3.org/XML/1998/namespace\" x:lang=\"en\" />")
                .unwrap_err(),
            "remove `xmlns:x`, and write `xml:` where `x:` is used: `http://www.w3.org/XML/1998/namespace` is XML's own namespace, which only the prefix `xml` can name"
        );
        assert_eq!(
            check_document("<a xmlns=\"http://www.w3.org/XML/1998/namespace\" />").unwrap_err(),
            "remove `xmlns`, and write the prefix `xml:` on a name from `http://www.w3.org/XML/1998/namespace`: it's XML's own namespace, which only the prefix `xml` can name"
        );
        for attribute in ["xmlns", "xmlns:x"] {
            assert_eq!(
                check_document(&format!(
                    "<a {attribute}=\"http://www.w3.org/2000/xmlns/\" />"
                ))
                .unwrap_err(),
                format!(
                    "remove `{attribute}`: `http://www.w3.org/2000/xmlns/` is the namespace of `xmlns` declarations themselves, and nothing can be declared as it"
                )
            );
        }
        // Written with a reference, in hexadecimal and in decimal.
        for slash in ["&#x2F;", "&#47;"] {
            let hidden = format!("<a xmlns:x=\"http://www.w3.org/XML/1998{slash}namespace\" />");
            assert!(
                check_document(&hidden)
                    .unwrap_err()
                    .starts_with("remove `xmlns:x`"),
                "{hidden}"
            );
        }
        // A namespace that only starts the same is another one.
        assert_eq!(
            check_document("<a xmlns:x=\"http://www.w3.org/XML/1998/namespaces\" />"),
            Ok(())
        );
    }

    #[test]
    fn references_are_read_as_their_characters() {
        assert_eq!(
            read_references("a&amp;b&lt;&gt;&quot;&apos;&#65;&#x42;c"),
            "a&b<>\"'ABc"
        );
        // Read once: what `&amp;` makes isn't read again.
        assert_eq!(read_references("&amp;#65;"), "&#65;");
    }
}
