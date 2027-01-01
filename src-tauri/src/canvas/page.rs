//! HTML pages (CONTRACT.md "Stage 4 decisions"): which ones may appear at
//! once, and the policies that hold them.
//!
//! A frame has no process of its own in WebKitGTK, so a script that loops or a
//! picture that takes gigabytes to draw stalls the whole window. [`is_static`] only picks the default, shown at
//! once or after a click; what a page may do is up to the policy it is served
//! with, which is also written into it.

use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use super::image;

/// The policies differ in their scripts only.
macro_rules! page_csp {
    ($scripts:literal) => {
        concat!(
            "default-src 'none'; script-src ",
            $scripts,
            "; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; \
             font-src data:; connect-src 'none'; frame-src 'none'; object-src 'none'; \
             base-uri 'none'; form-action 'none'"
        )
    };
}

/// For a page that runs its own inline scripts, after the user's click.
pub const PAGE_CSP: &str = page_csp!("'unsafe-inline'");
/// For a page that appears at once.
pub const STATIC_PAGE_CSP: &str = page_csp!("'none'");

pub const MIME: &str = "text/html; charset=utf-8";
/// What can follow a tag's name.
const END_OF_NAME: [char; 7] = [' ', '\t', '\n', '\r', '\x0c', '/', '>'];
/// More than [`with_policy`] adds to a page.
pub const POLICY_ROOM: u64 = 1024;
/// A larger page is not looked at.
const STATIC_BYTES: usize = 1024 * 1024;

/// What makes a page more than a static one, wherever it stands. A prefix is
/// enough: `<frame` is also `<frameset`.
const ACTIVE: [&str; 9] = [
    "<script",
    "javascript:",
    "<iframe",
    "<frame",
    "<object",
    "<embed",
    "<base",
    "<link",
    "<form",
];
/// The URL of a picture that nothing here looks into.
const SVG_URL: &str = "data:image/svg";
const DATA: &str = "data:";
/// Looking at one can take a look at all that is before it.
const MAX_DATA_URLS: usize = 1000;
/// As forgiving as a browser about the end of the text.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// The policy for a page that is static or not.
pub fn policy(is_static: bool) -> &'static str {
    if is_static { STATIC_PAGE_CSP } else { PAGE_CSP }
}

/// True when nothing in the page can run a script or lead elsewhere, its inline
/// SVG is plain ([`image::is_plain_inline_svg`]) and its `data:` URLs are
/// pictures of ordinary size. Errs towards false: text, comments and styles
/// count as markup.
pub fn is_static(html: &str) -> bool {
    if html.len() > STATIC_BYTES {
        return false;
    }
    let source = html;
    let html = source.to_ascii_lowercase();
    !ACTIVE.iter().any(|s| html.contains(s))
        // Where the name stands does not matter: finding the end of the tag
        // it belongs to would be one more thing to get wrong.
        && !(html.contains("<meta") && html.contains("http-equiv"))
        && !has_handler(&html)
        && plain_graphics(&html)
        && plain_data_urls(source, &html)
}

/// True when every `data:` URL is a raster image written out plainly, and all
/// of them together have no more pixels than one image card may have. `lower`
/// is `html` in lower case, so places in one are places in the other.
///
/// Those found to be fine are taken out. What is left must not have a `data:`
/// URL in any reading, so whatever is written or wrapped in another way fails.
fn plain_data_urls(html: &str, lower: &str) -> bool {
    if lower.matches(DATA).count() > MAX_DATA_URLS {
        return false;
    }
    let (mut rest, mut from, mut pixels) = (String::new(), 0, 0);
    for (at, _) in lower.match_indices(DATA) {
        if let Some((end, size)) = raster_url(html, lower, at) {
            pixels += size;
            rest.push_str(&lower[from..at]);
            // What is before and after it must not become one word.
            rest.push(char::REPLACEMENT_CHARACTER);
            from = end;
        }
    }
    rest.push_str(&lower[from..]);
    pixels <= image::MAX_PIXELS && !has_data_url(&rest)
}

/// The end and the pixels of the image in `data:<type>;base64,<content>` at
/// `at`. The bytes say what it is: a browser does not go by the type either.
/// None for any other form, for anything but a raster image of a known size
/// within the limit, and when a browser might see the URL go on.
fn raster_url(html: &str, lower: &str, at: usize) -> Option<(usize, u64)> {
    let rest = &lower[at + DATA.len()..];
    let in_mime = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '+' | '-' | '.');
    let (mime, rest) = rest.split_at(rest.find(|c| !in_mime(c))?);
    let content = rest.strip_prefix(";base64,")?;
    if mime.contains("svg") {
        return None;
    }
    let start = lower.len() - content.len();
    let content = &html[start..];
    let len = content
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')))
        .unwrap_or(content.len());
    let end = start + len;
    if !is_whole(&lower[..at], &lower[end..]) {
        return None;
    }

    let bytes = BASE64.decode(&content[..len]).ok()?;
    let mime = image::sniff(&bytes)?;
    image::check_size(mime, &bytes).ok()?;
    let (w, h) = image::pixel_size(mime, &bytes)?;
    Some((end, u64::from(w) * u64::from(h)))
}

/// True when the text between `before` and `after` is a URL from its first to
/// its last character, if it is one at all.
fn is_whole(before: &str, after: &str) -> bool {
    let space = |c: char| c.is_ascii_whitespace();
    let (Some(prev), Some(next)) = (before.chars().next_back(), after.chars().next()) else {
        return false;
    };
    match (prev, next) {
        ('"', '"') | ('\'', '\'') | ('(', ')') => true,
        // An attribute without quotes.
        ('=', next) if space(next) || next == '>' => true,
        // One of several in a srcset, where a URL ends at white space.
        // Elsewhere base64 would go on behind it.
        _ => before.rfind(['"', '\'']).is_some_and(|quote| {
            before[..quote].ends_with("srcset=")
                && (space(prev) || quote == before.len() - 1)
                && (space(next) || after.as_bytes()[0] == before.as_bytes()[quote])
        }),
    }
}

/// True when some reading of the page has a `data:` URL, the only kind its
/// policy lets a page load anything from.
///
/// HTML, CSS and URLs each have their own way to write a character, and which
/// of them apply depends on the place. So all the combinations are looked at,
/// for the whole page.
fn has_data_url(html: &str) -> bool {
    // A style element has no character references, an attribute has.
    [html.to_owned(), decode(html, '&', reference)]
        .iter()
        .any(|html| {
            let css = decode(html, '\\', css_escape);
            [html, &css].into_iter().any(|text| {
                // Percent signs should count after the comma only; no need to
                // rely on that.
                starts_data_url(&squeeze(text))
                    || starts_data_url(&squeeze(&decode(text, '%', percent)))
                    // Escapes next to a URL: nothing a page needs.
                    || html.contains('\\') && squeeze(text).contains("url(")
            })
        })
}

/// True for a `data:` that may be the start of a URL. That is one behind a
/// quote, a bracket, a `=` or a comma; so as not to miss a way to write those,
/// it is taken for a word only behind what none of them ends with, as in
/// "Source data: 2026". The name of an SVG is refused there too.
fn starts_data_url(squeezed: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || !c.is_ascii() || matches!(c, '>' | '.' | ':' | '{');
    squeezed.contains(SVG_URL)
        || squeezed
            .match_indices(DATA)
            .any(|(at, _)| !squeezed[..at].chars().next_back().is_none_or(word))
}

/// In lower case, without the white space and control characters a browser
/// drops from a URL.
fn squeeze(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// `s` with what `escape` reads after each `mark` in place of it: a character
/// and how much of the text it took. The mark stays where that is None.
fn decode(s: &str, mark: char, escape: fn(&str) -> Option<(char, usize)>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once(mark) {
        out.push_str(before);
        let (c, len) = escape(after).unwrap_or((mark, 0));
        out.push(c);
        rest = &after[len..];
    }
    out + rest
}

/// A character by its number. One that does not exist is no letter of a URL.
fn character(digits: &str, radix: u32) -> char {
    u32::from_str_radix(digits, radix)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// An HTML character reference, after the `&`: any number, with or without the
/// semicolon, and the names of what has a part in a URL or an escape. No ASCII
/// letter has a name.
fn reference(s: &str) -> Option<(char, usize)> {
    const NAMES: [(&str, char); 7] = [
        ("colon;", ':'),
        ("sol;", '/'),
        ("tab;", '\t'),
        ("newline;", '\n'),
        ("bsol;", '\\'),
        ("lpar;", '('),
        ("percnt;", '%'),
    ];
    let Some(number) = s.strip_prefix('#') else {
        return NAMES
            .into_iter()
            .find(|(name, _)| {
                s.get(..name.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
            .map(|(name, c)| (c, name.len()));
    };
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (number, 10),
    };
    let len = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let end = s.len() - digits.len() + len;
    (len > 0).then(|| {
        let semicolon = usize::from(s[end..].starts_with(';'));
        (character(&digits[..len], radix), end + semicolon)
    })
}

/// A CSS escape, after the backslash: up to six hex digits and one white
/// space, or any other character for itself.
fn css_escape(s: &str) -> Option<(char, usize)> {
    let len = s.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
    if len == 0 {
        return s.chars().next().map(|c| (c, c.len_utf8()));
    }
    let space = usize::from(s[len..].starts_with(|c: char| c.is_ascii_whitespace()));
    Some((character(&s[..len], 16), len + space))
}

/// A percent-encoded ASCII character, after the `%`.
fn percent(s: &str) -> Option<(char, usize)> {
    let digits = s
        .get(..2)
        .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((character(digits, 16), 2)).filter(|(c, _)| c.is_ascii())
}

/// True when every inline SVG is plain. Every `<svg` counts, also one in a
/// comment. Outside of them nothing is an SVG element: there `<use>` is an
/// unknown tag that draws nothing.
fn plain_graphics(html: &str) -> bool {
    html.match_indices("<svg")
        .filter(|(at, tag)| html[at + tag.len()..].starts_with(END_OF_NAME))
        .all(|(at, _)| {
            let html = &html[at..];
            svg_len(html).is_some_and(|len| image::is_plain_inline_svg(&html[..len]))
        })
}

/// Where the `<svg>` that `html`, in lower case, starts with ends for a
/// browser. None when that is not simple to tell: what follows a wrong end
/// would not be looked at.
fn svg_len(html: &str) -> Option<usize> {
    let (mut at, mut depth) = (0, 0usize);
    while let Some(i) = html[at..].find('<') {
        at += i;
        let rest = &html[at..];
        if rest.starts_with("<!--") {
            match comment_end(rest) {
                Some(len) => at += len,
                None => break,
            }
            continue;
        }
        let closing = rest.starts_with("</");
        let name = &rest[1 + usize::from(closing)..];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        // Cut off: no tag.
        let Some(len) = tag_end(rest.as_bytes(), |_| {}) else {
            break;
        };
        // A `<` in an attribute's value would be taken for a tag.
        if rest[1..len].contains('<') {
            return None;
        }
        at += len;
        match (name.split(END_OF_NAME).next(), closing) {
            (Some("svg"), false) => depth += 1,
            (Some("svg"), true) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            // In these the browser reads HTML again, where a `</svg>` may be
            // text. Only text may be in them.
            (Some(name @ ("title" | "desc")), false) => {
                let inside = html[at..].find('<').map(|i| &html[at + i..])?;
                if !inside.strip_prefix("</")?.starts_with(name) {
                    return None;
                }
            }
            _ => {}
        }
    }
    // Never closed: all the rest is in it.
    Some(html.len())
}

/// True when a tag has an attribute whose name starts with `on`.
///
/// Every `<` before a letter is taken as the start of a tag, also in a comment
/// or an attribute's value, and read on its own. So each real tag is read from
/// its real start, and no quote before it can hide it.
fn has_handler(html: &str) -> bool {
    // Tags that never end are read to the end each time; a page with many of
    // those is not worth the time.
    let mut budget = 8 * STATIC_BYTES;
    for (at, _) in html.match_indices('<') {
        if !html[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let mut found = false;
        let end = tag_end(&html.as_bytes()[at..], |name| {
            found |= name.len() > 2 && name[..2].eq_ignore_ascii_case(b"on");
        });
        if found {
            return true;
        }
        match budget.checked_sub(end.unwrap_or(html.len() - at)) {
            Some(left) => budget = left,
            None => return true,
        }
    }
    false
}

/// The length of the tag `tag` starts with, by the rules of the HTML
/// tokenizer, and a call of `attribute` with each attribute's name. None when
/// it does not end: then it is no tag.
fn tag_end(tag: &[u8], mut attribute: impl FnMut(&[u8])) -> Option<usize> {
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c');
    let skip = |from: usize, stop: &dyn Fn(u8) -> bool| {
        tag[from..].iter().position(|b| stop(*b)).map(|i| from + i)
    };
    let mut at = skip(1, &|b| space(b) || b == b'/' || b == b'>')?;
    loop {
        at = skip(at, &|b| !space(b) && b != b'/')?;
        if tag[at] == b'>' {
            return Some(at + 1);
        }
        // A `=` in the first place is part of the name.
        let end = skip(at + 1, &|b| space(b) || matches!(b, b'/' | b'>' | b'='))?;
        attribute(&tag[at..end]);
        at = skip(end, &|b| !space(b))?;
        if tag[at] != b'=' {
            continue;
        }
        at = skip(at + 1, &|b| !space(b))?;
        at = match tag[at] {
            quote @ (b'"' | b'\'') => skip(at + 1, &|b| b == quote)? + 1,
            b'>' => at,
            _ => skip(at, &|b| space(b) || b == b'>')?,
        };
    }
}

/// The page with `policy` in a `<meta>` before anything of its own that the
/// policy is about.
pub fn with_policy(html: &str, policy: &str) -> String {
    let (before, after) = html.split_at(policy_place(html));
    format!("{before}<meta http-equiv=\"Content-Security-Policy\" content=\"{policy}\">{after}")
}

/// Behind `<head ...>`, else `<html ...>`, else the doctype, else the start. A
/// tag counts only where it opens the document: nothing but the others, white
/// space and comments before it. A later one is ignored by the browser, and
/// what stands before it would escape the policy.
fn policy_place(html: &str) -> usize {
    let (mut place, mut at) = (0, 0);
    loop {
        let rest = html[at..].trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
        at = html.len() - rest.len();
        let opens = |name: &str| {
            rest.as_bytes()
                .get(..name.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(name.as_bytes()))
        };
        let is_tag = |name: &str| opens(name) && rest[name.len()..].starts_with(END_OF_NAME);
        let (len, counts) = if rest.starts_with("<!--") {
            (comment_end(rest), false)
        } else if opens("<!doctype") {
            (rest.find('>').map(|i| i + 1), true)
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            // An XML declaration, for one: a comment to a browser.
            (rest.find('>').map(|i| i + 1), false)
        } else if is_tag("<html") || is_tag("<head") {
            (tag_end(rest.as_bytes(), |_| {}), true)
        } else {
            return place;
        };
        let Some(len) = len else { return place };
        at += len;
        if counts {
            place = at;
        }
        if is_tag("<head") {
            return place;
        }
    }
}

/// The length of the comment `s` starts with; `<!-->` is a whole one.
fn comment_end(s: &str) -> Option<usize> {
    let end = |from: usize, mark: &str| s[from..].find(mark).map(|i| from + i + mark.len());
    [end(2, "-->"), end(4, "--!>")].into_iter().flatten().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policies() {
        assert_eq!(
            PAGE_CSP,
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
             img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'; \
             frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"
        );
        assert_eq!(
            STATIC_PAGE_CSP,
            PAGE_CSP.replace("script-src 'unsafe-inline'", "script-src 'none'")
        );
        for csp in [PAGE_CSP, STATIC_PAGE_CSP] {
            assert!((with_policy("", csp).len() as u64) < POLICY_ROOM);
        }
    }

    #[test]
    fn static_pages() {
        for html in [
            "",
            "plain text",
            "<!doctype html><html lang=en><head><meta charset=utf-8><title>A</title>\
             <style>p { color: red }</style></head><body class='on'><p id=\"on\">A</p></body></html>",
            "<img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAASwAAADI' alt=\"a > b\">",
            "<a href='https://example.com/?one=1&on=2'>x</a>",
            "<svg viewBox='0 0 1 1'><path d='M0 0'/></svg>",
            "<details open><summary>More</summary>x</details>",
            // Words in text and in values are not attributes.
            "<p>set one=1 and front=2, onclick = 3</p>",
            "<p title=' onclick=x '>x</p>",
            "<p title=\"a 'b' onclick=x\">x</p>",
            "<p data-on=1 data-onclick='x' front=2>x</p>",
            "<style>a[x='1'] { content: ' on=1' }</style>",
            // Not tags.
            "1 < 2 onclick=x > 0",
            "</p onclick=x>",
            // The name is there, the tag is not.
            "the http-equiv attribute, a script, an iframe, a form",
        ] {
            assert!(is_static(html), "{html}");
        }
    }

    #[test]
    fn pages_that_wait_for_a_click() {
        for html in [
            "<script>x</script>",
            "<SCRIPT\nsrc=x>",
            "<ScRiPt/x>",
            "<p onclick=x>",
            "<p ONCLICK=x>",
            "<p\n  class=a\n  onClick\n  =\n  'x'>",
            "<p\tonclick=x>",
            "<p\x0conclick=x>",
            "<p class=\"a\"onclick=x>",
            "<p class='a'onclick=x>",
            "<p/onclick=x>",
            "<p a=b/ onclick=x>",
            "<p title='>' onclick=x>",
            "<p a= onclick=x onload=y>",
            "<p = onclick=x>",
            "<p ' onclick=x>",
            "<p \" onclick=x>",
            "<svg><animate onbegin=x /></svg>",
            "<body onload=x>",
            // A quote left open earlier hides nothing.
            "it's <p title=\"<p onclick=x>",
            "<!-- ' --><p onclick=x>",
            "<style>'</style><p onclick=x>",
            "<a href='javascript:x'>",
            "<a href=' JavaScript:x'>",
            "<meta http-equiv=refresh content='0;url=x'>",
            "<META\nHTTP-EQUIV='Refresh'>",
            "<meta content='>' http-equiv=refresh>",
            "<link rel=stylesheet href=x>",
            "<LINK rel=x>",
            "<base href=x>",
            "<form action=x>",
            "<iframe src=x>",
            "<frameset><frame src=x>",
            "<object data=x>",
            "<embed src=x>",
        ] {
            assert!(!is_static(html), "{html}");
        }
    }

    /// A diagram as a model writes it.
    const DIAGRAM: &str = "<!doctype html><html><head><title>Flow</title>\
        <style>.box { fill: #eee }</style></head><body><h1>Flow</h1>\
        <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 200 80\" role=\"img\">\
        <title>Flow</title><desc>Two boxes</desc><defs><linearGradient id=\"g\">\
        <stop offset=\"0\"/></linearGradient><clipPath id=\"c\"><rect width=\"9\"/></clipPath>\
        </defs><!-- boxes --><g class=\"box\" transform=\"translate(4 4)\">\
        <rect width=\"60\" height=\"30\" rx=\"4\" fill=\"url(#g)\"/>\
        <text x=\"30\" y=\"20\">A &amp; <tspan>B</tspan></text></g>\
        <path d=\"M64 19h60\" stroke=\"#333\"/><polygon points=\"1,1 2,2 3,1\"/></svg>\
        <p>Done</p></body></html>";

    #[test]
    fn plain_inline_svg_is_static() {
        let groups = |n: usize| format!("<svg>{}{}</svg>", "<g>".repeat(n), "</g>".repeat(n));
        for html in [
            DIAGRAM,
            &DIAGRAM.to_ascii_uppercase(),
            "<SvG><LinearGradient/><RECT/></sVg>",
            "<svg><svg x='1'><rect/></svg><circle/></svg>",
            "<svg><rect/></svg><div><p>between</p></div><svg><path/></svg>",
            "<svg><!-- </svg> --><rect/></svg><p>x</p>",
            "<svg><rect/>",
            "<svg></svg >",
            &groups(63),
            // Outside an svg these are unknown tags, or HTML of their own.
            "<use href='#a'></use><pattern></pattern><filter></filter>",
            "<svg><rect/></svg><use href='#a'/><mask></mask>",
            "<image src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAASwAAADI'>",
            "<svgs><use/></svgs>",
            "<a href='#x'>use a filter, a mask or a marker</a>",
            // Other pictures, and escapes without a URL.
            "<img srcset='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAASwAAADI 1x' alt='Tom &amp; Jerry&#39;s &#x2019;'>",
            "<style>p { background: url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAASwAAADI) }</style>",
            "<style>li::before { content: '\\2022' }</style><p>C:\\temp, 100%</p>",
            "<h2>Data: 2026</h2><p>Source data: a, b. {data: 1}, \"data\": 2</p>",
            "<p data-x='1'>metadata:x</p>",
            "<p>The data: image/png and svg files, R&D, &#; &#x; &nope; 5% %zz \u{e9}%\u{e9}</p>",
        ] {
            assert!(is_static(html), "{html}");
        }
    }

    #[test]
    fn heavy_graphics_wait_for_a_click() {
        for name in [
            "use",
            "USE",
            "pattern",
            "filter",
            "feGaussianBlur",
            "mask",
            "marker",
            "foreignObject",
            "image",
            "symbol",
            "animate",
            "animateTransform",
            "animateMotion",
            "set",
            "a",
            "switch",
            "style",
            "textPath",
            // Not SVG: a browser ends the svg here.
            "p",
        ] {
            for html in [
                format!("<svg><{name}/></svg>"),
                format!("<p>x</p><SVG\nviewBox='0 0 1 1'><g><{name} id='a'></{name}></g></SVG>"),
                format!("<svg><rect/></svg><svg><{name}></svg>"),
                format!("<svg><svg></svg><{name}></svg>"),
                // What looks like the end is none.
                format!("<svg><!-- </svg> --><{name}></svg>"),
                format!("<svg><!--> --><{name}></svg>"),
                format!("<svg><![CDATA[</svg>]]><{name}></svg>"),
                format!("<svg><text a='</svg>'></text><{name}></svg>"),
                format!("<svg><text a=\"'>\" b='</svg>'></text><{name}></svg>"),
                format!("<svg><title><title></svg></title></title><{name}></svg>"),
                format!("<svg><desc></svgx></desc><{name}></svg>"),
                // A start tag in a place where it looks like text.
                format!("<p title='<svg>'>x</p><svg><{name}></svg>"),
            ] {
                assert!(!is_static(&html), "{html}");
            }
        }
        let groups = "<g a='</g>'>".repeat(65);
        for html in [
            "<img src='data:image/svg+xml,x'>",
            "<img src='DATA:Image/SVG+xml;base64,AA'>",
            "<style>p { background: url(data:image/svg+xml;utf8,x) }</style>",
            "<svg><rect filter='url(#f)'/></svg>",
            "<svg><rect style='filter: blur(1px)'/></svg>",
            "<svg><path mask='url(#m)'/></svg>",
            "<svg><path marker-end='url(#m)'/></svg>",
            "<svg><clipPath id='a'><path clip-path='url(#b)'/></clipPath></svg>",
            "<svg><clippath id='a'><path clip-path='url&lpar;#b)'/></clippath></svg>",
            &format!("<svg>{}</svg>", "<g>".repeat(64)),
            &format!("<svg>{groups}</svg>"),
            &"<svg>".repeat(65),
        ] {
            assert!(!is_static(html), "{html}");
        }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let head = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";
        [&head[..], &w.to_be_bytes(), &h.to_be_bytes()].concat()
    }

    fn url(mime: &str, bytes: &[u8]) -> String {
        format!("data:{mime};base64,{}", BASE64.encode(bytes))
    }

    #[test]
    fn a_page_with_small_pictures_is_static() {
        let small = url("image/png", &png(300, 200));
        for place in [
            "<img src=\"@\" alt=x>",
            "<img src='@'>",
            "<img src=@>",
            "<img alt=x src=@ width=9>",
            "<IMG SRC=\"@\">",
            "<img srcset=\"@\">",
            "<img srcset=\"@ 1x, @ 2x\">",
            "<img srcset='\n  @ 100w,\n  @ 200w\n' src='@'>",
            "<picture><source srcset=\"@ 1x\"><img src=\"@\"></picture>",
            "<video poster=\"@\"></video>",
            "<style>p { background: url(@) }</style>",
            "<style>p { background: url(\"@\") no-repeat, URL('@') }</style>",
            "<p style=\"background: url(@)\">",
            "<p style=\"background: url('@')\">",
            "<p style=\"background: image-set('@' 1x)\">",
        ] {
            let html = place.replace('@', &small);
            assert!(is_static(&html), "{html}");
        }
        for (mime, bytes) in [
            // The type in the URL does not matter, the bytes do.
            ("text/plain", png(300, 200)),
            ("font/woff2", png(300, 200)),
            ("", png(300, 200)),
            ("image/gif", b"GIF89a\x2c\x01\xc8\0".to_vec()),
            (
                "image/jpeg",
                b"\xff\xd8\xff\xc0\0\x11\x08\0\xc8\x01\x2c".to_vec(),
            ),
            (
                "image/webp",
                b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x2b\x01\0\xc7\0\0".to_vec(),
            ),
            (
                "image/avif",
                b"\0\0\0\x10ftypavif\0\0\0\0\0\0\0\x14ispe\0\0\0\0\0\0\x01\x2c\0\0\0\xc8".to_vec(),
            ),
        ] {
            let url = url(mime, &bytes);
            assert!(is_static(&format!("<img src='{url}'>")), "{url}");
            // A browser does without the padding too.
            let bare = url.trim_end_matches('=');
            assert!(is_static(&format!("<img src='{bare}'>")), "{bare}");
        }
        // All of the page's pictures share one limit.
        let half = url("image/png", &png(8000, 4000));
        assert!(is_static(&format!("<img src='{half}'><img src='{half}'>")));
    }

    #[test]
    fn other_data_urls_wait_for_a_click() {
        let small = url("image/png", &png(300, 200));
        let half = url("image/png", &png(8000, 4000));
        let (head, content) = small.split_once(',').unwrap();
        let (a, b) = content.split_at(20);
        for url in [
            // Too many pixels, or not known how many.
            url("image/png", &png(8001, 8000)),
            url("image/png", &png(u32::MAX, u32::MAX)),
            url("text/plain", &png(30_000, 30_000)),
            url("image/png", &png(300, 200)[..20]),
            url("image/avif", b"\0\0\0\x10ftypavif\0\0\0\0"),
            // Not a picture.
            url("font/woff2", b"wOF2\0\x01\0\0\0\0\x12\x34"),
            url("font/ttf", b"\0\x01\0\0\0\x0a\0\x80"),
            url("image/png", b"OTTO\0\x0a\0\x80"),
            url("audio/mpeg", b"ID3\x04\0\0"),
            url("video/mp4", b"\0\0\0\x10ftypisom\0\0\0\0"),
            url("image/bmp", b"BM\0\0\0\0\0\0"),
            url("image/png", b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
            url("text/html", b"<p>x</p>"),
            url("image/svg+xml", &png(300, 200)),
            url("image/png", b""),
            // Not base64, or not to the end.
            "data:,hello".into(),
            "data:text/plain,hello".into(),
            "data:image/png,%89PNG".into(),
            "data:".into(),
            format!("{head},{}", &content[..content.len() - 3]),
            format!("{head},{a}=={b}"),
            format!("{head},{a}-_{b}"),
            format!("{head},{a}%2B{b}"),
            format!("{small}#x"),
            format!("{small}&#65;"),
            // Other ways to write the same: fine for a browser.
            format!("{head},{a} {b}"),
            format!("{head},{a}\n{b}"),
            format!("{head},{content} "),
            format!(" {small}"),
            small.replace(";base64", "; base64"),
            small.replace(";base64", ";charset=x;base64"),
            small.replace(";base64", ""),
            small.replace("data:", "data&colon;"),
            small.replace("data:", "&#100;ata:"),
            small.replace("data:", "&#100ata:"),
            small.replace("data:", "da\nta:"),
            small.replace("data:", "data&#58"),
        ] {
            for place in [
                "<img src=\"@\">",
                "<p style=\"background: url('@')\">",
                "<video poster='@'></video>",
                "<a href='@'>x</a>",
            ] {
                let html = place.replace('@', &url);
                assert!(!is_static(&html), "{html}");
                // A good one next to it changes nothing.
                let html = format!("<img src='{small}'>{html}");
                assert!(!is_static(&html), "{html}");
            }
        }
        for html in [
            format!("<img src='{half}'><p style='background: url({half})'><img src='{small}'>"),
            format!("<img srcset='{half} 1x, {half} 2x, {small} 3x'>"),
            format!("<img srcset='{small} 1x, data:,x 2x'>"),
            format!("<img srcset='{small} 1x,data:,x 2x'>"),
            format!("<img srcset='{small}, {small} 2x'>"),
            format!("<img src='{small}'>").repeat(MAX_DATA_URLS + 1),
            // Only in a srcset does white space end it.
            format!("<img src='{small} 1x'>"),
            format!("<p style=\"background: url({small}AA '\">"),
            // The quotes do not match, or there is no end.
            format!("<img src=\"{small}'>"),
            format!("<img src='{small}"),
            // Escapes, which a page with such a URL must not have at all.
            format!(
                r"<style>p {{ background: url('\64 {}') }}</style>",
                &small[1..]
            ),
            format!(
                r"<style>p {{ background: image-set('\64 {}' 1x) }}</style>",
                &small[1..]
            ),
            format!("<p style=\"background: url(&quot;{small}&quot;)\">"),
            format!("<p style=\"background: url(&#34{small}&#34)\">"),
            format!("<p style='background: url(&apos;{small}&apos;)'>"),
            format!("<p style='background: url&lpar;{small})'>"),
        ] {
            assert!(!is_static(&html), "{html}");
        }
    }

    #[test]
    fn a_disguised_svg_url_is_found() {
        // Everywhere a page can name a picture.
        for place in [
            "<img src=\"@\">",
            "<img src=@>",
            "<img srcset=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAASwAAADI 1x, @ 2x\">",
            "<picture><source srcset=\"@\"><img></picture>",
            "<input type=image src=\"@\">",
            "<video poster=\"@\"></video>",
            "<body background=\"@\">",
            "<p style=\"background: url('@')\">",
            "<p style=\"background: image-set('@' 1x)\">",
            "<style>p { background: url(@) }</style>",
            "<style>p { background-image: -webkit-image-set(\"@\" 1x) }</style>",
            "<style>p { list-style: url('@'); cursor: url(@), auto }</style>",
            "<style>p::after { content: url(\"@\") }</style>",
            "<style>p { mask-image: url(@); border-image: url(@) 1 }</style>",
            "<style>@import '@';</style>",
        ] {
            for url in [
                "data:image/svg+xml,x",
                "DATA:IMAGE/SVG+XML,x",
                // White space and control characters.
                " data:image/svg+xml,x",
                "da\nta:ima\tge/s\r\nvg+xml,x",
                "\x01data:image/svg+xml,x",
                "data: image/svg+xml,x",
                // Percent signs.
                "data:image%2Fsvg+xml,x",
                "data:image/%73%56g+xml,x",
            ] {
                let html = place.replace('@', url);
                assert!(!is_static(&html), "{html}");
            }
        }

        // Character references, in an attribute.
        for url in [
            "data&colon;image/svg+xml,x",
            "data:image&sol;svg+xml,x",
            "da&Tab;ta:image/s&NewLine;vg+xml,x",
            "&#100;ata:image/svg+xml,x",
            "&#100ata:image/svg+xml,x",
            "&#0000100;ata:image/svg+xml,x",
            "data:image/&#x73;vg+xml,x",
            "data:image/&#X73vg+xml,x",
            "data:image/&#x0053;vg+xml,x",
            "data&#58image&#47svg+xml,x",
            "data&#x3a;image&#x2F;svg+xml,x",
            "d&#9;ata:image/svg+xml,x",
            "data:image/sv&#10g+xml,x",
            "&#x64;&#x61;&#x74;&#x61;&#x3a;&#x69;&#x6d;&#x61;&#x67;&#x65;&#x2f;&#x73;&#x76;&#x67;",
            "data:image&percnt;2fsvg+xml,x",
            "data:image&#37;2fsvg+xml,x",
        ] {
            for place in [
                "<img src=\"@\">",
                "<img srcset='@ 1x'>",
                "<video poster=@>",
                "<p style=\"background: url(@)\">",
            ] {
                let html = place.replace('@', url);
                assert!(!is_static(&html), "{html}");
            }
        }

        // CSS escapes.
        for css in [
            r"url(\64 ata:image/svg+xml,x)",
            r"url(\64\61\74\61\3a\69\6d\61\67\65\2f\73\76\67+xml,x)",
            r"url('dat\a:image/svg+xml,x')",
            r"url('data\:image\/svg+xml,x')",
            r"url('data:image/\000073vg+xml,x')",
            r"url('data:image/\53 VG+xml,x')",
            "url('data:ima\\\nge/svg+xml,x')",
            // Without a plain `url(`.
            r"u\72l('\64 ata:image/svg+xml,x')",
            r"\55 RL('data:image/\73 vg+xml,x')",
            r"image-set('\64 ata:image/svg+xml,x' 1x)",
            r"-webkit-image-set('data\3a image/svg+xml,x' 1x)",
            r"src('\64 ata:image/svg+xml,x')",
        ] {
            for html in [
                format!("<style>p {{ background: {css} }}</style>"),
                format!("<p style=\"background: {css}\">"),
            ] {
                assert!(!is_static(&html), "{html}");
            }
        }
        // In a style attribute one is written in the other.
        for css in [
            "image-set('&#92;64 ata:image/svg+xml,x' 1x)",
            "image-set('&bsol;64 ata:image/svg+xml,x' 1x)",
            "image-set('\\&#54;4 ata:image/svg+xml,x' 1x)",
            "image-set('\\64&#32;ata&colon;image/svg+xml,x' 1x)",
        ] {
            let html = format!("<p style=\"background: {css}\">");
            assert!(!is_static(&html), "{html}");
        }
    }

    /// Deliberate: harmless, but telling them apart is not worth the risk.
    #[test]
    fn harmless_pages_that_wait_too() {
        for html in [
            // In a comment, a style or a value.
            "<!-- <script> -->",
            "<!-- <p onclick=x> -->",
            "<style>/* <link */</style>",
            "<p title='<form'>x</p>",
            "<p>write javascript: in front</p>",
            // Handlers that do nothing, and other names that start with `on`.
            "<p onclick>",
            "<p one=1>",
            // Elements with a longer name.
            "<basefont>",
            "<form-row>",
            // Harmless uses of http-equiv, and the word next to any meta.
            "<meta http-equiv='Content-Type' content='text/html'>",
            "<meta charset=utf-8><p>http-equiv</p>",
            // A page copied out of the canvas brings its policy along.
            &with_policy("<p>x</p>", STATIC_PAGE_CSP),
            // A tag the page ends in, which is none; and many without an end.
            "<p onclick=x",
            // SVG in a comment, a child of a title, CDATA, `<` in a value.
            "<!-- <svg><use/></svg> -->",
            "<svg><title><tspan>x</tspan></title></svg>",
            "<svg><text><![CDATA[x]]></text></svg>",
            "<svg><text a='<'>x</text></svg>",
            // The words in text, and an escape in a page with a URL.
            "<p>a data:image/svg URL</p>",
            "<p>data: image/svg</p>",
            "<style>p { background: url(data:image/png,x) } a::after { content: '\\2022' }</style>",
            "<style>p { background: url&lpar;x) }</style><p>C:\\temp</p>",
            &"<a '".repeat(20_000),
        ] {
            assert!(!is_static(html), "{}", &html[..html.len().min(80)]);
        }
    }

    #[test]
    fn a_static_page_is_at_most_1_mib() {
        let page = format!("<p>{}", "x".repeat(STATIC_BYTES - 3));
        assert!(is_static(&page));
        assert!(!is_static(&format!("{page}x")));
    }

    #[test]
    fn the_policy_goes_as_early_as_it_can() {
        // `|` marks the place.
        for marked in [
            "|",
            "|text",
            "|  <p>x</p>",
            "<!doctype html>|",
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD\" \"x\">|\n<p>x</p>",
            "\n\t <!doctype html>|<title>x</title>",
            "<!-- a > b --> <!doctype html>|<p>",
            "<?xml version='1.0'?><!DOCTYPE html>|<p>",
            "<html>|<p>x",
            "<!doctype html>\n<HTML lang=\"en\"\n class='a>b'>|\n<body>",
            "<!doctype html><html><head>|<title>x</title></head>",
            "<!doctype html><!-- <head> --><html><!-- x -->\n<HeAd\n data-a='>' >|<p>",
            "<head>|<p>",
            "<head/>|<p>",
            "<!--><head>|<p>",
            "<!--->\n<head>|<p>",
            "<!-- a --!><head>|<p>",
            // Other elements with the same beginning.
            "<!doctype html>|<header>x</header>",
            "|<html-x><head>",
            // Too late to be the document's: the script would come first.
            "|<script>x</script><head></head>",
            "<html>|<body><head>",
            "|</p><!doctype html><html><head>",
            // Never closed.
            "|<!-- <head>",
            "|<!doctype html",
            "<html>|<head title='>",
            "<!doctype html>|<html",
            "|\u{e9}<head>",
            "<!doctype html>|<\u{e9}\u{e9}\u{e9}",
        ] {
            let (before, after) = marked.split_once('|').unwrap();
            let html = format!("{before}{after}");
            assert_eq!(
                with_policy(&html, "P"),
                format!(
                    "{before}<meta http-equiv=\"Content-Security-Policy\" content=\"P\">{after}"
                ),
                "{marked}"
            );
        }
    }
}
