//! What an audio or video file is: its type by the extension, checked against
//! its first bytes.
//!
//! A media card has no copy of its file, so the file can be another one at any
//! time: [`open`] makes every check again, on the open file, and is the only
//! way the content is reached.

use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::Path;

use super::store::{Media, open_regular};

/// What the user is told about a file that is none of [`FORMATS`].
pub const REFUSED: &str = "this is not an audio or video file the canvas plays";
/// As many bytes as [`Container::starts`] looks at.
const HEAD: usize = 12;

/// The kinds of file [`Container::starts`] tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Mpeg,
    Wave,
    Ogg,
    Flac,
    Adts,
    Iso,
    Ebml,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Format {
    ext: &'static str,
    pub media: Media,
    pub mime: &'static str,
    container: Container,
}

const fn format(
    ext: &'static str,
    media: Media,
    mime: &'static str,
    container: Container,
) -> Format {
    Format {
        ext,
        media,
        mime,
        container,
    }
}

const FORMATS: [Format; 13] = [
    format("mp3", Media::Audio, "audio/mpeg", Container::Mpeg),
    format("wav", Media::Audio, "audio/wav", Container::Wave),
    format("ogg", Media::Audio, "audio/ogg", Container::Ogg),
    format("oga", Media::Audio, "audio/ogg", Container::Ogg),
    format("opus", Media::Audio, "audio/ogg", Container::Ogg),
    format("flac", Media::Audio, "audio/flac", Container::Flac),
    format("m4a", Media::Audio, "audio/mp4", Container::Iso),
    format("aac", Media::Audio, "audio/aac", Container::Adts),
    format("mp4", Media::Video, "video/mp4", Container::Iso),
    format("m4v", Media::Video, "video/mp4", Container::Iso),
    format("webm", Media::Video, "video/webm", Container::Ebml),
    format("mkv", Media::Video, "video/x-matroska", Container::Ebml),
    format("mov", Media::Video, "video/quicktime", Container::Iso),
];

/// Every extension a media file may have.
pub fn extensions() -> Vec<&'static str> {
    FORMATS.iter().map(|f| f.ext).collect()
}

/// The format a file name's extension stands for, in any letter case.
pub fn format_of(path: &Path) -> Option<&'static Format> {
    let ext = path.extension()?;
    FORMATS.iter().find(|f| ext.eq_ignore_ascii_case(f.ext))
}

impl Container {
    /// Whether a file with these first bytes is this container.
    fn starts(self, b: &[u8]) -> bool {
        match self {
            Container::Mpeg => b.starts_with(b"ID3") || is_mpeg_frame(b),
            Container::Wave => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE"),
            Container::Ogg => b.starts_with(b"OggS"),
            Container::Flac => b.starts_with(b"fLaC"),
            Container::Adts => is_adts(b),
            // The box after its size. A still picture (AVIF, HEIC) is the same
            // container under another brand.
            Container::Iso => {
                b.get(4..8) == Some(b"ftyp")
                    && b.get(8..12).is_some_and(|brand| {
                        ![&b"avif"[..], b"avis", b"heic", b"heix", b"mif1", b"msf1"]
                            .contains(&brand)
                    })
            }
            Container::Ebml => b.starts_with(b"\x1a\x45\xdf\xa3"),
        }
    }
}

/// The header of an MPEG audio frame, layer II or III, with no reserved value
/// in it. Layer I is left out: nobody has such files, and its header is how
/// text in UTF-16 starts.
fn is_mpeg_frame(b: &[u8]) -> bool {
    let [0xff, v, r, ..] = *b else { return false };
    let (version, layer) = ((v >> 3) & 3, (v >> 1) & 3);
    v & 0xe0 == 0xe0
        && version != 1
        && matches!(layer, 1 | 2)
        && !matches!(r >> 4, 0 | 15)
        && (r >> 2) & 3 != 3
}

/// The header of an ADTS frame: the same sync bits with layer 0, and one of the
/// thirteen sample rates.
fn is_adts(b: &[u8]) -> bool {
    matches!(*b, [0xff, v, r, ..] if v & 0xf6 == 0xf0 && (r >> 2) & 15 < 13)
}

/// An audio or video file that passed every check, open at its start.
pub struct Opened {
    pub file: File,
    pub bytes: u64,
    pub format: &'static Format,
}

/// Open the file at `path`, which has every link resolved already: a regular
/// file whose first bytes go with its extension. Never blocks on a FIFO. A
/// link in the path, which was not there when the card was made, is refused.
pub fn open(path: &Path) -> Result<Opened, String> {
    let fail = |e: io::Error| format!("could not read {}: {e}", path.display());
    let format = format_of(path).ok_or(REFUSED)?;
    if fs::canonicalize(path).map_err(fail)? != path {
        return Err(format!("could not read {}: it is a link", path.display()));
    }
    let mut file = open_regular(path, u64::MAX, libc::O_NOFOLLOW).map_err(fail)?;
    let bytes = file.metadata().map_err(fail)?.len();
    let mut head = Vec::with_capacity(HEAD);
    (&mut file)
        .take(HEAD as u64)
        .read_to_end(&mut head)
        .map_err(fail)?;
    if !format.container.starts(&head) {
        return Err(REFUSED.into());
    }
    file.rewind().map_err(fail)?;
    Ok(Opened {
        file,
        bytes,
        format,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::store::tests::{PNG, each_hostile_file, in_time};
    use super::*;

    pub const MP4: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2";
    pub const MP3: &[u8] = b"\xff\xfb\x90\x64\0\0\0\0\0\0\0\0\0\0\0\0";

    /// A real start of a file, and the extensions it goes with.
    const STARTS: [(&[u8], &str); 16] = [
        (b"ID3\x04\0\0\0\0\0\x23TSSE", "mp3"),
        (MP3, "mp3"),
        // MPEG-2 layer III, MPEG-2.5 layer III, MPEG-1 layer II.
        (b"\xff\xf3\x40\xc4", "mp3"),
        (b"\xff\xe3\x18\xc4", "mp3"),
        (b"\xff\xfd\x80\x04", "mp3"),
        (b"RIFF\x24\x08\0\0WAVEfmt ", "wav"),
        (b"OggS\0\x02\0\0\0\0\0\0\0\0", "ogg oga opus"),
        (b"fLaC\0\0\0\x22\x10\0\x10\0", "flac"),
        (b"\xff\xf1\x50\x80\x01\x7f\xfc", "aac"),
        (b"\xff\xf9\x4c\x80\x01\x7f\xfc", "aac"),
        (b"\0\0\0\x1cftypM4A \0\0\x02\0", "m4a mp4 m4v mov"),
        (MP4, "m4a mp4 m4v mov"),
        (b"\0\0\0\x20ftypM4V \0\0\x02\0", "m4a mp4 m4v mov"),
        (b"\0\0\0\x14ftypqt  \0\0\x02\0", "m4a mp4 m4v mov"),
        (b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01webm", "webm mkv"),
        (b"\x1a\x45\xdf\xa3\xa3\x42\x86\x81\x01matroska", "webm mkv"),
    ];

    #[test]
    fn the_first_bytes_have_to_go_with_the_extension() {
        for (bytes, exts) in STARTS {
            for format in &FORMATS {
                assert_eq!(
                    format.container.starts(bytes),
                    exts.split(' ').any(|e| e == format.ext),
                    "{} {bytes:x?}",
                    format.ext
                );
            }
        }
        let utf16: Vec<u8> = "\u{feff}a text"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for bytes in [
            &b""[..],
            b"\xff",
            b"\xff\xfb",
            b"ID",
            b"\0\0\0\x18ftyp",
            b"just some text in a file",
            b"<!doctype html><html>",
            b"<script>alert(1)</script>",
            &utf16,
            PNG,
            b"\xff\xd8\xff\xe0\0\x10JFIF\0",
            b"RIFF\x24\0\0\0WEBPVP8 ",
            b"RIFF\x24\0\0\0AVI LIST",
            b"\0\0\0\x1cftypavif\0\0\0\0",
            b"\0\0\0\x1cftypheic\0\0\0\0",
            b"%PDF-1.7\n....",
            b"PK\x03\x04........",
            b"\x7fELF\x02\x01\x01\0\0\0\0\0",
            // Reserved version, bitrate and sample rate.
            b"\xff\xeb\x90\x64",
            b"\xff\xfb\xf0\x64",
            b"\xff\xfb\x9c\x64",
            b"\xff\xf1\x7c\x80",
        ] {
            for format in &FORMATS {
                assert!(!format.container.starts(bytes), "{} {bytes:x?}", format.ext);
            }
        }
    }

    #[test]
    fn the_type_comes_from_the_extension() {
        for (name, media, mime) in [
            ("a.mp3", Media::Audio, "audio/mpeg"),
            ("a.OPUS", Media::Audio, "audio/ogg"),
            ("a.m4a", Media::Audio, "audio/mp4"),
            ("a.b.M4v", Media::Video, "video/mp4"),
            ("a.mkv", Media::Video, "video/x-matroska"),
            ("a.mov", Media::Video, "video/quicktime"),
        ] {
            let format = format_of(Path::new(name)).unwrap();
            assert_eq!((format.media, format.mime), (media, mime), "{name}");
        }
        for name in ["a", "mp4", ".mp4", "a.html", "a.mp4.txt", "a.avi", "a.mp4 "] {
            assert_eq!(format_of(Path::new(name)), None, "{name}");
        }
        for format in &FORMATS {
            let (kind, _) = format.mime.split_once('/').unwrap();
            let media = serde_json::to_value(format.media).unwrap();
            assert_eq!(media, kind);
        }
    }

    #[test]
    fn opens_only_a_plain_file_of_the_right_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = base.join(name);
            fs::write(&path, bytes).unwrap();
            path
        };
        let err = |path: &Path| {
            let path = path.to_path_buf();
            in_time(move || open(&path).err())
        };
        let clip = file("clip.mp4", MP4);
        let opened = open(&clip).unwrap();
        assert_eq!(opened.bytes, MP4.len() as u64);
        let mut all = Vec::new();
        (&opened.file).read_to_end(&mut all).unwrap();
        assert_eq!(all, MP4);

        for (name, bytes) in [
            ("notes.mp4", &b"just some text"[..]),
            ("page.webm", b"<!doctype html><script>x</script>"),
            ("picture.mp3", PNG),
            ("empty.wav", b""),
            ("clip.txt", MP4),
            ("clip", MP4),
        ] {
            assert_eq!(err(&file(name, bytes)).as_deref(), Some(REFUSED), "{name}");
        }
        assert!(err(&base.join("none.mp4")).is_some());
        // Not resolved.
        fs::create_dir(base.join("sub")).unwrap();
        assert!(err(&base.join("sub/../clip.mp4")).is_some());
        assert!(err(Path::new("clip.mp4")).is_some());
        std::os::unix::fs::symlink(&base, base.join("sub/link")).unwrap();
        assert!(err(&base.join("sub/link/clip.mp4")).is_some());

        let good = file("good.mp4", MP4);
        // The size is no reason to refuse: an endless or a large file is one
        // with other first bytes here.
        each_hostile_file(&clip, &good, 1024, |what| {
            assert!(err(&clip).is_some(), "{what}");
        });
    }
}
