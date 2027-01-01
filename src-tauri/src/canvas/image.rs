//! What an image is: its type and its pixel size, read from the bytes.
//!
//! Only headers are looked at, by hand. The content comes from whoever wrote
//! the file, so every read is bounds checked and a short file is an answer,
//! not a panic.

pub const SVG_MIME: &str = "image/svg+xml";
/// Every type [`sniff`] can answer, and so every `mime` an image card may have.
pub const MIMES: [&str; 6] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    SVG_MIME,
];
const MEGAPIXELS: u64 = 64;
/// The most pixels of one image card, and of all the images in a page.
pub const MAX_PIXELS: u64 = MEGAPIXELS * 1_000_000;

/// A larger SVG is not plain.
const PLAIN_SVG_BYTES: usize = 1024 * 1024;
/// What a plain SVG may be made of: shapes, text and gradients.
const PLAIN_ELEMENTS: [&str; 18] = [
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "title",
    "desc",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
];
/// Each group around a shape can cost a buffer of the picture's size.
const PLAIN_GROUPS: usize = 64;

/// The MIME type of an image, from its bytes; the file name is never asked.
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if is_avif(b) {
        Some("image/avif")
    } else if std::str::from_utf8(b).is_ok_and(is_svg) {
        Some(SVG_MIME)
    } else {
        None
    }
}

/// An ISO media file whose `ftyp` box names an AVIF brand, as the major brand
/// or a compatible one (some encoders write `mif1` first). HEIC has neither.
fn is_avif(b: &[u8]) -> bool {
    let (Some(size), Some(b"ftyp")) = (be32(b, 0), b.get(4..8)) else {
        return false;
    };
    let end = (size as usize).min(b.len());
    let Some(body) = b.get(8..end) else {
        return false;
    };
    // Major brand, minor version, then the compatible brands.
    body.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .any(|(i, brand)| i != 1 && (brand == b"avif" || brand == b"avis"))
}

/// True when the first element is `<svg`, after an optional BOM, XML
/// declaration, comments and doctype.
fn is_svg(text: &str) -> bool {
    let mut s = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let rest = if s.starts_with("<?") {
            s.split_once("?>").map(|(_, r)| r)
        } else if let Some(r) = s.strip_prefix("<!--") {
            r.split_once("-->").map(|(_, r)| r)
        } else if s
            .get(..9)
            .is_some_and(|d| d.eq_ignore_ascii_case("<!doctype"))
        {
            after_doctype(&s[9..])
        } else {
            return s
                .strip_prefix("<svg")
                .and_then(|r| r.chars().next())
                .is_some_and(|c| c.is_whitespace() || c == '>' || c == '/');
        };
        match rest {
            Some(r) => s = r.trim_start(),
            None => return false,
        }
    }
}

/// What follows a doctype: its `>` outside quotes and the `[...]` subset.
fn after_doctype(s: &str) -> Option<&str> {
    let mut quote = None;
    let mut subset = false;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => subset = true,
            (None, ']') => subset = false,
            (None, '>') if !subset => return Some(&s[i + 1..]),
            _ => {}
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Pixel size
// ---------------------------------------------------------------------------

/// `N` bytes at `at`, or None past the end.
fn bytes<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..)?.first_chunk::<N>().copied()
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    bytes(b, at).map(u32::from_be_bytes)
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    bytes(b, at).map(|v| u16::from_be_bytes(v).into())
}

fn le16(b: &[u8], at: usize) -> Option<u32> {
    bytes(b, at).map(|v| u16::from_le_bytes(v).into())
}

fn le24(b: &[u8], at: usize) -> Option<u32> {
    bytes(b, at).map(|[x, y, z]| u32::from_le_bytes([x, y, z, 0]))
}

type Size = (u32, u32);

fn png_size(b: &[u8]) -> Option<Size> {
    (b.get(12..16)? == b"IHDR").then_some((be32(b, 16)?, be32(b, 20)?))
}

/// The first frame header (SOF) before the scan data. Stray bytes between
/// segments are skipped, as decoders do.
fn jpeg_size(b: &[u8]) -> Option<Size> {
    let mut at = 2;
    loop {
        at += b.get(at..)?.iter().position(|c| *c == 0xff)?;
        at += b.get(at..)?.iter().position(|c| *c != 0xff)?;
        let marker = b[at];
        at += 1;
        match marker {
            // Not markers, and markers without a segment.
            0x00 | 0x01 | 0xd0..=0xd8 => {}
            // End of image, start of scan.
            0xd9 | 0xda => return None,
            // DHT, JPG and DAC sit in the SOF range.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                return Some((be16(b, at + 5)?, be16(b, at + 3)?));
            }
            _ => at += be16(b, at).filter(|len| *len >= 2)? as usize,
        }
    }
}

fn gif_size(b: &[u8]) -> Option<Size> {
    Some((le16(b, 6)?, le16(b, 8)?))
}

/// The first chunk, after the 12 byte RIFF header and its own 8.
fn webp_size(b: &[u8]) -> Option<Size> {
    match b.get(12..16)? {
        b"VP8 " if b.get(23..26)? == b"\x9d\x01\x2a" => {
            Some((le16(b, 26)? & 0x3fff, le16(b, 28)? & 0x3fff))
        }
        b"VP8L" if *b.get(20)? == 0x2f => {
            let bits = bytes(b, 21).map(u32::from_le_bytes)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((le24(b, 24)? + 1, le24(b, 27)? + 1)),
        _ => None,
    }
}

/// The largest `ispe` box: an image made of tiles has one for the tile and
/// one for the whole.
fn avif_size(b: &[u8]) -> Option<Size> {
    const ISPE: &[u8] = b"\0\0\0\x14ispe";
    b.windows(ISPE.len())
        .enumerate()
        .filter(|(_, w)| *w == ISPE)
        .filter_map(|(at, _)| Some((be32(b, at + 12)?, be32(b, at + 16)?)))
        .max_by_key(|(w, h)| u64::from(*w) * u64::from(*h))
}

/// Width and height as the header states them; None when it cannot be read or
/// the type has none.
pub fn pixel_size(mime: &str, b: &[u8]) -> Option<Size> {
    match mime {
        "image/png" => png_size(b),
        "image/jpeg" => jpeg_size(b),
        "image/gif" => gif_size(b),
        "image/webp" => webp_size(b),
        "image/avif" => avif_size(b),
        _ => None,
    }
}

/// Refuse an image that would decode to more than 64 megapixels: a file of a
/// few KB can. An SVG has no pixels, and an AVIF without an `ispe` box passes;
/// for the other types an unreadable header means a broken file.
pub fn check_size(mime: &str, b: &[u8]) -> Result<(), String> {
    let (w, h) = match pixel_size(mime, b) {
        Some(size) => size,
        None if matches!(mime, SVG_MIME | "image/avif") => return Ok(()),
        None => return Err("could not read the size of the image: the file is damaged".into()),
    };
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(format!(
            "image is {w} x {h} pixels; the limit is {MEGAPIXELS} megapixels"
        ));
    }
    Ok(())
}

/// True for an SVG that cannot cost much more to draw than its size suggests.
///
/// A few KB of SVG can take gigabytes to draw (`<use>` of `<use>`, a filter on
/// a huge area), and the pane draws in the app's own webview. This is a scan
/// and not a parser: what it does not know is not plain. Comments, CDATA and
/// text count as markup, which only errs the safe way.
pub fn is_plain_svg(b: &[u8]) -> bool {
    if b.len() > PLAIN_SVG_BYTES {
        return false;
    }
    let Ok(text) = std::str::from_utf8(b) else {
        return false;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    without_declaration(text).is_some_and(|s| plain_markup(s, false) && plain_references(s))
}

/// The same rule for an `<svg>` element of an HTML page, from its start tag to
/// its end tag. HTML ignores the case of names.
pub fn is_plain_inline_svg(svg: &str) -> bool {
    plain_markup(svg, true) && plain_references(svg)
}

/// The text after a leading `<?xml ... ?>`. None when that names an encoding
/// other than UTF-8: the webview would read other characters than this does.
fn without_declaration(text: &str) -> Option<&str> {
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Some(text);
    };
    let (declaration, rest) = rest.split_once("?>")?;
    let declaration = declaration.to_ascii_lowercase();
    let utf8 = match declaration.split_once("encoding") {
        None => declaration.is_empty() || declaration.starts_with(|c: char| c.is_whitespace()),
        Some((_, value)) => {
            let value = value.trim_start().strip_prefix('=')?.trim_start();
            value.starts_with("\"utf-8\"") || value.starts_with("'utf-8'")
        }
    };
    utf8.then_some(rest)
}

/// Only known elements, no doctype, entity or processing instruction, groups
/// not nested too deeply, and nothing in a clip path that refers to another
/// one: each level of those multiplies the work.
fn plain_markup(s: &str, any_case: bool) -> bool {
    let (mut groups, mut clips) = (0usize, 0usize);
    // Up to here a closing tag may be inside a comment or CDATA and close
    // nothing.
    let mut hidden = 0;
    let end_of = |from: usize, mark: &str| s[from..].find(mark).map_or(s.len(), |i| from + i);
    for (at, _) in s.match_indices('<') {
        let tag = &s[at + 1..];
        if tag.starts_with("!--") {
            hidden = hidden.max(end_of(at, "-->"));
            continue;
        }
        if tag.starts_with("![CDATA[") {
            hidden = hidden.max(end_of(at, "]]>"));
            continue;
        }
        let (closing, tag) = match tag.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, tag),
        };
        // `!` and `?` end up here too, as names that are not on the list.
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or_default();
        let name = name.rsplit(':').next().unwrap_or_default();
        let Some(name) = PLAIN_ELEMENTS
            .into_iter()
            .find(|p| *p == name || any_case && p.eq_ignore_ascii_case(name))
        else {
            return false;
        };
        let open = match name {
            "svg" | "g" => &mut groups,
            "clipPath" => &mut clips,
            _ => &mut 0,
        };
        if !closing {
            *open += 1;
        } else if at >= hidden {
            *open = open.saturating_sub(1);
        }
        let until_next = tag.split('<').next().unwrap_or_default();
        if groups > PLAIN_GROUPS || (clips > 0 && until_next.to_ascii_lowercase().contains("url("))
        {
            return false;
        }
    }
    true
}

/// No filter, and `url(...)` only as a `#id` of the file itself in `fill`,
/// `stroke` or `clip-path`. Spellings that could hide either one (a CSS
/// escape, a character reference for an ASCII character or, in HTML, for the
/// bracket) are not plain.
fn plain_references(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    if ["filter", "\\", "&lpar"].iter().any(|x| s.contains(x)) {
        return false;
    }
    let hides_ascii = |(at, _): (usize, &str)| {
        let digits = s[at + 2..].split(';').next().unwrap_or_default();
        let code = match digits.strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => digits.parse(),
        };
        code.map_or(true, |c| c < 128)
    };
    if s.match_indices("&#").any(hides_ascii) {
        return false;
    }
    s.match_indices("url(").all(|(at, url)| {
        let local = s[at + url.len()..]
            .strip_prefix('#')
            .and_then(|r| r.split_once(')'))
            .is_some_and(|(id, _)| {
                !id.is_empty()
                    && id
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
            });
        // `fill="url(`, or `fill:url(` in a style.
        let before = s[..at].trim_end();
        let before = before.strip_suffix(['"', '\'']).unwrap_or(before);
        let property = before
            .trim_end()
            .strip_suffix(['=', ':'])
            .unwrap_or_default()
            .trim_end()
            .rsplit(|c: char| c.is_whitespace() || matches!(c, ';' | '"' | '\''))
            .next();
        local && matches!(property, Some("fill" | "stroke" | "clip-path"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

    fn ftyp(brands: &[&[u8; 4]]) -> Vec<u8> {
        let mut b = ((8 + 4 * brands.len()) as u32).to_be_bytes().to_vec();
        b.extend(b"ftyp");
        brands.iter().for_each(|x| b.extend(*x));
        b.extend(b"\0\0\0\x08avif"); // the next box must not count
        b
    }

    #[test]
    fn sniffs_raster_images_by_magic() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n.."), Some("image/png"));
        assert_eq!(sniff(b"\xff\xd8\xff\xe0..JFIF"), Some("image/jpeg"));
        assert_eq!(sniff(b"GIF87a.."), Some("image/gif"));
        assert_eq!(sniff(b"GIF89a.."), Some("image/gif"));
        assert_eq!(sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        let zero = b"\0\0\0\0";
        for brands in [
            &[b"avif", zero, b"mif1"][..],
            &[b"avis", zero],
            &[b"mif1", zero, b"miaf", b"avif"],
        ] {
            assert_eq!(sniff(&ftyp(brands)), Some("image/avif"));
        }
        // avif as the minor version is not a brand.
        assert_eq!(sniff(&ftyp(&[b"heic", b"avif", b"mif1"])), None);
        for bad in [
            &b""[..],
            b"\x89PNG",
            b"RIFF\x10\0\0\0WAVEfmt ",
            b"RIFF",
            b"\0\0\0\x02ftypavif",
            b"\xff\xff\xff\xffftyp",
            b"%PDF-1.7",
            b"plain text",
        ] {
            assert_eq!(sniff(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn sniffs_svg_text() {
        for ok in [
            SVG,
            "<svg>",
            "\u{feff}<svg\n width='1'></svg>",
            "<?xml version=\"1.0\"?>\n<!-- a > b <svg> -->\n<svg></svg>",
            "<?xml version=\"1.0\"?><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"a>b\"><svg/>",
            "<!doctype svg [ <!ENTITY a \"]>\"> ]>\n<!-- x --><svg/>",
        ] {
            assert_eq!(sniff(ok.as_bytes()), Some(SVG_MIME), "{ok}");
        }
        for bad in [
            "<html><svg></svg></html>",
            "<!doctype html><html><svg/></html>",
            "<svgfoo>",
            "<svg",
            "<!-- never closed <svg>",
            "<?xml <svg>",
            "<!DOCTYPE svg [ <svg>",
            "text <svg>",
            "<!doctyp\u{e9}",
        ] {
            assert_eq!(sniff(bad.as_bytes()), None, "{bad}");
        }
        assert_eq!(sniff(b"<svg>\xff</svg>"), None);
    }

    /// A header of each type and the size it states.
    fn headers() -> Vec<(&'static str, Vec<u8>, Size)> {
        let webp = |chunk: &[u8]| [b"RIFF\0\0\0\0WEBP", chunk].concat();
        let vp8l: u32 = (300 - 1) | ((200 - 1) << 14);
        vec![
            (
                "image/png",
                b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x01\x2c\0\0\0\xc8".to_vec(),
                (300, 200),
            ),
            (
                "image/jpeg",
                // JFIF, a stray byte, fill bytes, DHT, then a progressive SOF.
                b"\xff\xd8\xff\xe0\0\x04\xff\xc0\x07\xff\xff\xc4\0\x03x\xff\xc2\0\x11\x08\0\xc8\x01\x2c"
                    .to_vec(),
                (300, 200),
            ),
            ("image/gif", b"GIF89a\x2c\x01\xc8\0".to_vec(), (300, 200)),
            (
                "image/webp",
                // The top two bits are the scaling, not the size.
                webp(b"VP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x2c\x41\xc8\x80"),
                (300, 200),
            ),
            (
                "image/webp",
                webp(&[b"VP8L\0\0\0\0\x2f", &vp8l.to_le_bytes()[..]].concat()),
                (300, 200),
            ),
            (
                "image/webp",
                webp(b"VP8X\x0a\0\0\0\0\0\0\0\x2b\x01\0\xc7\0\0"),
                (300, 200),
            ),
        ]
    }

    #[test]
    fn reads_the_size_of_each_type_and_survives_truncation() {
        for (mime, b, want) in headers() {
            assert_eq!(sniff(&b), Some(mime));
            assert_eq!(pixel_size(mime, &b), Some(want), "{mime}");
            assert_eq!(check_size(mime, &b), Ok(()));
            for len in 0..b.len() {
                assert_eq!(pixel_size(mime, &b[..len]), None, "{mime} cut to {len}");
                assert!(check_size(mime, &b[..len]).is_err());
            }
        }
    }

    #[test]
    fn jpeg_without_a_frame_header_has_no_size() {
        for b in [
            &b"\xff\xd8\xff\xda\0\x04\xff\xc0\0\x11\x08\0\x01\0\x01"[..],
            b"\xff\xd8\xff\xd9\xff\xc0\0\x11\x08\0\x01\0\x01",
            b"\xff\xd8\xff\xe0\0\0\xff\xc0\0\x11\x08\0\x01\0\x01",
            b"\xff\xd8\xff\xe0\xff\xff",
            b"\xff\xd8\xff\xff\xff",
        ] {
            assert_eq!(jpeg_size(b), None, "{b:?}");
        }
    }

    #[test]
    fn avif_takes_the_largest_ispe_or_passes() {
        let ispe = |w: u32, h: u32| {
            let mut b = b"\0\0\0\x14ispe\0\0\0\0".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b
        };
        let head = ftyp(&[b"avif", b"\0\0\0\0"]);
        assert_eq!(check_size("image/avif", &head), Ok(()));
        let b = [head, ispe(512, 512), ispe(9000, 9000), ispe(64, 64)].concat();
        assert_eq!(avif_size(&b), Some((9000, 9000)));
        assert!(check_size("image/avif", &b).is_err());
        for len in 0..b.len() {
            let _ = check_size("image/avif", &b[..len]);
        }
        assert_eq!(avif_size(&ispe(1, 1)[..19]), None);
    }

    #[test]
    fn refuses_more_than_64_megapixels() {
        let png = |w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            check_size("image/png", &b)
        };
        assert_eq!(png(8000, 8000), Ok(()));
        assert_eq!(
            png(20000, 20000).unwrap_err(),
            "image is 20000 x 20000 pixels; the limit is 64 megapixels"
        );
        assert!(png(8001, 8000).is_err());
        assert!(png(u32::MAX, u32::MAX).is_err());
        assert_eq!(check_size(SVG_MIME, SVG.as_bytes()), Ok(()));
    }

    fn plain(body: &str) -> bool {
        is_plain_svg(format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>").as_bytes())
    }

    #[test]
    fn shapes_text_and_gradients_are_plain() {
        for body in [
            "",
            r#"<g id="a"><path d="M0 0L1 1"/><rect width="1"/><circle r="1"/><ellipse/></g>"#,
            "<line/><polyline/><polygon/><title>A &amp; B</title><desc>c</desc>",
            "<text x='1'><tspan>caf\u{e9} &#8217;&#x2019;</tspan></text>",
            r##"<defs><linearGradient id="g"><stop offset="0"/></linearGradient></defs><rect fill="url(#g)"/>"##,
            r##"<radialGradient id="g"/><rect stroke = 'url(#g)' style="opacity:.5;fill: url(#g-1)"/>"##,
            r##"<clipPath id="c"><rect/></clipPath><g clip-path="url(#c)"><path/></g>"##,
            "<!-- made by hand --><path/>",
        ] {
            assert!(plain(body), "{body}");
        }
        for file in [
            SVG.to_owned(),
            format!("\u{feff}{SVG}"),
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n{SVG}"),
            format!("<?xml version='1.0'?>{SVG}"),
            r#"<svg:svg xmlns:svg="http://www.w3.org/2000/svg"><svg:g/></svg:svg>"#.to_owned(),
        ] {
            assert!(is_plain_svg(file.as_bytes()), "{file}");
        }
    }

    #[test]
    fn other_elements_are_not_plain() {
        for name in [
            "use",
            "svg:use",
            "pattern",
            "filter",
            "feGaussianBlur",
            "mask",
            "marker",
            "image",
            "foreignObject",
            "style",
            "script",
            "symbol",
            "animate",
            "animateTransform",
            "animateMotion",
            "set",
            "a",
            "switch",
            "textPath",
            // XML names are case-sensitive.
            "RECT",
            "lineargradient",
            // Not a name at all.
            " rect",
            "g<use",
        ] {
            assert!(!plain(&format!("<{name}/>")), "{name}");
            assert!(
                !plain(&format!("<g><{name} id='a'></{name}></g>")),
                "{name}"
            );
        }
        assert!(!plain("<!-- <use/> -->"));
        assert!(!plain("<![CDATA[<use/>]]>"));
    }

    #[test]
    fn declarations_and_encodings_that_are_not_plain() {
        for head in [
            "<!DOCTYPE svg>",
            "<!doctype svg>",
            "<!DOCTYPE svg [<!ENTITY a \"b\">]>",
            "<!ENTITY a \"b\">",
            "<?xml-stylesheet href=\"a.css\"?>",
            "<?xml version=\"1.0\"?><?php ?>",
            "<?xml version=\"1.0\"?><?xml version=\"1.0\"?>",
            " <?xml version=\"1.0\"?>",
            "<?xml version=\"1.0\" encoding=\"UTF-7\"?>",
            "<?xml version=\"1.0\" encoding=\"iso-2022-jp\"?>",
            "<?xml version=\"1.0\" encoding",
        ] {
            assert!(!is_plain_svg(format!("{head}{SVG}").as_bytes()), "{head}");
        }
        for bom in [true, false] {
            let text = format!("{}{SVG}", if bom { "\u{feff}" } else { "" });
            let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            assert!(!is_plain_svg(&le) && !is_plain_svg(&be));
        }
        assert!(!is_plain_svg(b"<svg>\xff</svg>"));
    }

    #[test]
    fn a_plain_svg_is_at_most_1_mib() {
        let pad = " ".repeat(PLAIN_SVG_BYTES - SVG.len());
        assert!(is_plain_svg(format!("{SVG}{pad}").as_bytes()));
        assert!(!is_plain_svg(format!("{SVG}{pad} ").as_bytes()));
    }

    #[test]
    fn filters_and_other_references_are_not_plain() {
        for attr in [
            r##"filter="url(#f)""##,
            r##"style="filter:blur(9px)""##,
            r##"style="FILTER: blur(9px)""##,
            r##"style="backdrop-filter:blur(9px)""##,
            r##"style="f\69lter:blur(9px)""##,
            r##"style="&#102;ilter:blur(9px)""##,
            r##"style="&#x66;ilter:blur(9px)""##,
            r##"style="&#x0000066;ilter:blur(9px)""##,
            r##"fill="url(http://x)""##,
            r##"fill="url(http://x#g)""##,
            r##"fill="url(data:image/png;base64,AA)""##,
            r##"fill="URL(//x)""##,
            r##"fill="url('#g')""##,
            r##"fill="url( #g)""##,
            r##"fill="url(#g""##,
            r##"fill="url(#)""##,
            r##"mask="url(#m)""##,
            r##"style="mask:url(#m)""##,
            r##"style="background-fill:url(#m)""##,
            r##"marker-end="url(#m)""##,
            r##"cursor="url(#m)""##,
        ] {
            assert!(!plain(&format!("<rect {attr}/>")), "{attr}");
        }
    }

    #[test]
    fn nesting_that_multiplies_the_work_is_not_plain() {
        let nested = |n: usize| format!("{}{}", "<g opacity='.9'>".repeat(n), "</g>".repeat(n));
        // The outer svg counts.
        assert!(plain(&nested(PLAIN_GROUPS - 1)));
        assert!(!plain(&nested(PLAIN_GROUPS)));
        // Side by side is fine.
        assert!(plain(&"<g></g>".repeat(1000)));
        // A closing tag in a comment closes nothing.
        assert!(!plain(&"<g><!-- </g> -->".repeat(PLAIN_GROUPS)));

        for clips in [
            "<clipPath id='a'><path clip-path='url(#b)'/></clipPath>",
            "<clipPath id='a' clip-path='url(#b)'/>",
            "<clipPath id='a'><!-- </clipPath> --><path clip-path='url(#b)'/></clipPath>",
            "<clipPath id='a'><![CDATA[</clipPath>]]><path clip-path='url(#b)'/></clipPath>",
        ] {
            assert!(!plain(clips), "{clips}");
        }
    }
}
