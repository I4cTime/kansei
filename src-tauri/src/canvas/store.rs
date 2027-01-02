//! Cards on disk: the types, the rules every producer goes through ([`add`]),
//! and reading, deleting and trimming them.
//!
//! A card dir is written under a `.tmp-` name and renamed into place, and
//! renamed away before it is deleted, so a reader sees a whole card or none.
//!
//! Nothing already on disk is trusted: a program in the tab knows the path of
//! its canvas and can put anything there. Every access to `cards/` goes through
//! [`real_cards`], every read of a file in a card through [`open_plain`], so a
//! symlink, a FIFO or a file without end is refused, not followed.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use super::{chart, create_private_dir, image, media, older_than, valid_card_id};

/// Prefix of a card dir that is being written or removed.
const TMP_PREFIX: &str = ".tmp-";
/// A `.tmp-*` dir older than this was left behind by a producer that died.
const TMP_AGE: Duration = Duration::from_secs(60);
/// What a canvas keeps, newest cards first.
const LIMITS: Limits = Limits {
    cards: 200,
    bytes: 1024 * MIB,
};
/// An id further ahead of the clock than this was not made by [`add`].
const MAX_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_TITLE_CHARS: usize = 200;
const MIB: u64 = 1024 * 1024;
/// A `card.json` is a few hundred bytes; anything over this is not ours.
const MAX_CARD_JSON: u64 = 64 * 1024;
/// The largest time a 13 digit card id can hold.
const MAX_ID_MS: u64 = 9_999_999_999_999;

struct Limits {
    cards: usize,
    bytes: u64,
}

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

    /// The most bytes an asset of this kind may have, when it is added and
    /// again whenever it is read.
    pub fn cap(self) -> u64 {
        match self {
            Kind::Image => 32 * MIB,
            Kind::Chart | Kind::Document => 2 * MIB,
            Kind::Page => 4 * MIB,
            // No asset: the card points at its file.
            Kind::Media => 0,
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

/// Whether the pane may draw an image as soon as it has the card.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Render {
    Auto,
    /// Only when the user asks for it: an SVG that may cost too much to draw.
    Ask,
}

/// Anything but "auto" is `Ask`, so an odd value costs a click and not the
/// card.
impl<'de> Deserialize<'de> for Render {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let auto = serde_json::Value::deserialize(d)? == "auto";
        Ok(if auto { Render::Auto } else { Render::Ask })
    }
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
    /// Media cards only. They have no asset: `origin` is the content, resolved.
    pub media: Option<Media>,
    /// Images only, decided when the card is added. Cards from before this
    /// field have none; [`read_card`] settles what it means for the type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<Render>,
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

/// The kinds [`add`] takes; the MCP server offers a tool for each.
pub fn supported_kinds() -> impl Iterator<Item = Kind> {
    Kind::ALL.into_iter()
}

// ---------------------------------------------------------------------------
// Safe access
// ---------------------------------------------------------------------------

/// True for a directory that is not a symlink; an error when it is missing.
fn is_real_dir(p: &Path) -> io::Result<bool> {
    Ok(fs::symlink_metadata(p)?.is_dir())
}

/// The `cards` dir of a canvas, None while it does not exist. An error when it
/// or the canvas is a symlink or a file: what is behind it is not ours.
pub fn real_cards(canvas: &Path) -> io::Result<Option<PathBuf>> {
    let cards = canvas.join("cards");
    for dir in [canvas, &cards] {
        match is_real_dir(dir) {
            Ok(true) => {}
            Ok(false) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{} is not a directory", dir.display()),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(cards))
}

/// Like [`real_cards`], creating it when missing.
pub fn create_cards(canvas: &Path) -> io::Result<PathBuf> {
    if let Some(cards) = real_cards(canvas)? {
        return Ok(cards);
    }
    create_private_dir(&canvas.join("cards"))?;
    real_cards(canvas)?.ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// Open a regular file of at most `cap` bytes, whatever is at `path`:
/// `O_NONBLOCK` so a FIFO cannot hold the open up, and the type and size are
/// asked of the open file, not of the name.
pub fn open_regular(path: &Path, cap: u64, flags: i32) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(flags | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if meta.len() > cap {
        return Err(too_big(cap));
    }
    Ok(f)
}

/// [`open_regular`] where a symlink at the end of the path is refused too, as
/// for a file inside a card.
fn open_plain(path: &Path, cap: u64) -> io::Result<File> {
    open_regular(path, cap, libc::O_NOFOLLOW)
}

fn too_big(cap: u64) -> io::Error {
    let limit = match cap / MIB {
        0 => format!("{} KiB", cap / 1024),
        mib => format!("{mib} MiB"),
    };
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("over the {limit} limit"),
    )
}

/// Read to the end, which must come within `cap` bytes: a file can grow after
/// its size was asked.
fn read_capped(r: impl Read, cap: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    r.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(too_big(cap));
    }
    Ok(bytes)
}

/// The content of a file that need not be in a card: the user's own, where a
/// symlink is fine.
pub fn read_file(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    open_regular(path, cap, 0).and_then(|f| read_capped(f, cap))
}

/// [`read_file`] for a path without links: a link at its end is refused.
pub fn read_plain_file(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    open_plain(path, cap).and_then(|f| read_capped(f, cap))
}

// ---------------------------------------------------------------------------
// Add
// ---------------------------------------------------------------------------

/// Content read under a cap, and the path it came from.
struct Content {
    bytes: Vec<u8>,
    path: Option<PathBuf>,
}

fn read_content(input: Input, cap: u64) -> Result<Content, String> {
    let (bytes, path) = match input {
        Input::Inline(r) => (
            read_capped(r, cap).map_err(|e| format!("could not read the content: {e}"))?,
            None,
        ),
        Input::File(p) => (
            read_file(&p, cap).map_err(|e| format!("could not read {}: {e}", p.display()))?,
            Some(p),
        ),
    };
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

/// Control characters, line breaks, and the marks that turn the direction of
/// text around: with those a title can read as something it is not.
fn unprintable(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}'
                | '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// White space of any kind (a line break too) becomes one space; the other
/// unprintable characters go.
fn clean_title(t: &str) -> String {
    let spaced: String = t
        .chars()
        .map(|c| {
            if c.is_whitespace() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !unprintable(*c))
        .collect();
    spaced
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn title_of(given: Option<&str>, path: Option<&Path>, kind: Kind) -> String {
    let name = path
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    [given, name.as_deref()]
        .into_iter()
        .flatten()
        .map(clean_title)
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| kind.as_str().to_owned())
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect()
}

/// A title as one line of plain text, for a window's title bar: the one in a
/// `card.json` need not have come from [`add`].
pub fn plain_title(title: &str, kind: Kind) -> String {
    title_of(Some(title), None, kind)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Content that passed its kind's rule, ready to be stored.
struct Checked {
    kind: Kind,
    title: String,
    source: Source,
    mime: &'static str,
    /// See [`CanvasCard`], like `render`.
    sha256: Option<String>,
    render: Option<Render>,
    media: Option<Media>,
    /// The size of the content, also when it is not stored.
    bytes: u64,
    path: Option<PathBuf>,
    /// What goes into `asset`; None for a media card.
    asset: Option<Vec<u8>>,
}

/// What [`add_once`] did.
pub enum Added {
    New(CanvasCard),
    /// The id of the card that has the same content.
    Already(String),
}

/// The type of an image, and whether the pane may draw it at once.
fn check_image(bytes: &[u8], source: Source) -> Result<(&'static str, Render), String> {
    let mime = image::sniff(bytes)
        .ok_or("not an image Kansei can show (PNG, JPEG, GIF, WebP, AVIF or SVG)")?;
    if source == Source::Hook && mime == image::SVG_MIME {
        // Claude read its text, it did not look at a picture.
        return Err("the image hook adds no SVG".into());
    }
    image::check_size(mime, bytes)?;
    let auto = mime != image::SVG_MIME || image::is_plain_svg(bytes);
    Ok((mime, if auto { Render::Auto } else { Render::Ask }))
}

/// `bytes` as text without a byte order mark; None unless they are UTF-8
/// without NUL bytes.
pub fn plain_text(mut bytes: Vec<u8>) -> Option<String> {
    if bytes.starts_with(b"\xef\xbb\xbf") {
        bytes.drain(..3);
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
}

/// The content of a document or a page as text.
fn check_text(kind: Kind, bytes: Vec<u8>) -> Result<String, String> {
    plain_text(bytes).ok_or_else(|| {
        let kind = kind.as_str();
        format!("not text: a {kind} has to be UTF-8 without NUL bytes")
    })
}

/// Check an audio or video file, of which only the first bytes are read. The
/// card keeps the path with every link resolved: what a link names later is
/// another file.
fn check_media(new: NewCard) -> Result<Checked, String> {
    let Input::File(given) = new.input else {
        return Err("media needs a file".into());
    };
    let path =
        fs::canonicalize(&given).map_err(|e| format!("could not read {}: {e}", given.display()))?;
    // It is stored in JSON and copied as text.
    if path
        .to_str()
        .is_none_or(|p| p.chars().any(char::is_control))
    {
        return Err("the path of a media file has to be plain text".into());
    }
    let file = media::open(&path)?;
    Ok(Checked {
        kind: Kind::Media,
        title: title_of(new.title.as_deref(), Some(&given), Kind::Media),
        source: new.source,
        mime: file.format.mime,
        sha256: None,
        render: None,
        media: Some(file.format.media),
        bytes: file.bytes,
        path: Some(path),
        asset: None,
    })
}

/// Read the content and check it against its kind's rule.
fn check(new: NewCard) -> Result<Checked, String> {
    let kind = new.kind;
    if kind == Kind::Media {
        return check_media(new);
    }
    let mut content = read_content(new.input, kind.cap())?;
    let (mime, sha256, render) = match kind {
        Kind::Image => {
            let (mime, render) = check_image(&content.bytes, new.source)?;
            let sha256 = hex(&Sha256::digest(&content.bytes));
            (mime, Some(sha256), Some(render))
        }
        Kind::Chart => {
            content.bytes = chart::validate(&content.bytes)?.into_bytes();
            // `1e15` is stored as sixteen digits, so a spec can grow; one over
            // the cap could not be read again.
            if content.bytes.len() as u64 > kind.cap() {
                return Err(format!(
                    "could not store the chart: {}",
                    too_big(kind.cap())
                ));
            }
            ("application/json", None, None)
        }
        Kind::Document => {
            content.bytes = check_text(kind, content.bytes)?.into_bytes();
            ("text/markdown; charset=utf-8", None, None)
        }
        // Stored as given: the app never draws it, its window is a process of
        // its own (`pages`).
        Kind::Page => {
            content.bytes = check_text(kind, content.bytes)?.into_bytes();
            ("text/html; charset=utf-8", None, None)
        }
        Kind::Media => return Err("media needs a file".into()),
    };
    Ok(Checked {
        kind,
        title: title_of(new.title.as_deref(), content.path.as_deref(), kind),
        source: new.source,
        mime,
        sha256,
        render,
        media: None,
        bytes: content.bytes.len() as u64,
        path: content.path,
        asset: Some(content.bytes),
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Check the content against its kind's rule and store it as a new card of
/// `canvas`, then drop the oldest cards beyond the limits. Every producer adds
/// cards through here or [`add_once`].
pub fn add(canvas: &Path, new: NewCard) -> Result<CanvasCard, String> {
    store(canvas, check(new)?, now_ms(), &LIMITS)
}

/// [`add`], unless a card of the canvas has the same content. Only images are
/// compared.
pub fn add_once(canvas: &Path, new: NewCard) -> Result<Added, String> {
    let checked = check(new)?;
    let same = list(canvas)?
        .0
        .into_iter()
        .find(|c| c.sha256.is_some() && c.sha256 == checked.sha256);
    match same {
        Some(card) => Ok(Added::Already(card.id)),
        None => store(canvas, checked, now_ms(), &LIMITS).map(Added::New),
    }
}

fn store(canvas: &Path, new: Checked, now_ms: u64, limits: &Limits) -> Result<CanvasCard, String> {
    let fail = |e: io::Error| format!("could not store the card: {e}");
    let cards = create_cards(canvas).map_err(fail)?;
    sweep_tmp(&cards, SystemTime::now());
    // Later than every card already there, so the names keep the order of
    // arrival within one millisecond and after the clock was set back.
    let newest = card_ids(&cards)
        .map_err(fail)?
        .iter()
        .rev()
        .map(|id| id_ms(id))
        .find(|ms| *ms <= now_ms + MAX_AHEAD_MS);
    let created_ms = newest.map_or(now_ms, |n| now_ms.max(n + 1)).min(MAX_ID_MS);
    let rand = RandomState::new().hash_one((std::process::id(), now_ms)) as u32;

    let card = CanvasCard {
        v: 1,
        id: format!("{created_ms:013}-{rand:08x}"),
        kind: new.kind,
        title: new.title,
        created_ms,
        source: new.source,
        mime: new.mime.to_owned(),
        bytes: new.bytes,
        sha256: new.sha256,
        origin: new.path.as_deref().and_then(origin_of),
        media: new.media,
        render: new.render,
    };
    write_card(&cards, &card, new.asset.as_deref()).map_err(fail)?;
    trim(&cards, &card.id, now_ms, limits);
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
    DirBuilder::new().mode(0o700).create(&tmp)?;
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

/// Remove cards until the rest is within `limits`: first those from further
/// ahead than a clock can be, then the oldest, never `keep`. Best effort: the
/// new card is stored either way, and the next add tries again.
fn trim(cards: &Path, keep: &str, now_ms: u64, limits: &Limits) {
    let (ahead, mut victims): (Vec<_>, Vec<_>) = card_ids(cards)
        .unwrap_or_default()
        .into_iter()
        // The size on disk, not the one card.json claims. A media card has no
        // asset: it counts as a card and as no bytes.
        .map(|id| {
            let asset = fs::symlink_metadata(cards.join(&id).join("asset"));
            (id, asset.map_or(0, |m| m.len()))
        })
        .partition(|(id, _)| id_ms(id) > now_ms + MAX_AHEAD_MS);
    victims.splice(0..0, ahead);
    let mut count = victims.len();
    let mut bytes = victims
        .iter()
        .fold(0u64, |sum, (_, len)| sum.saturating_add(*len));
    for (id, len) in &victims {
        if count <= limits.cards && bytes <= limits.bytes {
            break;
        }
        if id != keep && remove_card(cards, id).is_ok() {
            count -= 1;
            bytes = bytes.saturating_sub(*len);
        }
    }
}

/// Remove what producers that died left in `cards`. Only names this module
/// makes are touched.
pub fn sweep_tmp(cards: &Path, now: SystemTime) {
    for e in fs::read_dir(cards).into_iter().flatten().flatten() {
        let ours = e
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix(TMP_PREFIX))
            .is_some_and(valid_card_id);
        let stale = ours
            && e.metadata().is_ok_and(|m| {
                m.is_dir() && m.modified().is_ok_and(|t| older_than(t, now, TMP_AGE))
            });
        if stale {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

// ---------------------------------------------------------------------------
// Read and delete
// ---------------------------------------------------------------------------

/// The time in a valid card id.
fn id_ms(id: &str) -> u64 {
    id[..13].parse().unwrap_or(0)
}

/// The names of the card dirs in a dir from [`real_cards`], oldest first.
fn card_ids(cards: &Path) -> io::Result<Vec<String>> {
    let mut ids: Vec<String> = fs::read_dir(cards)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| valid_card_id(n))
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

fn read_card(dir: &Path, id: &str) -> Result<CanvasCard, String> {
    let json = open_plain(&dir.join("card.json"), MAX_CARD_JSON)
        .and_then(|f| read_capped(f, MAX_CARD_JSON))
        .map_err(|e| e.to_string())?;
    let mut card: CanvasCard = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    if card.v != 1 {
        return Err(format!("unknown card version {}", card.v));
    }
    if card.id != id {
        return Err("card.json names another card".into());
    }
    // The webview is told this type, so it is one that runs nothing.
    if card.kind == Kind::Image && !image::MIMES.contains(&card.mime.as_str()) {
        return Err(format!("not an image type: {:?}", card.mime));
    }
    card.render = match card.kind {
        // Only an SVG has to be asked for.
        Kind::Image if card.mime == image::SVG_MIME => card.render.or(Some(Render::Ask)),
        Kind::Image => Some(Render::Auto),
        _ => None,
    };
    // Both follow from the file's name, whatever the card says.
    card.media = None;
    if card.kind == Kind::Media {
        let format = card
            .origin
            .as_deref()
            .and_then(|o| media::format_of(Path::new(o)))
            .ok_or("not the path of an audio or video file")?;
        card.media = Some(format.media);
        card.mime = format.mime.to_owned();
    }
    Ok(card)
}

/// Every card, newest first, and the dirs skipped with the reason.
#[allow(clippy::type_complexity)]
pub fn list(canvas: &Path) -> Result<(Vec<CanvasCard>, Vec<(PathBuf, String)>), String> {
    let fail = |e: io::Error| format!("could not read the canvas: {e}");
    let Some(cards) = real_cards(canvas).map_err(fail)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let ids = card_ids(&cards).map_err(fail)?;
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

/// One card and its dir, which is a real one.
pub fn get(canvas: &Path, id: &str) -> Result<(CanvasCard, PathBuf), String> {
    if !valid_card_id(id) {
        return Err("bad card id".into());
    }
    let dir = real_cards(canvas)
        .map_err(|e| format!("could not read the canvas: {e}"))?
        .map(|cards| cards.join(id))
        .filter(|dir| is_real_dir(dir).unwrap_or(false))
        .ok_or("This card was deleted")?;
    let card = read_card(&dir, id).map_err(|e| format!("could not read the card: {e}"))?;
    Ok((card, dir))
}

/// The content of a card from [`get`].
pub fn read_asset(card: &CanvasCard, dir: &Path) -> Result<Vec<u8>, String> {
    let cap = card.kind.cap();
    open_plain(&dir.join("asset"), cap)
        .and_then(|f| read_capped(f, cap))
        .map_err(|e| format!("could not read the card: {e}"))
}

/// The asset of a card whose content is text.
pub fn text(canvas: &Path, id: &str) -> Result<String, String> {
    let (card, dir) = get(canvas, id)?;
    let is_text = match card.kind {
        Kind::Image => card.mime == image::SVG_MIME,
        Kind::Chart | Kind::Document | Kind::Page => true,
        Kind::Media => false,
    };
    if !is_text {
        return Err("this card has no text".into());
    }
    String::from_utf8(read_asset(&card, &dir)?).map_err(|_| "this card is not text".into())
}

/// A page card and the path of its HTML, for the process that shows it.
pub fn page(canvas: &Path, id: &str) -> Result<(CanvasCard, PathBuf), String> {
    let (card, dir) = get(canvas, id)?;
    if card.kind != Kind::Page {
        return Err("this card is not a page".into());
    }
    Ok((card, dir.join("asset")))
}

/// The HTML at a path from [`page`].
pub fn page_html(asset: &Path) -> io::Result<Vec<u8>> {
    let cap = Kind::Page.cap();
    open_plain(asset, cap).and_then(|f| read_capped(f, cap))
}

/// MIME type and open file of an image card, for another program to read.
pub fn open_image(canvas: &Path, id: &str) -> Result<(String, File), String> {
    let (card, dir) = get(canvas, id)?;
    if card.kind != Kind::Image {
        return Err("this card is not an image".into());
    }
    let file = open_plain(&dir.join("asset"), card.kind.cap())
        .map_err(|e| format!("could not read the image: {e}"))?;
    Ok((card.mime, file))
}

/// The file of a media card from [`get`], checked again.
pub fn open_media(card: &CanvasCard) -> Result<media::Opened, String> {
    match (card.kind, &card.origin) {
        (Kind::Media, Some(origin)) => media::open(Path::new(origin)),
        _ => Err("This card has no media".into()),
    }
}

/// The file of a media card as it is now.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    /// A file is where the card says, whatever is in it.
    pub exists: bool,
    pub bytes: u64,
}

pub fn media_info(canvas: &Path, id: &str) -> Result<MediaInfo, String> {
    let (card, _) = get(canvas, id)?;
    let Some(origin) = card.origin.filter(|_| card.kind == Kind::Media) else {
        return Err("This card has no media".into());
    };
    let file = fs::symlink_metadata(origin).ok().filter(|m| m.is_file());
    Ok(MediaInfo {
        exists: file.is_some(),
        bytes: file.map_or(0, |m| m.len()),
    })
}

/// `png`, a chart card of `canvas` as the webview drew it, as an open file to
/// hand to another program. The file has no name any more, so nothing is left
/// to clean up.
pub fn chart_png(canvas: &Path, id: &str, png: &[u8]) -> Result<File, String> {
    if image::sniff(png) != Some("image/png") {
        return Err("not a PNG image".into());
    }
    let (card, _) = get(canvas, id)?;
    if card.kind != Kind::Chart {
        return Err("this card is not a chart".into());
    }
    let write = || {
        let rand = RandomState::new().hash_one(std::process::id());
        let path = canvas.join(format!(".copy-{rand:016x}"));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        fs::remove_file(&path)?;
        file.write_all(png)?;
        file.rewind()?;
        Ok(file)
    };
    write().map_err(|e: io::Error| format!("could not store the image: {e}"))
}

/// Where the content can be found: the file it came from while that exists,
/// else the stored copy. The path is meant to be pasted, so an `origin` that
/// is not a plain absolute path (a line break would run in a shell) is passed
/// over.
pub fn path(canvas: &Path, id: &str) -> Result<String, String> {
    let (card, dir) = get(canvas, id)?;
    let origin = card.origin.filter(|o| {
        Path::new(o).is_absolute()
            && !o.chars().any(char::is_control)
            && fs::symlink_metadata(o).is_ok()
    });
    if card.kind == Kind::Media && origin.is_none() {
        return Err("the file of this card is gone".into());
    }
    Ok(origin.unwrap_or_else(|| dir.join("asset").to_string_lossy().into_owned()))
}

/// Remove a card of a dir from [`real_cards`]; fine when it is gone already.
fn remove_card(cards: &Path, id: &str) -> io::Result<()> {
    let (dir, tmp) = (cards.join(id), cards.join(format!("{TMP_PREFIX}{id}")));
    let res = match fs::rename(&dir, &tmp) {
        // What a failed removal leaves behind, the next sweep collects.
        Ok(()) => fs::remove_dir_all(&tmp),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        // Something holds the `.tmp-` name.
        Err(_) => fs::remove_dir_all(&dir),
    };
    match res {
        // Another process was faster.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        res => res,
    }
}

/// Delete one card; one that is already gone is fine.
pub fn delete(canvas: &Path, id: &str) -> Result<(), String> {
    if !valid_card_id(id) {
        return Err("bad card id".into());
    }
    real_cards(canvas)
        .and_then(|cards| cards.map_or(Ok(()), |cards| remove_card(&cards, id)))
        .map_err(|e| format!("could not delete the card: {e}"))
}

/// Delete every card, also those `list` skips.
pub fn clear(canvas: &Path) -> Result<(), String> {
    let fail = |e: io::Error| format!("could not clear the canvas: {e}");
    let Some(cards) = real_cards(canvas).map_err(fail)? else {
        return Ok(());
    };
    let mut res = Ok(());
    for id in card_ids(&cards).map_err(fail)? {
        res = res.and(remove_card(&cards, &id).map_err(fail));
    }
    res
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::media::tests::MP4;
    use super::*;

    pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01 rest";
    pub const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

    pub fn inline(bytes: &[u8]) -> NewCard {
        NewCard {
            kind: Kind::Image,
            title: None,
            source: Source::Cli,
            input: Input::Inline(Box::new(io::Cursor::new(bytes.to_vec()))),
        }
    }

    fn add_at(
        canvas: &Path,
        new: NewCard,
        now_ms: u64,
        limits: &Limits,
    ) -> Result<CanvasCard, String> {
        store(canvas, check(new)?, now_ms, limits)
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
        let card = add_at(tmp.path(), inline(PNG), 1_798_675_200_000, &LIMITS).unwrap();
        let json = fs::read(tmp.path().join("cards").join(&card.id).join("card.json")).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "image", "title": "image",
                "createdMs": 1_798_675_200_000u64, "source": "cli",
                "mime": "image/png", "bytes": PNG.len(),
                "sha256": card.sha256, "origin": null, "media": null,
                "render": "auto",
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
    fn titles_lose_control_and_direction_characters() {
        let p = Path::new("/a/b\n\u{202e}gnp.exe");
        let bidi = "\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\
                    \u{200e}\u{200f}\u{61c}";
        let given = format!(" \0a\r\n\x1b[1mb\u{85}\u{2028}\u{2029}{bidi}\u{e9} \t");
        // White space of any kind becomes one space; the rest goes.
        assert_eq!(title_of(Some(&given), None, Kind::Image), "a [1mb \u{e9}");
        // Nothing left: the file name, then the kind, by the same rule.
        assert_eq!(title_of(Some(bidi), Some(p), Kind::Image), "b gnp.exe");
        let p = Path::new("/a/\u{202e}");
        assert_eq!(title_of(Some("\n"), Some(p), Kind::Image), "image");
    }

    #[test]
    fn an_svg_that_is_not_plain_has_to_be_asked_for() {
        const USE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"#a\"/></svg>";
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path();
        // The card as added, and as read back with its stored `render`
        // replaced (None removes it).
        let check = |content: &[u8], added: Render, stored: &[(Option<&str>, Render)]| {
            let card = add(canvas, inline(content)).unwrap();
            assert_eq!(card.render, Some(added));
            assert_eq!(get(canvas, &card.id).unwrap().0, card);
            let file = canvas.join("cards").join(&card.id).join("card.json");
            let mut v: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            for (value, want) in stored {
                match value {
                    Some(json) => v["render"] = serde_json::from_str(json).unwrap(),
                    None => drop(v.as_object_mut().unwrap().remove("render")),
                }
                fs::write(&file, v.to_string()).unwrap();
                let (cards, skipped) = list(canvas).unwrap();
                assert!(skipped.is_empty(), "{skipped:?}");
                assert_eq!(cards[0].id, card.id);
                assert_eq!(cards[0].render, Some(*want), "{value:?}");
            }
        };
        let (auto, ask) = (Render::Auto, Render::Ask);
        let odd = [
            Some("\"ask\""),
            Some("\"Auto\""),
            Some("7"),
            Some("null"),
            None,
        ];
        check(PNG, auto, &odd.map(|v| (v, auto)));
        check(SVG.as_bytes(), auto, &odd.map(|v| (v, ask)));
        check(SVG.as_bytes(), auto, &[(Some("\"auto\""), auto)]);
        check(USE.as_bytes(), ask, &[(None, ask)]);
    }

    pub const CHART: &str = r#"{ "series": [{ "data": [["a", 1]], "name": "s" }], "type": "bar" }"#;

    pub fn chart(spec: &str) -> NewCard {
        NewCard {
            kind: Kind::Chart,
            ..inline(spec.as_bytes())
        }
    }

    #[test]
    fn a_chart_is_stored_as_its_canonical_spec() {
        const STORED: &str = r#"{"type":"bar","series":[{"name":"s","data":[["a",1]]}]}"#;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let canvas = base.join("c1");
        let file = base.join("sales.json");
        fs::write(&file, CHART).unwrap();
        let new = NewCard {
            kind: Kind::Chart,
            ..from_file(&file)
        };
        let card = add(&canvas, new).unwrap();
        assert_eq!(text(&canvas, &card.id).unwrap(), STORED);
        let json = fs::read(canvas.join("cards").join(&card.id).join("card.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&json).unwrap(),
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "chart", "title": "sales.json",
                "createdMs": card.created_ms, "source": "cli",
                "mime": "application/json", "bytes": STORED.len(),
                "sha256": null, "origin": file, "media": null,
            })
        );
        assert_eq!(list(&canvas).unwrap().0, std::slice::from_ref(&card));
        assert!(open_image(&canvas, &card.id).is_err());

        // The same chart again is a new card: null hashes are not equal.
        let again = add_once(&canvas, chart(CHART)).unwrap();
        assert!(matches!(again, Added::New(c) if c.title == "chart" && c.origin.is_none()));

        let err = |spec: &str| add(&canvas, chart(spec)).unwrap_err();
        assert_eq!(err("{\"type\":\"bar\"}"), "series must be an array");
        assert!(err("nope").starts_with("not valid JSON: "));
        let big = " ".repeat(Kind::Chart.cap() as usize + 1);
        assert!(err(&big).ends_with("over the 2 MiB limit"));
        // Within the cap as written, over it as stored.
        let points = vec!["[1e15,1e15]"; 5000].join(",");
        let series = vec![format!(r#"{{"name":"s","data":[{points}]}}"#); 12].join(",");
        let grows = format!(r#"{{"type":"line","series":[{series}]}}"#);
        assert!((grows.len() as u64) < Kind::Chart.cap());
        assert_eq!(
            err(&grows),
            "could not store the chart: over the 2 MiB limit"
        );
        assert_eq!(list(&canvas).unwrap().0.len(), 2);
    }

    pub fn of_kind(kind: Kind, content: &[u8]) -> NewCard {
        NewCard {
            kind,
            ..inline(content)
        }
    }

    fn card_json(canvas: &Path, id: &str) -> serde_json::Value {
        let file = canvas.join("cards").join(id).join("card.json");
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }

    #[test]
    fn a_document_is_stored_as_given() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path();
        let md = "# T\r\n\n<script>x</script> caf\u{e9} ![a](b)\n";
        let new = of_kind(Kind::Document, format!("\u{feff}{md}").as_bytes());
        let card = add(canvas, new).unwrap();
        assert_eq!(text(canvas, &card.id).unwrap(), md);
        assert_eq!(
            card_json(canvas, &card.id),
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "document", "title": "document",
                "createdMs": card.created_ms, "source": "cli",
                "mime": "text/markdown; charset=utf-8", "bytes": md.len(),
                "sha256": null, "origin": null, "media": null,
            })
        );
        // No duplicate check.
        let again = add_once(canvas, of_kind(Kind::Document, md.as_bytes()));
        assert!(matches!(again, Ok(Added::New(_))));
        add(canvas, of_kind(Kind::Document, b"")).unwrap();
    }

    #[test]
    fn a_page_is_stored_as_given() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path();
        let html = "<!doctype html>\r\n<script>x</script> caf\u{e9}\n";
        let new = of_kind(Kind::Page, format!("\u{feff}{html}").as_bytes());
        let card = add(canvas, new).unwrap();
        assert_eq!(text(canvas, &card.id).unwrap(), html);
        assert_eq!(
            card_json(canvas, &card.id),
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "page", "title": "page",
                "createdMs": card.created_ms, "source": "cli",
                "mime": "text/html; charset=utf-8", "bytes": html.len(),
                "sha256": null, "origin": null, "media": null,
            })
        );
        let (same, asset) = page(canvas, &card.id).unwrap();
        assert_eq!(same, card);
        assert_eq!(page_html(&asset).unwrap(), html.as_bytes());

        // A link in place of the content is not followed.
        fs::remove_file(&asset).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &asset).unwrap();
        assert!(page_html(&asset).is_err());
        let document = add(canvas, of_kind(Kind::Document, b"<p>")).unwrap();
        assert_eq!(
            page(canvas, &document.id).unwrap_err(),
            "this card is not a page"
        );
        assert_eq!(page(canvas, "../x").unwrap_err(), "bad card id");
    }

    #[test]
    fn documents_and_pages_have_to_be_text_within_the_cap() {
        for (kind, limit) in [(Kind::Document, "2 MiB"), (Kind::Page, "4 MiB")] {
            text_within_the_cap(kind, limit);
        }
    }

    fn text_within_the_cap(kind: Kind, limit: &str) {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let err = |content: &[u8]| add(&canvas, of_kind(kind, content)).unwrap_err();
        let utf16: Vec<u8> = "\u{feff}# a"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for bad in [&b"\xff"[..], b"a\0b", &utf16, PNG] {
            let name = kind.as_str();
            assert_eq!(
                err(bad),
                format!("not text: a {name} has to be UTF-8 without NUL bytes")
            );
        }
        let over = vec![b'x'; kind.cap() as usize + 1];
        assert_eq!(
            err(&over),
            format!("could not read the content: over the {limit} limit")
        );
        assert!(!canvas.exists());
        // At the cap it can be read again.
        let card = add(&canvas, of_kind(kind, &over[1..])).unwrap();
        assert!(text(&canvas, &card.id).unwrap().as_bytes() == &over[1..]);
    }

    #[test]
    fn a_png_of_a_chart_is_handed_over_without_a_name() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path();
        let card = add(canvas, chart(CHART)).unwrap();
        let mut got = Vec::new();
        let mut file = chart_png(canvas, &card.id, PNG).unwrap();
        file.read_to_end(&mut got).unwrap();
        assert_eq!(got, PNG);
        assert_eq!(names(canvas), ["cards"]);

        let err = |id: &str, png: &[u8]| chart_png(canvas, id, png).unwrap_err();
        assert_eq!(err(&card.id, SVG.as_bytes()), "not a PNG image");
        assert_eq!(err(&card.id, b""), "not a PNG image");
        let image = add(canvas, inline(PNG)).unwrap();
        assert_eq!(err(&image.id, PNG), "this card is not a chart");
        delete(canvas, &card.id).unwrap();
        err(&card.id, PNG);
        err("../x", PNG);
    }

    #[test]
    fn text_is_for_cards_that_are_text() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path();
        let png = add(canvas, inline(PNG)).unwrap();
        assert_eq!(text(canvas, &png.id).unwrap_err(), "this card has no text");
        // A media card has no asset; one planted next to it is not served.
        let clip = canvas.join("a.mp4");
        fs::write(&clip, MP4).unwrap();
        let card = add(canvas, media_file(&clip)).unwrap();
        fs::write(canvas.join("cards").join(&card.id).join("asset"), "x").unwrap();
        assert_eq!(text(canvas, &card.id).unwrap_err(), "this card has no text");
    }

    pub fn media_file(p: &Path) -> NewCard {
        NewCard {
            kind: Kind::Media,
            ..from_file(p)
        }
    }

    #[test]
    fn a_media_card_points_at_its_file() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let canvas = base.join("c1");
        let clip = base.join("clip.MP4");
        fs::write(&clip, MP4).unwrap();
        let link = base.join("latest.mov");
        symlink(&clip, &link).unwrap();
        // The card keeps the file a link names now, and the name it was given.
        let card = add(&canvas, media_file(&link)).unwrap();
        let dir = canvas.join("cards").join(&card.id);
        assert_eq!(names(&dir), ["card.json"]);
        assert_eq!(
            card_json(&canvas, &card.id),
            serde_json::json!({
                "v": 1, "id": card.id, "kind": "media", "title": "latest.mov",
                "createdMs": card.created_ms, "source": "cli",
                "mime": "video/mp4", "bytes": MP4.len(), "sha256": null,
                "origin": clip, "media": "video",
            })
        );
        assert_eq!(get(&canvas, &card.id).unwrap().0, card);
        assert_eq!(path(&canvas, &card.id).unwrap(), clip.to_str().unwrap());
        assert!(open_media(&card).is_ok());

        let info = || media_info(&canvas, &card.id).unwrap();
        let now = |exists, bytes| MediaInfo { exists, bytes };
        assert_eq!(info(), now(true, MP4.len() as u64));
        fs::write(&clip, b"text").unwrap();
        assert_eq!(info(), now(true, 4));
        assert!(open_media(&card).is_err());
        fs::remove_file(&clip).unwrap();
        assert_eq!(info(), now(false, 0));
        assert!(path(&canvas, &card.id).is_err());
        fs::create_dir(&clip).unwrap();
        assert_eq!(info(), now(false, 0));

        let image = add(&canvas, inline(PNG)).unwrap();
        assert!(media_info(&canvas, &image.id).is_err());
        assert!(open_media(&image).is_err());
        assert_eq!(
            serde_json::to_value(now(true, 7)).unwrap(),
            serde_json::json!({ "exists": true, "bytes": 7 })
        );
    }

    #[test]
    fn a_media_card_has_to_name_a_media_file() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let err = |name: &str, bytes: &[u8]| {
            let file = tmp.path().join(name);
            fs::write(&file, bytes).unwrap();
            add(&canvas, media_file(&file)).unwrap_err()
        };
        for (name, bytes) in [
            ("notes.mp4", &b"text"[..]),
            ("a.webm", b"<html>"),
            ("a.mp3", PNG),
            ("empty.wav", b""),
            ("a.txt", MP4),
        ] {
            assert_eq!(err(name, bytes), media::REFUSED, "{name}");
        }
        assert!(err("a\nb.mp4", MP4).contains("plain text"));
        assert!(!canvas.exists());

        // The type in card.json does not count, the name does.
        let clip = tmp.path().join("clip.mp4");
        fs::write(&clip, MP4).unwrap();
        let card = add(&canvas, media_file(&clip)).unwrap();
        let file = canvas.join("cards").join(&card.id).join("card.json");
        let good = fs::read_to_string(&file).unwrap();
        fs::write(&file, good.replace("video/mp4", "text/html")).unwrap();
        assert_eq!(get(&canvas, &card.id).unwrap().0, card);
        for origin in ["/a/page.html".into(), serde_json::Value::Null] {
            let mut json: serde_json::Value = serde_json::from_str(&good).unwrap();
            json["origin"] = origin;
            fs::write(&file, json.to_string()).unwrap();
            assert!(get(&canvas, &card.id).is_err());
        }
    }

    #[test]
    fn media_counts_as_a_card_and_not_as_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        // Sparse: far over the limit below, and no bytes on disk.
        let clip = tmp.path().join("clip.mp4");
        fs::write(&clip, MP4).unwrap();
        let file = OpenOptions::new().write(true).open(&clip).unwrap();
        file.set_len(4096 * MIB).unwrap();
        let limits = Limits {
            cards: 3,
            bytes: 100,
        };
        let mut ids = Vec::new();
        for n in 0..4 {
            let card = add_at(&canvas, media_file(&clip), 1_798_675_200_000 + n, &limits).unwrap();
            assert_eq!(card.bytes, 4096 * MIB);
            ids.insert(0, card.id);
        }
        assert_eq!(listed(&canvas), ids[..3]);
    }

    #[test]
    fn rejected_cards_leave_nothing_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let err = |new| add(&canvas, new).unwrap_err();

        assert!(err(inline(b"plain text")).starts_with("not an image"));
        assert!(err(inline(b"")).starts_with("not an image"));
        assert!(err(from_file(&tmp.path().join("nope.png"))).contains("could not read"));
        assert!(err(from_file(tmp.path())).ends_with("not a regular file"));
        // Sparse, so nothing that size is written or read.
        let big = tmp.path().join("big.png");
        let f = File::create(&big).unwrap();
        f.set_len(Kind::Image.cap() + 1).unwrap();
        assert!(err(from_file(&big)).ends_with("big.png: over the 32 MiB limit"));
        assert_eq!(err(of_kind(Kind::Media, MP4)), "media needs a file");
        assert!(!canvas.exists());
    }

    #[test]
    fn inline_content_is_capped_at_the_limit() {
        let read = |len: u64| {
            let input = Input::Inline(Box::new(io::repeat(0).take(len)));
            read_content(input, 2 * MIB).map(|c| c.bytes.len() as u64)
        };
        assert_eq!(read(2 * MIB), Ok(2 * MIB));
        assert_eq!(
            read(2 * MIB + 1),
            Err("could not read the content: over the 2 MiB limit".into())
        );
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
            .map(|ms| add_at(tmp.path(), inline(PNG), ms, &LIMITS).unwrap().id)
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
        for i in 0..LIMITS.cards {
            fs::create_dir_all(cards.join(format!("{:013}-00000000", i + 1))).unwrap();
        }
        let a = add_at(tmp.path(), inline(PNG), 1_000, &LIMITS).unwrap();
        let b = add_at(tmp.path(), inline(PNG), 1_001, &LIMITS).unwrap();
        let left = names(&cards);
        assert_eq!(left.len(), LIMITS.cards);
        assert_eq!(left[0], "0000000000003-00000000");
        assert_eq!(left[LIMITS.cards - 2..], [a.id, b.id]);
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
        let (mime, mut asset) = open_image(tmp.path(), &png.id).unwrap();
        assert_eq!(mime, "image/png");
        let mut bytes = Vec::new();
        asset.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, PNG);
    }

    // -- hostile canvases ---------------------------------------------------

    pub fn fifo(p: &Path) {
        let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    /// Run `f` on a thread of its own: a read that blocks fails the test
    /// instead of hanging it.
    pub fn in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()));
        rx.recv_timeout(Duration::from_secs(10)).expect("blocked")
    }

    /// Replace `p` with something that is not a plain file, each in turn, and
    /// run `check` on it.
    pub fn each_hostile_file(p: &Path, target: &Path, cap: u64, check: impl Fn(&str)) {
        let kinds: [(&str, &dyn Fn()); 5] = [
            ("symlink", &|| symlink(target, p).unwrap()),
            ("endless", &|| symlink("/dev/zero", p).unwrap()),
            ("fifo", &|| fifo(p)),
            ("dir", &|| fs::create_dir(p).unwrap()),
            ("oversized", &|| {
                File::create(p).unwrap().set_len(cap + 1).unwrap();
            }),
        ];
        fs::remove_file(p).unwrap();
        for (name, make) in kinds {
            make();
            check(name);
            let _ = fs::remove_file(p).or_else(|_| fs::remove_dir(p));
        }
    }

    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn symlinked_cards_are_refused_everywhere() {
        let tmp = tempfile::tempdir().unwrap();
        let (canvas, project) = (tmp.path().join("c1"), tmp.path().join("project"));
        fs::create_dir(&canvas).unwrap();
        let real = tmp.path().join("other");
        let card = add(&real, inline(PNG)).unwrap();
        fs::rename(real.join("cards"), &project).unwrap();
        symlink(&project, canvas.join("cards")).unwrap();

        assert!(add(&canvas, inline(PNG)).is_err());
        assert!(list(&canvas).is_err());
        assert!(get(&canvas, &card.id).is_err());
        assert!(delete(&canvas, &card.id).is_err());
        assert!(clear(&canvas).is_err());
        assert_eq!(names(&project), [card.id.as_str()]);

        // The same with the canvas itself a link to a good one.
        fs::create_dir(&real).ok();
        fs::rename(&project, real.join("cards")).unwrap();
        let link = tmp.path().join("link");
        symlink(&real, &link).unwrap();
        assert!(get(&real, &card.id).is_ok());
        assert!(get(&link, &card.id).is_err());
        assert!(add(&link, inline(PNG)).is_err());
        // And with a file in its place.
        fs::remove_file(canvas.join("cards")).unwrap();
        fs::write(canvas.join("cards"), "x").unwrap();
        assert!(add(&canvas, inline(PNG)).is_err());
    }

    #[test]
    fn a_symlinked_card_dir_is_not_a_card() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add(tmp.path(), inline(SVG.as_bytes())).unwrap();
        let dir = tmp.path().join("cards").join(&card.id);
        let away = tmp.path().join("away");
        fs::rename(&dir, &away).unwrap();
        symlink(&away, &dir).unwrap();
        assert!(listed(tmp.path()).is_empty());
        assert!(get(tmp.path(), &card.id).is_err());
        assert!(text(tmp.path(), &card.id).is_err());
        assert!(open_image(tmp.path(), &card.id).is_err());
        assert!(path(tmp.path(), &card.id).is_err());
        // Deleting it removes the link only.
        delete(tmp.path(), &card.id).unwrap();
        assert!(names(&tmp.path().join("cards")).is_empty());
        assert_eq!(names(&away), ["asset", "card.json"]);
    }

    #[test]
    fn hostile_files_in_a_card_are_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let card = add(&canvas, inline(SVG.as_bytes())).unwrap();
        let dir = canvas.join("cards").join(&card.id);
        let run = |f: fn(&Path, &str) -> bool| {
            let (canvas, id) = (canvas.clone(), card.id.clone());
            in_time(move || f(&canvas, &id))
        };
        let good = tmp.path().join("good");

        fs::copy(dir.join("asset"), &good).unwrap();
        each_hostile_file(&dir.join("asset"), &good, Kind::Image.cap(), |what| {
            assert!(run(|c, id| text(c, id).is_err()), "text: {what}");
            assert!(run(|c, id| open_image(c, id).is_err()), "copy: {what}");
        });
        fs::copy(dir.join("card.json"), &good).unwrap();
        each_hostile_file(&dir.join("card.json"), &good, MAX_CARD_JSON, |what| {
            assert!(run(|c, id| get(c, id).is_err()), "get: {what}");
            assert!(
                run(|c, _| list(c).is_ok_and(|(ok, bad)| ok.is_empty() && bad.len() == 1)),
                "list: {what}"
            );
        });
    }

    #[test]
    fn a_fifo_given_to_add_is_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.png");
        fifo(&p);
        let canvas = tmp.path().join("c1");
        let err = in_time(move || add(&canvas, from_file(&p)).unwrap_err());
        assert!(err.ends_with("not a regular file"), "{err}");
    }

    #[test]
    fn only_the_six_image_types_make_an_image_card() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add(tmp.path(), inline(PNG)).unwrap();
        let json = tmp.path().join("cards").join(&card.id).join("card.json");
        let good = fs::read_to_string(&json).unwrap();
        for mime in ["text/html", "image/png; x", "IMAGE/PNG", ""] {
            fs::write(&json, good.replace("image/png", mime)).unwrap();
            assert!(get(tmp.path(), &card.id).is_err(), "{mime}");
            assert_eq!(list(tmp.path()).unwrap().1.len(), 1, "{mime}");
        }
        for mime in image::MIMES {
            fs::write(&json, good.replace("image/png", mime)).unwrap();
            assert!(get(tmp.path(), &card.id).is_ok(), "{mime}");
        }
    }

    #[test]
    fn oversized_pixels_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mut png = PNG.to_vec();
        png[16..24].copy_from_slice(&[0, 0, 0x4e, 0x20, 0, 0, 0x4e, 0x20]);
        assert_eq!(
            add(tmp.path(), inline(&png)).unwrap_err(),
            "image is 20000 x 20000 pixels; the limit is 64 megapixels"
        );
        assert!(!tmp.path().join("cards").exists());
    }

    #[test]
    fn a_far_future_id_neither_moves_the_clock_nor_outlives_a_trim() {
        let tmp = tempfile::tempdir().unwrap();
        let cards = tmp.path().join("cards");
        let far = ["9999999999999-00000000", "0000086500000-00000000"];
        for id in far {
            fs::create_dir_all(cards.join(id)).unwrap();
        }
        let limits = Limits {
            cards: 4,
            bytes: MIB,
        };
        let add = || add_at(tmp.path(), inline(PNG), 1_000, &limits).unwrap();
        let (a, b) = (add(), add());
        // Within the limits they stay: a clock set back by days is no reason
        // to lose cards.
        assert_eq!(names(&cards).len(), 4);
        let c = add();
        assert_eq!(
            [a.created_ms, b.created_ms, c.created_ms],
            [1000, 1001, 1002]
        );
        assert_eq!(names(&cards), [&a.id[..], &b.id, &c.id, far[0]]);
        let d = add();
        assert_eq!(names(&cards), [&a.id[..], &b.id, &c.id, &d.id]);
        let e = add();
        assert_eq!(names(&cards), [&b.id[..], &c.id, &d.id, &e.id]);
    }

    #[test]
    fn trims_to_the_byte_limit_but_keeps_the_new_card() {
        let tmp = tempfile::tempdir().unwrap();
        let limits = Limits {
            cards: 200,
            bytes: 100,
        };
        let add = |len: usize| {
            let mut png = PNG.to_vec();
            png.resize(len, 0);
            add_at(tmp.path(), inline(&png), 1_000, &limits).unwrap().id
        };
        let (a, b) = (add(50), add(50));
        assert_eq!(listed(tmp.path()), [b.as_str(), a.as_str()]);
        // The claimed size does not count, the one on disk does.
        let json = tmp.path().join("cards").join(&b).join("card.json");
        let lie = fs::read_to_string(&json)
            .unwrap()
            .replace("\"bytes\":50", "\"bytes\":0");
        fs::write(&json, lie).unwrap();
        let c = add(60);
        assert_eq!(listed(tmp.path()), [c.as_str()]);
        let d = add(500);
        assert_eq!(listed(tmp.path()), [d.as_str()]);
        assert_eq!(LIMITS.bytes, 1 << 30);
    }

    #[test]
    fn add_sweeps_what_dead_producers_left() {
        let tmp = tempfile::tempdir().unwrap();
        let cards = tmp.path().join("cards");
        let old = SystemTime::now() - Duration::from_secs(61);
        let id = "1798675200000-0a1b2c3d";
        for (name, aged) in [
            (format!(".tmp-{id}"), true),
            (".tmp-1798675200000-0a1b2c3e".into(), false),
            (".tmp-build".into(), true),
        ] {
            let dir = cards.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("asset"), "x").unwrap();
            if aged {
                File::open(&dir).unwrap().set_modified(old).unwrap();
            }
        }
        let card = add(tmp.path(), inline(PNG)).unwrap();
        assert_eq!(
            names(&cards),
            [".tmp-1798675200000-0a1b2c3e", ".tmp-build", &card.id]
        );
    }

    #[test]
    fn a_taken_tmp_name_does_not_stop_a_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let card = add(tmp.path(), inline(PNG)).unwrap();
        let cards = tmp.path().join("cards");
        fs::write(cards.join(format!("{TMP_PREFIX}{}", card.id)), "x").unwrap();
        delete(tmp.path(), &card.id).unwrap();
        assert!(!cards.join(&card.id).exists());
    }

    #[test]
    fn concurrent_adds_all_land() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..5 {
                        let card = add(&canvas, inline(PNG)).unwrap();
                        // A reader never sees half a card.
                        assert!(listed(&canvas).contains(&card.id));
                    }
                });
            }
        });
        assert_eq!(listed(&canvas).len(), 40);
        assert_eq!(names(&canvas.join("cards")).len(), 40);
    }

    #[test]
    fn stored_files_are_private() {
        let tmp = tempfile::tempdir().unwrap();
        let canvas = tmp.path().join("c1");
        let card = add(&canvas, inline(PNG)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = canvas.join("cards").join(&card.id);
        for d in [&canvas, &canvas.join("cards"), &dir] {
            assert_eq!(mode(d), 0o700, "{d:?}");
        }
        for f in ["asset", "card.json"] {
            assert_eq!(mode(&dir.join(f)), 0o600, "{f}");
        }
    }

    #[test]
    fn path_is_the_origin_while_it_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let canvas = base.join("c1");
        let asset = |id: &str| canvas.join("cards").join(id).join("asset");
        let file = base.join("a.png");
        fs::write(&file, PNG).unwrap();
        let card = add(&canvas, from_file(&file)).unwrap();
        assert_eq!(Path::new(&path(&canvas, &card.id).unwrap()), file);
        fs::remove_file(&file).unwrap();
        assert_eq!(
            Path::new(&path(&canvas, &card.id).unwrap()),
            asset(&card.id)
        );

        let odd = base.join("a\nb.png");
        fs::write(&odd, PNG).unwrap();
        for new in [inline(PNG), from_file(&odd)] {
            let card = add(&canvas, new).unwrap();
            assert_eq!(
                Path::new(&path(&canvas, &card.id).unwrap()),
                asset(&card.id)
            );
        }
        delete(&canvas, &card.id).unwrap();
        assert_eq!(
            path(&canvas, &card.id).unwrap_err(),
            "This card was deleted"
        );
    }
}
