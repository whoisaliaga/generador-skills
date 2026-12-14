//! The React app, embedded at compile time by the build script (`src/web/build.rs` stages
//! `web/dist`, or the built-in fallback page when `web/dist` does not exist).
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "$SKILLGEN_WEB_DIST_DIR"]
struct Dist;

/// One embedded file.
pub struct Asset {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

/// Content type by extension; the app only ships these file kinds.
pub fn content_type(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "map" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn read(path: &str) -> Option<Asset> {
    let file = Dist::get(path)?;
    Some(Asset {
        bytes: file.data.into_owned(),
        content_type: content_type(path),
    })
}

/// Resolve a URL path to an embedded asset: `/` and extension-less app routes fall back to
/// `index.html` (client-side routing), `/assets/x.js` maps to `assets/x.js`, and a missing file
/// with an extension is `None` (a real 404).
pub fn page(url_path: &str) -> Option<Asset> {
    let path = url_path.trim_start_matches('/');
    let path = path.split(['?', '#']).next().unwrap_or("");
    if path.is_empty() {
        return index();
    }
    if let Some(asset) = read(path) {
        return Some(asset);
    }
    let has_extension = path.rsplit('/').next().is_some_and(|f| f.contains('.'));
    if has_extension {
        None
    } else {
        index()
    }
}

/// The embedded `index.html` (the real app or the fallback page).
pub fn index() -> Option<Asset> {
    read("index.html")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_is_always_embedded() {
        let page = index().expect("the build script always stages an index.html");
        assert!(!page.bytes.is_empty());
        assert_eq!(page.content_type, "text/html; charset=utf-8");
    }

    #[test]
    fn root_and_extensionless_routes_serve_the_index() {
        for path in ["/", "/skills", "/skills/rust-cli", "/"] {
            let page = page(path).unwrap_or_else(|| panic!("missing index for {path}"));
            assert_eq!(page.content_type, "text/html; charset=utf-8");
        }
    }

    #[test]
    fn a_missing_asset_with_an_extension_is_not_the_index() {
        assert!(page("/assets/does-not-exist-9f3.js").is_none());
    }

    #[test]
    fn content_types_are_explicit() {
        assert_eq!(content_type("a.js"), "text/javascript; charset=utf-8");
        assert_eq!(content_type("a.CSS"), "text/css; charset=utf-8");
        assert_eq!(content_type("x.svg"), "image/svg+xml");
        assert_eq!(content_type("LICENSE"), "application/octet-stream");
    }
}
