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

/// Refuse an image that would decode to more than 64 megapixels: a file of a
/// few KB can. An SVG has no pixels, and an AVIF without an `ispe` box passes;
/// for the other types an unreadable header means a broken file.
pub fn check_size(mime: &str, b: &[u8]) -> Result<(), String> {
    let size = match mime {
        "image/png" => png_size(b),
        "image/jpeg" => jpeg_size(b),
        "image/gif" => gif_size(b),
        "image/webp" => webp_size(b),
        "image/avif" => match avif_size(b) {
            None => return Ok(()),
            size => size,
        },
        _ => return Ok(()),
    };
    let (w, h) = size.ok_or("could not read the size of the image: the file is damaged")?;
    if u64::from(w) * u64::from(h) > MEGAPIXELS * 1_000_000 {
        return Err(format!(
            "image is {w} x {h} pixels; the limit is {MEGAPIXELS} megapixels"
        ));
    }
    Ok(())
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

    fn size(mime: &str, b: &[u8]) -> Option<Size> {
        match mime {
            "image/png" => png_size(b),
            "image/jpeg" => jpeg_size(b),
            "image/gif" => gif_size(b),
            "image/webp" => webp_size(b),
            _ => avif_size(b),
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
}
