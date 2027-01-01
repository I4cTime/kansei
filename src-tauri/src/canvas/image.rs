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
/// The most frames of a GIF that are looked at; one with more is refused.
const GIF_FRAMES: usize = 10_000;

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
/// Elements that are drawn dashed, and the shortest dash or gap: each dash of a
/// line is a shape of its own to draw.
const PLAIN_DASHED: usize = 200;
const PLAIN_DASH: f64 = 0.5;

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
    has_brand(b, b"avif") || has_brand(b, b"avis")
}

/// Whether the `ftyp` box at the start names `brand`, as major or compatible.
fn has_brand(b: &[u8], brand: &[u8; 4]) -> bool {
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
        .any(|(i, b)| i != 1 && b == brand)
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

/// The box around the logical screen and every frame, and the number of frames
/// (one more than [`GIF_FRAMES`] when there are too many). A decoder may grow
/// the screen to fit a frame. None when the blocks do not add up to the trailer.
fn gif_size(b: &[u8]) -> Option<(Size, usize)> {
    /// Bytes of the colour table that a flags byte announces.
    fn table(flags: u8) -> usize {
        if flags & 0x80 == 0 {
            0
        } else {
            3 << ((flags & 7) + 1)
        }
    }

    /// Past the data blocks at `at`, up to and with the empty one. Blocks
    /// shorter than `least` are refused.
    fn skip(b: &[u8], mut at: usize, least: u8) -> Option<usize> {
        loop {
            let len = *b.get(at)?;
            at += 1 + usize::from(len);
            match len {
                0 => return Some(at),
                _ if len < least => return None,
                _ => {}
            }
        }
    }

    let (mut w, mut h) = (le16(b, 6)?, le16(b, 8)?);
    let mut frames = 0;
    let mut at = 13 + table(*b.get(10)?);
    loop {
        match *b.get(at)? {
            0x3b => return Some(((w, h), frames)),
            // An extension: its label, then data blocks. WebKit reads at least
            // 4 bytes of a graphic control and 3 of each loop block, whatever
            // length they state, and would see other blocks after a short one.
            0x21 => {
                let first = *b.get(at + 2)?;
                let data = b.get(at + 3..at + 3 + usize::from(first))?;
                let least = match *b.get(at + 1)? {
                    0xf9 if first < 4 => return None,
                    0xff if matches!(data, b"NETSCAPE2.0" | b"ANIMEXTS1.0") => 3,
                    _ => 0,
                };
                at = match first {
                    0 => at + 3,
                    _ => skip(b, at + 3 + usize::from(first), least)?,
                };
            }
            // A frame: where it is, its colour table, a byte for the decoder,
            // then data blocks.
            0x2c => {
                frames += 1;
                if frames > GIF_FRAMES {
                    return Some(((w, h), frames));
                }
                w = w.max(le16(b, at + 1)? + le16(b, at + 5)?);
                h = h.max(le16(b, at + 3)? + le16(b, at + 7)?);
                at = skip(b, at + 11 + table(*b.get(at + 9)?), 0)?;
            }
            _ => return None,
        }
    }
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

/// The largest `ispe` box in the `meta` box: an image made of tiles has one for
/// the tile and one for the whole. What could hide a size is refused: a
/// sequence, which has its sizes elsewhere, no `ispe` at all, and one that is
/// not written the plain way or is below a box with a 64-bit size. Every `ispe`
/// in `meta` counts, wherever it is.
fn avif_size(b: &[u8]) -> Result<Size, String> {
    if has_brand(b, b"avis") {
        return Err("AVIF image sequences are not supported, only still images".into());
    }
    let large = || Err("AVIF with 64-bit box sizes around its image size is not supported".into());
    let mut found = false;
    let mut largest: Option<Size> = None;
    let mut at = 0;
    while at < b.len() {
        let rest = &b[at..];
        let is_meta = rest.get(4..8) == Some(b"meta");
        let size = match be32(rest, 0) {
            Some(1) if is_meta => return large(),
            Some(1) => bytes(rest, 8).and_then(|v| usize::try_from(u64::from_be_bytes(v)).ok()),
            // Up to the end of the file.
            Some(0) => Some(rest.len()),
            size => size.map(|s| s as usize),
        };
        // Bad data after the `meta` box, such as a cut off picture, hides
        // nothing.
        let Some(body) = size.and_then(|size| rest.get(8..size)) else {
            if found {
                break;
            }
            return Err(DAMAGED.into());
        };
        if is_meta {
            found = true;
            for (i, name) in body.windows(4).enumerate() {
                let size = i.checked_sub(4).and_then(|i| be32(body, i));
                match name {
                    b"iprp" | b"ipco" if size == Some(1) => return large(),
                    b"ispe" => {
                        // After the name: version and flags, width, height.
                        let size = be32(body, i + 8)
                            .zip(be32(body, i + 12))
                            .filter(|_| size == Some(20))
                            .ok_or("AVIF states its image size in a form that is not supported")?;
                        largest = largest
                            .into_iter()
                            .chain([size])
                            .max_by_key(|(w, h)| u64::from(*w) * u64::from(*h));
                    }
                    _ => {}
                }
            }
        }
        at += 8 + body.len();
    }
    largest.ok_or_else(|| "AVIF that does not state its image size is not supported".into())
}

const DAMAGED: &str = "could not read the size of the image: the file is damaged";

/// Refuse an image that would decode to more than 64 megapixels: a file of a
/// few KB can. An SVG has no pixels; for the other types a size that cannot be
/// read is a reason to refuse the file.
pub fn check_size(mime: &str, b: &[u8]) -> Result<(), String> {
    let size = match mime {
        "image/png" => png_size(b),
        "image/jpeg" => jpeg_size(b),
        "image/gif" => match gif_size(b) {
            Some((_, frames)) if frames > GIF_FRAMES => {
                return Err(format!("GIF has more than {GIF_FRAMES} frames"));
            }
            size => size.map(|(size, _)| size),
        },
        "image/webp" => webp_size(b),
        "image/avif" => Some(avif_size(b)?),
        _ => return Ok(()),
    };
    let (w, h) = size.ok_or(DAMAGED)?;
    if u64::from(w) * u64::from(h) > MEGAPIXELS * 1_000_000 {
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
    without_declaration(text).is_some_and(|s| plain_markup(s) && plain_references(s))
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
/// one: each level of those multiplies the work. Few dashed elements, with no
/// tiny dashes.
fn plain_markup(s: &str) -> bool {
    let (mut groups, mut clips) = (0usize, 0usize);
    let mut dashed = 0;
    // The depth of the outermost open group that is dashed: what is in it
    // takes that over.
    let mut dashed_group: Option<usize> = None;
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
        if !PLAIN_ELEMENTS.contains(&name) {
            return false;
        }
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
        let until_next = until_next.to_ascii_lowercase();
        if groups > PLAIN_GROUPS || (clips > 0 && until_next.contains("url(")) {
            return false;
        }
        let Some(own_dash) = plain_dash(&until_next) else {
            return false;
        };
        dashed_group = dashed_group.filter(|depth| groups >= *depth);
        if own_dash && matches!(name, "svg" | "g") {
            dashed_group = dashed_group.or(Some(groups));
        }
        if !closing && (own_dash || dashed_group.is_some()) {
            dashed += 1;
        }
        // See `pathLength` in `plain_dash`.
        let other_unit = dashed_group.is_some() && until_next.contains("pathlength");
        if dashed > PLAIN_DASHED || other_unit {
            return false;
        }
    }
    true
}

/// Whether a tag, in lower case, sets a dash array; None when that has a value
/// below [`PLAIN_DASH`] or one this cannot read.
fn plain_dash(tag: &str) -> Option<bool> {
    let mut dashed = false;
    for (at, name) in tag.match_indices("stroke-dasharray") {
        // `stroke-dasharray="4 2"`, or `stroke-dasharray:4 2` in a style.
        let rest = tag[at + name.len()..].trim_start();
        let value = if let Some(value) = rest.strip_prefix('=') {
            let value = value.trim_start();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            value[1..].split(quote).next()?
        } else {
            rest.strip_prefix(':')?
                .split([';', '"', '\'', '>'])
                .next()?
        };
        let value = value.trim();
        if value == "none" {
            continue;
        }
        let lengths = value
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|v| !v.is_empty())
            .map(|v| v.strip_suffix("px").unwrap_or(v).parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()?;
        // Nothing but zeros is a solid line, and so is no value at all.
        if lengths.iter().all(|v| *v == 0.0) {
            continue;
        }
        // Not finite: NaN is not a length either.
        if !lengths.iter().all(|v| v.is_finite() && *v >= PLAIN_DASH) {
            return None;
        }
        dashed = true;
    }
    // `pathLength` changes the unit of the dashes.
    (!dashed || !tag.contains("pathlength")).then_some(dashed)
}

/// No filter, and `url(...)` only as a `#id` of the file itself in `fill`,
/// `stroke` or `clip-path`. Spellings that could hide either one (a CSS
/// escape, a character reference for an ASCII character) are not plain.
fn plain_references(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    if s.contains("filter") || s.contains('\\') {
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
            (
                "image/gif",
                b"GIF89a\x2c\x01\xc8\0\0\0\0\x3b".to_vec(),
                (300, 200),
            ),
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

    fn size(mime: &str, b: &[u8]) -> Option<Size> {
        match mime {
            "image/png" => png_size(b),
            "image/jpeg" => jpeg_size(b),
            "image/gif" => gif_size(b).map(|(size, _)| size),
            "image/webp" => webp_size(b),
            _ => avif_size(b).ok(),
        }
    }

    #[test]
    fn reads_the_size_of_each_type_and_survives_truncation() {
        for (mime, b, want) in headers() {
            assert_eq!(sniff(&b), Some(mime));
            assert_eq!(size(mime, &b), Some(want), "{mime}");
            assert_eq!(check_size(mime, &b), Ok(()));
            for len in 0..b.len() {
                assert_eq!(size(mime, &b[..len]), None, "{mime} cut to {len}");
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

    /// A GIF with a 10 x 10 screen, no global colours and these blocks.
    fn gif(blocks: &[&[u8]]) -> Vec<u8> {
        [b"GIF89a\x0a\0\x0a\0\0\0\0", &blocks.concat()[..]].concat()
    }

    fn gif_frame(x: u16, y: u16, w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0x2c];
        [x, y, w, h].iter().for_each(|v| b.extend(v.to_le_bytes()));
        // No colours, code size 2, one block of data.
        b.extend(b"\0\x02\x02\x4c\x01\0");
        b
    }

    #[test]
    fn a_gif_is_as_large_as_its_largest_frame() {
        let end = b"\x3b";
        let control = b"\x21\xf9\x04\0\0\0\0\0";
        let repeat = b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0";
        let small = gif_frame(0, 0, 10, 10);
        // A frame with two local colours that look like other blocks.
        let mut coloured = gif_frame(0, 0, 20, 5);
        coloured[9] = 0x80;
        coloured.splice(10..10, *b"\x3b\x2c\x21\x3b\x2c\x21");
        for (blocks, want) in [
            (&[&end[..]][..], (10, 10)),
            (&[&small, end], (10, 10)),
            (&[repeat, control, &small, control, &small, end], (10, 10)),
            (&[&coloured, &gif_frame(0, 0, 1, 30), end], (20, 30)),
            (&[&small, &gif_frame(5, 7, 9, 9), end], (14, 16)),
            (
                &[&small, &gif_frame(u16::MAX, 0, u16::MAX, 1), end],
                (131_070, 10),
            ),
            // A comment, an empty extension, and bytes after the end.
            (
                &[b"\x21\xfe\x02\x2c\x3b\x01\x21\0", &small, end, b"junk"],
                (10, 10),
            ),
            (&[b"\x21\xfe\0", &small, end], (10, 10)),
            (&[b"\x21\xff\x03XMP\x01a\0", &small, end], (10, 10)),
        ] {
            let b = gif(blocks);
            assert_eq!(gif_size(&b).map(|(size, _)| size), Some(want), "{b:?}");
            assert_eq!(check_size("image/gif", &b), Ok(()));
        }
        // 128 global colours.
        let mut b = gif(&[&[0x3b; 3 * 128], &gif_frame(0, 0, 99, 1), end]);
        b[10] = 0x86;
        assert_eq!(gif_size(&b), Some(((99, 10), 1)));

        let b = gif(&[&small, &gif_frame(1000, 0, 8000, 8000), end]);
        assert_eq!(
            check_size("image/gif", &b).unwrap_err(),
            "image is 9000 x 8000 pixels; the limit is 64 megapixels"
        );
    }

    #[test]
    fn a_gif_with_bad_blocks_is_refused() {
        let end = b"\x3b";
        let frame = gif_frame(0, 0, 1, 1);
        let huge = gif_frame(0, 0, 60_000, 60_000);
        for blocks in [
            // Neither a block nor the end.
            &[&b"\0"[..], &frame, end][..],
            &[&frame, b"\x01", end],
            // No end.
            &[],
            &[&frame],
            // A short control or loop block, which would hide the next frame.
            &[b"\x21\xf9\0", &huge, end],
            &[b"\x21\xf9\x01\0\0", &huge, end],
            &[b"\x21\xff\x0bNETSCAPE2.0\x01\x01\0", &huge, end],
            &[b"\x21\xff\x0bANIMEXTS1.0\x03\x01\0\0\x02\0\0\0", &huge, end],
        ] {
            let b = gif(blocks);
            assert_eq!(check_size("image/gif", &b), Err(DAMAGED.into()), "{b:?}");
        }
        let b = gif(&[b"\x21\xf9\x04\0\0\0\0\0", &frame, end]);
        for len in 0..b.len() {
            assert_eq!(check_size("image/gif", &b[..len]), Err(DAMAGED.into()));
        }

        let many = |n: usize| check_size("image/gif", &gif(&[&frame.repeat(n), end]));
        assert_eq!(many(GIF_FRAMES), Ok(()));
        assert_eq!(
            many(GIF_FRAMES + 1).unwrap_err(),
            "GIF has more than 10000 frames"
        );
    }

    fn mp4_box(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(8 + body.len() as u32).to_be_bytes()[..], name, body].concat()
    }

    /// The same box with its size in 64 bits.
    fn large_box(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = (16 + body.len() as u64).to_be_bytes();
        [b"\0\0\0\x01", &name[..], &size, body].concat()
    }

    fn ispe(w: u32, h: u32) -> Vec<u8> {
        let body = [[0; 4], w.to_be_bytes(), h.to_be_bytes()].concat();
        mp4_box(b"ispe", &body)
    }

    #[test]
    fn avif_has_to_state_its_size_the_plain_way() {
        type Make = fn(&[u8; 4], &[u8]) -> Vec<u8>;
        let meta = |make: [Make; 3], ispe: &[u8]| {
            let [meta, iprp, ipco] = make;
            let body = iprp(b"iprp", &ipco(b"ipco", ispe));
            meta(b"meta", &[b"\0\0\0\0", &body[..]].concat())
        };
        let plain = |ispe: &[u8]| meta([mp4_box; 3], ispe);
        let head = ftyp(&[b"avif", b"\0\0\0\0", b"mif1"]);
        let check =
            |boxes: &[&[u8]]| check_size("image/avif", &[&head, &boxes.concat()[..]].concat());
        let good = plain(&[ispe(512, 512), ispe(4000, 3000)].concat());
        let data = mp4_box(b"mdat", b"..ispe..");

        for boxes in [
            &[&good[..]][..],
            &[&good, &data],
            &[&data, &good],
            // A large box that is not on the way, and a last one without size.
            &[&large_box(b"mdat", b"x"), &good],
            &[&good, b"\0\0\0\0mdat..."],
            // A picture that is cut off.
            &[&good, b"\0\0\x10\0mdat..."],
            &[&good, b"\0"],
        ] {
            assert_eq!(check(boxes), Ok(()), "{boxes:?}");
        }
        assert_eq!(
            check(&[&data, &plain(&ispe(9000, 9000))]).unwrap_err(),
            "image is 9000 x 9000 pixels; the limit is 64 megapixels"
        );

        let odd = "AVIF states its image size in a form that is not supported";
        let large = "AVIF with 64-bit box sizes around its image size is not supported";
        let huge = ispe(60_000, 60_000);
        let size = |n: u32| [&n.to_be_bytes(), &huge[4..]].concat();
        for (boxes, want) in [
            (plain(&large_box(b"ispe", &huge[8..])), odd),
            (
                plain(&mp4_box(b"ispe", &[&huge[8..], b"\0\0\0\0"].concat())),
                odd,
            ),
            (plain(&size(0)), odd),
            (plain(&size(19)), odd),
            (plain(&size(20)[..19]), odd),
            // Next to a plain one.
            (plain(&[ispe(1, 1), size(21)].concat()), odd),
            (mp4_box(b"meta", b"ispe"), odd),
            (meta([large_box, mp4_box, mp4_box], &huge), large),
            (meta([mp4_box, large_box, mp4_box], &huge), large),
            (meta([mp4_box, mp4_box, large_box], &huge), large),
            (b"\0\0\0\x07free".to_vec(), DAMAGED),
            (b"\0\0\x01\0meta....".to_vec(), DAMAGED),
            (
                b"\0\0\0\x01free\xff\xff\xff\xff\xff\xff\xff\xff".to_vec(),
                DAMAGED,
            ),
            (b"\0\0".to_vec(), DAMAGED),
        ] {
            assert_eq!(check(&[&boxes]), Err(want.into()), "{boxes:?}");
        }

        for brands in [
            &[b"avis", b"\0\0\0\0"][..],
            &[b"avif", b"\0\0\0\0", b"mif1", b"avis"],
        ] {
            assert_eq!(
                check_size("image/avif", &[ftyp(brands), good.clone()].concat()).unwrap_err(),
                "AVIF image sequences are not supported, only still images"
            );
        }
    }

    #[test]
    fn avif_takes_the_largest_ispe_and_needs_one() {
        let head = ftyp(&[b"avif", b"\0\0\0\0"]);
        let sizes = [ispe(512, 512), ispe(9000, 9000), ispe(64, 64)].concat();
        let b = [&head[..], &mp4_box(b"meta", &sizes)].concat();
        assert_eq!(avif_size(&b), Ok((9000, 9000)));
        for len in 0..b.len() {
            assert!(check_size("image/avif", &b[..len]).is_err(), "{len}");
        }
        // One outside the `meta` box is not the size of anything.
        let stray = mp4_box(b"mdat", &ispe(1, 1));
        let empty = mp4_box(b"meta", b"\0\0\0\0");
        for boxes in [
            &[][..],
            &[&empty[..]],
            &[&ispe(1, 1)],
            &[&stray, &empty],
            &[&empty, &stray],
            &[&empty, b"\0"],
        ] {
            assert_eq!(
                check_size("image/avif", &[&head, &boxes.concat()[..]].concat()).unwrap_err(),
                "AVIF that does not state its image size is not supported"
            );
        }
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
    fn ordinary_dashes_are_plain() {
        for dash in [
            r#"stroke-dasharray="4 2""#,
            r#"stroke-dasharray="6,3""#,
            r#"stroke-dasharray = '5.55, 2.4'"#,
            r#"stroke-dasharray=".5 1e1 3px""#,
            r#"stroke-dasharray="none""#,
            r#"stroke-dasharray="""#,
            // A solid line.
            r#"stroke-dasharray="0""#,
            r#"stroke-dasharray="0,0" pathLength="9""#,
            r#"style="fill:none;stroke-dasharray: 3.7,1.6;stroke-dashoffset:0""#,
            r#"style="stroke-dasharray:none""#,
            r#"stroke-dashoffset="0.1""#,
            r#"pathLength="100""#,
        ] {
            assert!(plain(&format!("<path {dash}/>")), "{dash}");
            assert!(plain(&format!("<g {dash}><path/></g>")), "{dash}");
        }
    }

    #[test]
    fn tiny_and_odd_dashes_are_not_plain() {
        for dash in [
            r#"stroke-dasharray="0.49""#,
            r#"stroke-dasharray="4 0.1""#,
            r#"stroke-dasharray="0 4""#,
            r#"stroke-dasharray="1e-3""#,
            r#"stroke-dasharray="4 -2""#,
            r#"stroke-dasharray="nan""#,
            r#"stroke-dasharray="inf""#,
            r#"stroke-dasharray="1%""#,
            r#"stroke-dasharray="1em""#,
            r#"stroke-dasharray=4"#,
            r#"stroke-dasharray"#,
            r#"style="stroke-dasharray:.1""#,
            r#"style="STROKE-DASHARRAY : 0.1px""#,
            r#"style="stroke-dasharray:4;stroke-dasharray:.1""#,
            r#"style="stroke-dasharray:var(--a)""#,
            r#"style="stroke-dasharray:/**/.1""#,
            r#"style="stroke-dasharray/**/:.1""#,
            r#"stroke-dasharray="4" pathLength="1e9""#,
        ] {
            assert!(!plain(&format!("<path {dash}/>")), "{dash}");
            assert!(!plain(&format!("<g {dash}><path/></g>")), "{dash}");
        }
    }

    #[test]
    fn many_dashed_elements_are_not_plain() {
        let line = r#"<path stroke-dasharray="4 2"/>"#;
        assert!(plain(&line.repeat(PLAIN_DASHED)));
        assert!(!plain(&line.repeat(PLAIN_DASHED + 1)));
        assert!(plain(
            &r#"<path stroke-dasharray="none"/><path stroke-dasharray="0"/>"#.repeat(1000)
        ));
        // The elements of a dashed group are dashed, the group counts as one.
        let group = |n: usize| {
            let paths = "<path/>".repeat(n);
            format!(r#"<g style="stroke-dasharray:4"><g>{paths}</g></g>"#)
        };
        assert!(plain(&group(PLAIN_DASHED - 2)));
        assert!(!plain(&group(PLAIN_DASHED - 1)));
        assert!(!plain(
            r#"<g stroke-dasharray="4"><path pathLength="1e9"/></g>"#
        ));
        // What comes after the group is not.
        assert!(plain(&format!("{}{}", group(10), "<path/>".repeat(1000))));
        assert!(!is_plain_svg(
            format!(
                r#"<svg stroke-dasharray="4">{}</svg>"#,
                "<path/>".repeat(PLAIN_DASHED)
            )
            .as_bytes()
        ));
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
