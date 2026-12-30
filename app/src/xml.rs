// SPDX-License-Identifier: GPL-3.0-or-later
//! Changes values in a game's XML settings file (Context.ChangeXml... in handlers). Only the values
//! change: the rest of the file, and its text encoding, stay byte for byte as the game wrote them.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change<'a> {
    /// ChangeXmlNodeInnerTextValue: everything inside the element.
    InnerText,
    /// ChangeXmlAttributeValue: this attribute of the element.
    Attribute(&'a str),
    /// ChangeXmlNodeValue: the text or attribute that the path itself ends with.
    Value,
}

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Utf8 { bom: bool },
    Utf16 { big: bool, bom: bool },
    /// Any other one-byte encoding: every byte is kept as it is.
    Bytes,
}

fn decode(b: &[u8]) -> (String, Encoding) {
    let wide = |b: &[u8], big: bool| -> String {
        let units = b.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) });
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
    };
    match b {
        [0xff, 0xfe, rest @ ..] => (wide(rest, false), Encoding::Utf16 { big: false, bom: true }),
        [0xfe, 0xff, rest @ ..] => (wide(rest, true), Encoding::Utf16 { big: true, bom: true }),
        [b'<', 0, ..] => (wide(b, false), Encoding::Utf16 { big: false, bom: false }),
        [0, b'<', ..] => (wide(b, true), Encoding::Utf16 { big: true, bom: false }),
        _ => {
            let (rest, bom) = b.strip_prefix(b"\xef\xbb\xbf").map(|r| (r, true)).unwrap_or((b, false));
            match std::str::from_utf8(rest) {
                Ok(t) => (t.to_string(), Encoding::Utf8 { bom }),
                Err(_) => (b.iter().map(|c| *c as char).collect(), Encoding::Bytes),
            }
        }
    }
}

fn encode(t: &str, e: Encoding) -> Vec<u8> {
    match e {
        Encoding::Utf8 { bom } => [if bom { &b"\xef\xbb\xbf"[..] } else { b"" }, t.as_bytes()].concat(),
        Encoding::Utf16 { big, bom } => bom
            .then_some(0xfeff)
            .into_iter()
            .chain(t.encode_utf16())
            .flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() })
            .collect(),
        Encoding::Bytes => t.chars().map(|c| c as u8).collect(),
    }
}

/// One step of a path: an element name (or *), with conditions, right below the last or anywhere below.
struct Step<'a> {
    anywhere: bool,
    name: &'a str,
    conditions: Vec<Condition<'a>>,
}

enum Condition<'a> {
    Position(usize),
    Attribute(&'a str, Option<&'a str>),
    Child(&'a str, &'a str),
}

#[derive(PartialEq)]
enum End<'a> {
    Element,
    Text,
    Attribute(&'a str),
}

/// The part of XPath that settings files need: /a/b, //b, a//b, *, b[2], b[@x], b[@x='y'], b[c='y'], and
/// text() or @x at the end.
fn parse_path(path: &str) -> Option<(Vec<Step<'_>>, End<'_>)> {
    let name_ok = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || "_-.:".contains(c));
    let quoted = |v: &'_ str| -> Option<(usize, usize)> {
        let q = v.chars().next().filter(|c| *c == '\'' || *c == '"')?;
        (v.len() >= 2 && v.ends_with(q)).then_some((1, v.len() - 1))
    };
    let mut rest = path.trim();
    if !rest.starts_with('/') {
        return None;
    }
    let mut steps = vec![];
    while !rest.is_empty() {
        let anywhere = rest.starts_with("//");
        rest = rest.strip_prefix("//").or_else(|| rest.strip_prefix('/'))?;
        // Up to the next slash that is not inside a condition.
        let mut depth = 0;
        let end = rest
            .char_indices()
            .find(|(_, c)| {
                depth += (*c == '[') as i32 - (*c == ']') as i32;
                *c == '/' && depth == 0
            })
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let (step, next) = rest.split_at(end);
        rest = next;
        if rest.is_empty() && !anywhere && !steps.is_empty() {
            if step == "text()" {
                return Some((steps, End::Text));
            }
            if let Some(a) = step.strip_prefix('@') {
                return name_ok(a).then_some((steps, End::Attribute(a)));
            }
        }
        let (name, mut more) = step.split_at(step.find('[').unwrap_or(step.len()));
        if name != "*" && !name_ok(name) {
            return None;
        }
        let mut conditions = vec![];
        while !more.is_empty() {
            let close = more.find(']')?;
            let c = more.strip_prefix('[')?.get(..close - 1)?.trim();
            more = &more[close + 1..];
            conditions.push(if let Ok(n) = c.parse() {
                Condition::Position(n)
            } else if let Some((l, r)) = c.split_once('=') {
                let (l, r) = (l.trim(), r.trim());
                let (from, to) = quoted(r)?;
                match l.strip_prefix('@') {
                    Some(a) if name_ok(a) => Condition::Attribute(a, Some(&r[from..to])),
                    None if name_ok(l) => Condition::Child(l, &r[from..to]),
                    _ => return None,
                }
            } else {
                Condition::Attribute(c.strip_prefix('@').filter(|a| name_ok(a))?, None)
            });
        }
        steps.push(Step { anywhere, name, conditions });
    }
    Some((steps, End::Element))
}

type Node<'a, 'b> = roxmltree::Node<'a, 'b>;

/// A name without its namespace prefix.
fn local(n: &str) -> &str {
    n.rsplit(':').next().unwrap_or(n)
}

fn select<'a, 'b>(root: Node<'a, 'b>, steps: &[Step]) -> Vec<Node<'a, 'b>> {
    let mut now = vec![root];
    for s in steps {
        let mut next: Vec<Node> = vec![];
        for n in &now {
            // "//b[2]" is the second b of each parent, so positions count per parent.
            let parents: Vec<Node> = if s.anywhere { n.descendants().filter(|d| d.is_element() || d.is_root()).collect() } else { vec![*n] };
            for p in parents {
                let mut hits: Vec<Node> =
                    p.children().filter(|c| c.is_element() && (s.name == "*" || c.tag_name().name() == local(s.name))).collect();
                for c in &s.conditions {
                    hits = hits
                        .into_iter()
                        .enumerate()
                        .filter(|(i, h)| match c {
                            Condition::Position(n) => i + 1 == *n,
                            Condition::Attribute(a, v) => h.attribute(*a).is_some_and(|x| v.is_none_or(|v| v == x)),
                            Condition::Child(name, v) => h.children().any(|k| k.has_tag_name(*name) && k.text().unwrap_or("") == *v),
                        })
                        .map(|(_, h)| h)
                        .collect();
                }
                next.extend(hits.into_iter().filter(|h| !next.contains(h)).collect::<Vec<_>>());
            }
        }
        now = next;
    }
    now
}

fn escape(v: &str, e: Encoding) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if e == Encoding::Bytes && !c.is_ascii() => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// The file with the value set wherever the path leads, and how many places that were.
pub fn change(data: &[u8], path: &str, what: Change, value: &str) -> Result<(Vec<u8>, usize), String> {
    let (text, enc) = decode(data);
    let (steps, end) = parse_path(path).ok_or_else(|| format!("the path {path} is not supported"))?;
    if (what == Change::Value) == (end == End::Element) {
        return Err(format!("the path {path} does not fit this function"));
    }
    let doc = roxmltree::Document::parse(&text).map_err(|e| format!("not readable as XML ({e})"))?;
    let v = escape(value, enc);
    let mut edits: Vec<(Range<usize>, String)> = vec![];
    for n in select(doc.root(), &steps) {
        let attribute = match (&end, what) {
            (End::Attribute(a), _) => Some(*a),
            (_, Change::Attribute(a)) => Some(a),
            _ => None,
        };
        if let Some(a) = attribute {
            edits.extend(n.attributes().find(|x| x.name() == local(a)).map(|x| (x.range_value(), v.clone())));
        } else if end == End::Text {
            edits.extend(n.children().filter(|c| c.is_text()).map(|c| (c.range(), v.clone())));
        } else if let (Some(a), Some(b)) = (n.first_child(), n.last_child()) {
            edits.push((a.range().start..b.range().end, v.clone()));
        } else {
            let r = n.range();
            let tag = &text[r.clone()];
            if let Some(open) = tag.strip_suffix("/>") {
                let name = tag[1..].split(|c: char| c.is_whitespace() || c == '/' || c == '>').next().unwrap_or("");
                edits.push((r.start + open.trim_end().len()..r.end, format!(">{v}</{name}>")));
            } else if let Some(at) = tag.rfind("</") {
                edits.push((r.start + at..r.start + at, v.clone()));
            }
        }
    }
    // From the end, so earlier places keep their position; an element inside a changed one is gone.
    edits.sort_by_key(|(r, _)| (r.start, std::cmp::Reverse(r.end)));
    let mut upto = 0;
    edits.retain(|(r, _)| {
        let keep = r.start >= upto;
        upto = upto.max(r.end);
        keep
    });
    let n = edits.len();
    let mut out = text.clone();
    for (r, v) in edits.into_iter().rev() {
        out.replace_range(r, &v);
    }
    Ok((encode(&out, enc), n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner(xml: &str, path: &str, v: &str) -> (String, usize) {
        let (b, n) = change(xml.as_bytes(), path, Change::InnerText, v).unwrap();
        (String::from_utf8(b).unwrap(), n)
    }

    #[test]
    fn only_the_value_changes() {
        let x = "<?xml version=\"1.0\"?>\r\n<!-- mine -->\r\n<config >\r\n\t<ScreenMode>FULL</ScreenMode>\r\n\t<A  b='1'/><E></E>\r\n</config>\r\n";
        assert_eq!(inner(x, "//ScreenMode", "WINDOW"), (x.replace("FULL", "WINDOW"), 1));
        assert_eq!(inner(x, "/config/ScreenMode", "a<b&c"), (x.replace("FULL", "a&lt;b&amp;c"), 1));
        assert_eq!(inner(x, "//A", "x"), (x.replace("<A  b='1'/>", "<A  b='1'>x</A>"), 1));
        assert_eq!(inner(x, "//E", "x"), (x.replace("<E></E>", "<E>x</E>"), 1));
        assert_eq!(inner(x, "//Missing", "x"), (x.to_string(), 0));
        assert_eq!(inner(x, "/ScreenMode", "x"), (x.to_string(), 0));
    }

    #[test]
    fn encodings_stay() {
        let x = "<?xml version=\"1.0\" encoding=\"utf-16\"?>\r\n<config><W>1920</W><N>é</N></config>";
        let y = x.replace("1920", "960");
        let le = |t: &str, bom: bool| encode(t, Encoding::Utf16 { big: false, bom });
        let be = |t: &str| encode(t, Encoding::Utf16 { big: true, bom: true });
        let go = |b: &[u8]| change(b, "//W", Change::InnerText, "960").unwrap().0;
        assert_eq!(&le(x, true)[..4], b"\xff\xfe<\0");
        assert_eq!(go(&le(x, true)), le(&y, true));
        assert_eq!(go(&le(x, false)), le(&y, false));
        assert_eq!(go(&be(x)), be(&y));
        assert_eq!(go(format!("\u{feff}{x}").as_bytes()), format!("\u{feff}{y}").as_bytes());
        assert_eq!(go(b"<c><W>1</W><N>\xe9</N></c>"), b"<c><W>960</W><N>\xe9</N></c>");
    }

    #[test]
    fn attributes_and_paths() {
        let x = r#"<r><d3d_device resolution="1920 1080" windowed='false'/><s id="a"><k>gfx</k><v>1</v></s><s id="b"><v>2</v><v>3</v></s></r>"#;
        let at = |p: &str, w: Change, v: &str| change(x.as_bytes(), p, w, v).map(|(b, n)| (String::from_utf8(b).unwrap(), n));
        assert_eq!(at("//d3d_device", Change::Attribute("resolution"), "960 1080"), Ok((x.replace("1920 1080", "960 1080"), 1)));
        assert_eq!(at("//d3d_device", Change::Attribute("windowed"), "true"), Ok((x.replace("false", "true"), 1)));
        assert_eq!(at("//d3d_device", Change::Attribute("nope"), "true"), Ok((x.to_string(), 0)));
        assert_eq!(at("//d3d_device/@windowed", Change::Value, "true"), Ok((x.replace("false", "true"), 1)));
        assert_eq!(at("//s[@id='b']/v[2]", Change::InnerText, "9"), Ok((x.replace(">3<", ">9<"), 1)));
        assert_eq!(at("/r/s[k='gfx']/v/text()", Change::Value, "9"), Ok((x.replace(">1<", ">9<"), 1)));
        assert_eq!(at("//v", Change::InnerText, "9").unwrap().1, 3);
        assert_eq!(at("/r/*", Change::InnerText, "").unwrap().1, 3);
        assert!(at("//v", Change::Value, "9").is_err());
        assert!(at("//v[last()]", Change::InnerText, "9").is_err());
        assert!(at("count(//v)", Change::InnerText, "9").is_err());
        assert!(change(b"<a><b></a>", "//b", Change::InnerText, "9").is_err());
    }
}
