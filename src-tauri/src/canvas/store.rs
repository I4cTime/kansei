//! Cards on disk: the types, the rules every producer goes through ([`add`]),
//! and reading, deleting and trimming them.
//!
//! A card dir is written under a `.tmp-` name and renamed into place, and
//! renamed away before it is deleted, so a reader sees a whole card or none.

use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{TMP_PREFIX, create_private_dir, valid_card_id};

/// A canvas keeps this many cards, the newest.
const MAX_CARDS: usize = 200;
const MAX_TITLE_CHARS: usize = 200;
const MIB: u64 = 1024 * 1024;
const MAX_IMAGE: u64 = 32 * MIB;
/// A `card.json` is a few hundred bytes; anything over this is not ours.
const MAX_CARD_JSON: u64 = 64 * 1024;
/// The largest time a 13 digit card id can hold.
const MAX_ID_MS: u64 = 9_999_999_999_999;
pub const SVG_MIME: &str = "image/svg+xml";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Chart,
    Document,
    Page,
    Media,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Image,
        Kind::Chart,
        Kind::Document,
        Kind::Page,
        Kind::Media,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Image => "image",
            Kind::Chart => "chart",
            Kind::Document => "document",
            Kind::Page => "page",
            Kind::Media => "media",
        }
    }
}

/// Who pushed the card.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Cli,
    Mcp,
    Hook,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Media {
    Audio,
    Video,
}

/// `card.json`, and what `canvas_list` returns.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CanvasCard {
    pub v: u32,
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub created_ms: u64,
    pub source: Source,
    pub mime: String,
    pub bytes: u64,
    /// Images only: the auto-show hook's duplicate check.
    pub sha256: Option<String>,
    /// The absolute path the content was read from; null for inline content.
    pub origin: Option<String>,
    pub media: Option<Media>,
}

/// Where a new card's content comes from.
pub enum Input {
    File(PathBuf),
    Inline(Box<dyn Read>),
}

pub struct NewCard {
    pub kind: Kind,
    pub title: Option<String>,
    pub source: Source,
    pub input: Input,
}

// ---------------------------------------------------------------------------
// Image rule
// ---------------------------------------------------------------------------

/// The MIME type of an image, from its bytes; the file name is never asked.
fn sniff_image(b: &[u8]) -> Option<&'static str> {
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
    let (Some(size), Some(b"ftyp")) = (b.first_chunk::<4>(), b.get(4..8)) else {
        return false;
    };
    let end = (u32::from_be_bytes(*size) as usize).min(b.len());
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
// Add
// ---------------------------------------------------------------------------

/// Content read under a cap, and the path it came from.
struct Content {
    bytes: Vec<u8>,
    path: Option<PathBuf>,
}

fn read_content(input: Input, cap: u64, what: &str) -> Result<Content, String> {
    let too_big = || format!("{what} is over the {} MiB limit", cap / MIB);
    let (reader, path): (Box<dyn Read>, _) = match input {
        Input::Inline(r) => (r, None),
        Input::File(p) => {
            let fail = |e: io::Error| format!("could not read {}: {e}", p.display());
            // Checked before opening: opening a FIFO would wait for a writer.
            let meta = fs::metadata(&p).map_err(fail)?;
            if !meta.is_file() {
                return Err(format!("not a regular file: {}", p.display()));
            }
            if meta.len() > cap {
                return Err(too_big());
            }
            (Box::new(File::open(&p).map_err(fail)?), Some(p))
        }
    };
    let mut bytes = Vec::new();
    reader
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("could not read the content: {e}"))?;
    if bytes.len() as u64 > cap {
        return Err(too_big());
    }
    Ok(Content { bytes, path })
}

/// The absolute path of `p` with its dir resolved and its own name kept (a
/// link keeps its name). None when it is not UTF-8: a mangled path is no use.
fn origin_of(p: &Path) -> Option<String> {
    let abs = std::path::absolute(p).ok()?;
    let clean = match (abs.parent().map(fs::canonicalize), abs.file_name()) {
        (Some(Ok(dir)), Some(name)) => dir.join(name),
        _ => abs,
    };
    clean.to_str().map(str::to_owned)
}

fn title_of(given: Option<&str>, path: Option<&Path>, kind: Kind) -> String {
    let name = path
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    [given, name.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|t| !t.is_empty())
        .unwrap_or(kind.as_str())
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Check the content against its kind's rule and store it as a new card of
/// `canvas`, then drop the cards beyond the newest 200. Every producer adds
/// cards through here.
pub fn add(canvas: &Path, new: NewCard) -> Result<CanvasCard, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    add_at(canvas, new, now)
}

fn add_at(canvas: &Path, new: NewCard, now_ms: u64) -> Result<CanvasCard, String> {
    let kind = new.kind;
    match kind {
        Kind::Image => {}
        Kind::Chart | Kind::Document | Kind::Page | Kind::Media => {
            return Err(format!("{} cards are not supported yet", kind.as_str()));
        }
    }
    let content = read_content(new.input, MAX_IMAGE, "the image")?;
    let mime = sniff_image(&content.bytes)
        .ok_or("not an image Kansei can show (PNG, JPEG, GIF, WebP, AVIF or SVG)")?;

    let cards = canvas.join("cards");
    let fail = |e: io::Error| format!("could not store the card: {e}");
    create_private_dir(&cards).map_err(fail)?;
    // Later than every card already there, so the names keep the order of
    // arrival within one millisecond and after the clock was set back.
    let newest = card_ids(&cards)
        .map_err(fail)?
        .last()
        .and_then(|id| id[..13].parse::<u64>().ok());
    let created_ms = newest.map_or(now_ms, |n| now_ms.max(n + 1)).min(MAX_ID_MS);
    let rand = RandomState::new().hash_one((std::process::id(), now_ms)) as u32;

    let card = CanvasCard {
        v: 1,
        id: format!("{created_ms:013}-{rand:08x}"),
        kind,
        title: title_of(new.title.as_deref(), content.path.as_deref(), kind),
        created_ms,
        source: new.source,
        mime: mime.to_owned(),
        bytes: content.bytes.len() as u64,
        sha256: Some(hex(&Sha256::digest(&content.bytes))),
        origin: content.path.as_deref().and_then(origin_of),
        media: None,
    };
    write_card(&cards, &card, Some(&content.bytes)).map_err(fail)?;
    trim(&cards, &card.id);
    Ok(card)
}

/// Write the card under its `.tmp-` name and rename it into place.
fn write_card(cards: &Path, card: &CanvasCard, asset: Option<&[u8]>) -> io::Result<()> {
    let tmp = cards.join(format!("{TMP_PREFIX}{}", card.id));
    let write = |name: &str, bytes: &[u8]| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp.join(name))?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    create_private_dir(&tmp)?;
    let res = (|| {
        if let Some(bytes) = asset {
            write("asset", bytes)?;
        }
        write("card.json", &serde_json::to_vec(card)?)?;
        fs::rename(&tmp, cards.join(&card.id))
    })();
    if res.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    res
}

/// Remove the oldest cards beyond [`MAX_CARDS`], never `keep`. Best effort:
/// the new card is stored either way, and the next add tries again.
fn trim(cards: &Path, keep: &str) {
    let ids = card_ids(cards).unwrap_or_default();
    let excess = ids.len().saturating_sub(MAX_CARDS);
    for id in ids.iter().take(excess).filter(|id| *id != keep) {
        let _ = remove_card(cards, id);
    }
}

// ---------------------------------------------------------------------------
// Read and delete
// ---------------------------------------------------------------------------

/// The names of the card dirs, oldest first. A missing dir is an empty list.
fn card_ids(cards: &Path) -> io::Result<Vec<String>> {
    let rd = match fs::read_dir(cards) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_card_id(n))
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

fn read_card(dir: &Path, id: &str) -> Result<CanvasCard, String> {
    let mut json = Vec::new();
    File::open(dir.join("card.json"))
        .and_then(|f| f.take(MAX_CARD_JSON).read_to_end(&mut json))
        .map_err(|e| e.to_string())?;
    let card: CanvasCard = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    if card.v != 1 {
        return Err(format!("unknown card version {}", card.v));
    }
    if card.id != id {
        return Err("card.json names another card".into());
    }
    Ok(card)
}

/// Every card, newest first, and the dirs skipped with the reason.
#[allow(clippy::type_complexity)]
pub fn list(canvas: &Path) -> Result<(Vec<CanvasCard>, Vec<(PathBuf, String)>), String> {
    let cards = canvas.join("cards");
    let ids = card_ids(&cards).map_err(|e| format!("could not read the canvas: {e}"))?;
    let mut out = Vec::with_capacity(ids.len());
    let mut skipped = Vec::new();
    for id in ids.iter().rev() {
        let dir = cards.join(id);
        match read_card(&dir, id) {
            Ok(card) => out.push(card),
            // Deleted since the dir was read.
            Err(_) if !dir.exists() => {}
            Err(why) => skipped.push((dir, why)),
        }
    }
    Ok((out, skipped))
}

/// One card and its dir.
pub fn get(canvas: &Path, id: &str) -> Result<(CanvasCard, PathBuf), String> {
    if !valid_card_id(id) {
        return Err("bad card id".into());
    }
    let dir = canvas.join("cards").join(id);
    if !dir.is_dir() {
        return Err("This card was deleted".into());
    }
    let card = read_card(&dir, id).map_err(|e| format!("could not read the card: {e}"))?;
    Ok((card, dir))
}

/// The asset of a card whose content is text.
pub fn text(canvas: &Path, id: &str) -> Result<String, String> {
    let (card, dir) = get(canvas, id)?;
    let is_text = match card.kind {
        Kind::Image => card.mime == SVG_MIME,
        Kind::Chart | Kind::Document | Kind::Page => true,
        Kind::Media => false,
    };
    if !is_text {
        return Err("this card has no text".into());
    }
    fs::read_to_string(dir.join("asset")).map_err(|e| format!("could not read the card: {e}"))
}

/// MIME type and file of an image card.
pub fn image(canvas: &Path, id: &str) -> Result<(String, PathBuf), String> {
    let (card, dir) = get(canvas, id)?;
    if card.kind != Kind::Image {
        return Err("this card is not an image".into());
    }
    Ok((card.mime, dir.join("asset")))
}

fn remove_card(cards: &Path, id: &str) -> io::Result<()> {
    let tmp = cards.join(format!("{TMP_PREFIX}{id}"));
    match fs::rename(cards.join(id), &tmp) {
        // What a failed removal leaves behind, gc collects.
        Ok(()) => fs::remove_dir_all(&tmp),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Delete one card; one that is already gone is fine.
pub fn delete(canvas: &Path, id: &str) -> Result<(), String> {
    if !valid_card_id(id) {
        return Err("bad card id".into());
    }
    remove_card(&canvas.join("cards"), id).map_err(|e| format!("could not delete the card: {e}"))
}

/// Delete every card, also those `list` skips.
pub fn clear(canvas: &Path) -> Result<(), String> {
    let cards = canvas.join("cards");
    let fail = |e: io::Error| format!("could not clear the canvas: {e}");
    let mut res = Ok(());
    for id in card_ids(&cards).map_err(fail)? {
        res = res.and(remove_card(&cards, &id).map_err(fail));
    }
    res
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n rest";
    pub const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

    pub fn inline(bytes: &[u8]) -> NewCard {
        NewCard {
            kind: Kind::Image,
            title: None,
            source: Source::Cli,
            input: Input::Inline(Box::new(io::Cursor::new(bytes.to_vec()))),
        }
    }

    fn from_file(p: &Path) -> NewCard {
        NewCard {
            input: Input::File(p.to_path_buf()),
            ..inline(b"")
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    fn listed(canvas: &Path) -> Vec<String> {
        let (cards, skipped) = list(canvas).unwrap();
        assert!(skipped.is_empty(), "{skipped:?}");
        cards.into_iter().map(|c| c.id).collect()
    }

    fn ftyp(brands: &[&[u8; 4]]) -> Vec<u8> {
        let mut b = ((8 + 4 * brands.len()) as u32).to_be_bytes().to_vec();
        b.extend(b"ftyp");
        brands.iter().for_each(|x| b.extend(*x));
        b.extend(b"\0\0\0\x08avif"); // the next box must not count
        b
    }

    #[test]
    fn sniffs_raster_images_by_magic() {
        assert_eq!(sniff_image(PNG), Some("image/png"));
        assert_eq!(sniff_image(b"\xff\xd8\xff\xe0..JFIF"), Some("image/jpeg"));
        assert_eq!(sniff_image(b"GIF87a.."), Some("image/gif"));
        assert_eq!(sniff_image(b"GIF89a.."), Some("image/gif"));
        assert_eq!(sniff_image(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        let zero = b"\0\0\0\0";
        for brands in [
            &[b"avif", zero, b"mif1"][..],
            &[b"avis", zero],
            &[b"mif1", zero, b"miaf", b"avif"],
        ] {
            assert_eq!(sniff_image(&ftyp(brands)), Some("image/avif"));
        }
        // avif as the minor version is not a brand.
        assert_eq!(sniff_image(&ftyp(&[b"heic", b"avif", b"mif1"])), None);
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
            assert_eq!(sniff_image(bad), None, "{bad:?}");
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
            assert_eq!(sniff_image(ok.as_bytes()), Some(SVG_MIME), "{ok}");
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
            assert_eq!(sniff_image(bad.as_bytes()), None, "{bad}");
        }
        assert_eq!(sniff_image(b"<svg>\xff</svg>"), None);
    }

    #[test]
    fn adds_a_file_with_its_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let canvas = base.join("c1");
        // The name lies about the type; the bytes decide.
        let file = base.join("shot.jpg");
        fs::write(&file, PNG).unwrap();
        fs::create_dir(base.join("sub")).unwrap();

        let card = add(&canvas, from_file(&base.join("sub/../shot.jpg"))).unwrap();
        assert!(valid_card_id(&card.id));
        assert_eq!(card.id[..13], card.created_ms.to_string());
        assert_eq!(card.mime, "image/png");
        assert_eq!(card.title, "shot.jpg");
        assert_eq!(card.bytes, PNG.len() as u64);
        assert_eq!(card.origin.as_deref(), file.to_str());
        let sha = card.sha256.as_deref().unwrap();
        assert_eq!(sha, hex(&Sha256::digest(PNG)));
        assert_eq!(sha.len(), 64);

        let dir = canvas.join("cards").join(&card.id);
        assert_eq!(names(&canvas.join("cards")), [card.id.as_str()]);
        assert_eq!(names(&dir), ["asset", "card.json"]);
        assert_eq!(fs::read(dir.join("asset")).unwrap(), PNG);
        assert_eq!(list(&canvas).unwrap().0, std::slice::from_ref(&card));

        // The card outlives the file it came from.
        fs::remove_file(&file).unwrap();
        assert_eq!(get(&canvas, &card.id).unwrap().0, card);
    }

    #[test]
    fn card_json_has_the_contract_shape() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add_at(tmp.path(), inline(PNG), 1_798_675_200_000).unwrap();
        let json = fs::read(tmp.path().join("cards").join(&card.id).join("card.json")).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "image", "title": "image",
                "createdMs": 1_798_675_200_000u64, "source": "cli",
                "mime": "image/png", "bytes": PNG.len(),
                "sha256": card.sha256, "origin": null, "media": null,
            })
        );
    }

    #[test]
    fn titles_are_trimmed_cut_and_fall_back() {
        let p = Path::new("/a/b.png");
        assert_eq!(title_of(Some("  hi "), Some(p), Kind::Image), "hi");
        assert_eq!(title_of(Some("  "), Some(p), Kind::Image), "b.png");
        assert_eq!(title_of(None, None, Kind::Chart), "chart");
        let long = "\u{e9}".repeat(300);
        assert_eq!(
            title_of(Some(&long), None, Kind::Image).chars().count(),
            200
        );
    }

    #[test]
    fn rejected_cards_leave_nothing_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let err = |new| add(&canvas, new).unwrap_err();

        assert!(err(inline(b"plain text")).starts_with("not an image"));
        assert!(err(inline(b"")).starts_with("not an image"));
        assert!(err(from_file(&tmp.path().join("nope.png"))).contains("could not read"));
        assert!(err(from_file(tmp.path())).contains("not a regular file"));
        // Sparse, so nothing that size is written or read.
        let big = tmp.path().join("big.png");
        let f = File::create(&big).unwrap();
        f.set_len(MAX_IMAGE + 1).unwrap();
        assert_eq!(err(from_file(&big)), "the image is over the 32 MiB limit");
        for kind in Kind::ALL.into_iter().filter(|k| *k != Kind::Image) {
            let new = NewCard {
                kind,
                ..inline(PNG)
            };
            assert_eq!(
                err(new),
                format!("{} cards are not supported yet", kind.as_str())
            );
        }
        assert!(!canvas.exists());
    }

    #[test]
    fn inline_content_is_capped_at_the_limit() {
        let read = |len: u64| {
            let input = Input::Inline(Box::new(io::repeat(0).take(len)));
            read_content(input, 2 * MIB, "it").map(|c| c.bytes.len() as u64)
        };
        assert_eq!(read(2 * MIB), Ok(2 * MIB));
        assert_eq!(read(2 * MIB + 1), Err("it is over the 2 MiB limit".into()));
    }

    #[test]
    fn a_failed_write_removes_its_tmp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add(tmp.path(), inline(PNG)).unwrap();
        let cards = tmp.path().join("cards");
        // The name is taken by a non-empty dir, so the rename fails.
        assert!(write_card(&cards, &card, Some(SVG.as_bytes())).is_err());
        assert_eq!(names(&cards), [card.id.as_str()]);
        assert_eq!(fs::read(cards.join(&card.id).join("asset")).unwrap(), PNG);
    }

    #[test]
    fn half_written_cards_are_not_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add(tmp.path(), inline(PNG)).unwrap();
        let cards = tmp.path().join("cards");
        fs::rename(
            cards.join(&card.id),
            cards.join(format!("{TMP_PREFIX}{}", card.id)),
        )
        .unwrap();
        assert!(listed(tmp.path()).is_empty());
        assert!(get(tmp.path(), &card.id).is_err());
    }

    #[test]
    fn lists_newest_first_and_keeps_the_order_of_arrival() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(listed(tmp.path()).is_empty());
        // Same millisecond, then a clock set back.
        let ids: Vec<String> = [5_000, 5_000, 5_000, 4_000, 9_000]
            .map(|ms| add_at(tmp.path(), inline(PNG), ms).unwrap().id)
            .into();
        let times: Vec<&str> = ids.iter().map(|id| &id[9..13]).collect();
        assert_eq!(times, ["5000", "5001", "5002", "5003", "9000"]);
        let mut newest_first = ids;
        newest_first.reverse();
        assert_eq!(listed(tmp.path()), newest_first);
    }

    #[test]
    fn unreadable_cards_are_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let good = add(tmp.path(), inline(PNG)).unwrap();
        let cards = tmp.path().join("cards");
        let bad = |id: &str, json: &str| {
            fs::create_dir(cards.join(id)).unwrap();
            fs::write(cards.join(id).join("card.json"), json).unwrap();
        };
        bad("0000000000001-00000000", "{");
        bad(
            "0000000000002-00000000",
            &serde_json::to_string(&good).unwrap(),
        );
        fs::create_dir(cards.join("0000000000003-00000000")).unwrap();
        fs::create_dir(cards.join("other")).unwrap();
        fs::write(cards.join("0000000000004-00000000"), "a file").unwrap();

        let (ok, skipped) = list(tmp.path()).unwrap();
        assert_eq!(ok, [good]);
        assert_eq!(skipped.len(), 3);
    }

    #[test]
    fn trims_to_the_newest_200() {
        let tmp = tempfile::tempdir().unwrap();
        let cards = tmp.path().join("cards");
        for i in 0..MAX_CARDS {
            fs::create_dir_all(cards.join(format!("{:013}-00000000", i + 1))).unwrap();
        }
        let a = add_at(tmp.path(), inline(PNG), 1_000).unwrap();
        let b = add_at(tmp.path(), inline(PNG), 1_001).unwrap();
        let left = names(&cards);
        assert_eq!(left.len(), MAX_CARDS);
        assert_eq!(left[0], "0000000000003-00000000");
        assert_eq!(left[MAX_CARDS - 2..], [a.id, b.id]);
    }

    #[test]
    fn deletes_and_clears() {
        let tmp = tempfile::tempdir().unwrap();
        let a = add(tmp.path(), inline(PNG)).unwrap();
        let b = add(tmp.path(), inline(PNG)).unwrap();
        let c = add(tmp.path(), inline(PNG)).unwrap();
        delete(tmp.path(), &b.id).unwrap();
        assert_eq!(listed(tmp.path()), [c.id.as_str(), a.id.as_str()]);
        // Twice is fine; a path is not an id.
        delete(tmp.path(), &b.id).unwrap();
        assert!(delete(tmp.path(), "../cards").is_err());
        assert!(delete(tmp.path(), "").is_err());

        let broken = tmp.path().join("cards/0000000000001-00000000");
        fs::create_dir(&broken).unwrap();
        clear(tmp.path()).unwrap();
        assert!(names(&tmp.path().join("cards")).is_empty());
        clear(&tmp.path().join("no-canvas")).unwrap();
    }

    #[test]
    fn text_and_image_follow_the_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let png = add(tmp.path(), inline(PNG)).unwrap();
        let svg = add(tmp.path(), inline(SVG.as_bytes())).unwrap();
        assert_eq!(text(tmp.path(), &svg.id).unwrap(), SVG);
        assert!(text(tmp.path(), &png.id).is_err());
        assert!(text(tmp.path(), "../../etc/passwd").is_err());
        let (mime, asset) = image(tmp.path(), &png.id).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(fs::read(asset).unwrap(), PNG);
    }
}
