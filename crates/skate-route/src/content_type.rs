//! The content type a static file is served with, from its extension:
//! the one table `addFile` reads, the checker (E0693) and the runtime
//! alike. `skate explain E0693` lists it, and a test keeps the two the
//! same.
//!
//! What a site's own pages link to, and nothing more: no audio or video,
//! which need range requests. A file whose extension isn't here is
//! served with the type its route gives, never a guessed one.

/// Extension (lower case) and content type. The `text/*` types say
/// `charset=utf-8`; JSON has none, and XML and SVG declare their own
/// encoding inside the file.
pub const CONTENT_TYPES: &[(&str, &str)] = &[
    ("css", "text/css; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("mjs", "text/javascript; charset=utf-8"),
    ("html", "text/html; charset=utf-8"),
    ("htm", "text/html; charset=utf-8"),
    ("txt", "text/plain; charset=utf-8"),
    ("csv", "text/csv; charset=utf-8"),
    ("json", "application/json"),
    ("map", "application/json"),
    ("webmanifest", "application/manifest+json"),
    ("xml", "application/xml"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("ico", "image/x-icon"),
    ("woff2", "font/woff2"),
    ("woff", "font/woff"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
    ("pdf", "application/pdf"),
    ("wasm", "application/wasm"),
];

/// The file name's last extension, as written: `css` for
/// `assets/bootstrap.min.css`; `None` for a name without one.
pub fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty()).then_some(extension)
}

/// The content type for a file at `path`, from its last extension
/// compared without regard to case; `None` when the table hasn't one.
pub fn content_type(path: &str) -> Option<&'static str> {
    let extension = extension(path)?.to_ascii_lowercase();
    CONTENT_TYPES
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, content_type)| *content_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_extension_counts_whatever_its_case() {
        assert_eq!(
            content_type("assets/bootstrap.min.css"),
            Some("text/css; charset=utf-8")
        );
        assert_eq!(content_type("assets/LOGO.PNG"), Some("image/png"));
        assert_eq!(
            content_type("assets/site.css.map"),
            Some("application/json")
        );
        // The nearest wrong answers: a known name without its dot, a
        // folder named like an extension, and no extension at all.
        assert_eq!(content_type("assets/css"), None);
        assert_eq!(content_type("assets.css/readme"), None);
        assert_eq!(content_type("assets/chair.glb"), None);
    }

    #[test]
    fn each_extension_is_listed_once_in_lower_case() {
        for (i, (extension, _)) in CONTENT_TYPES.iter().enumerate() {
            assert_eq!(*extension, extension.to_ascii_lowercase());
            assert!(
                !CONTENT_TYPES[..i].iter().any(|(e, _)| e == extension),
                "{extension}"
            );
        }
    }
}
