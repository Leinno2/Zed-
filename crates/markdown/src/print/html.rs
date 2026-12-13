use super::{PRINT_CSS, attribute, escape};
use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use html5ever::{ParseOpts, parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{NodeData, RcDom};
use std::{fs::File, io::Read as _, path::Path};
use url::Url;

pub(super) fn document(fragment: String, directory: &Path) -> Result<String> {
    let base = Url::from_directory_path(directory)
        .ok()
        .context("Invalid Markdown directory")?;
    // Raw HTML can span multiple Markdown events. Parse the complete fragment
    // before copying inert layout elements and never give Chrome a file: origin.
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(fragment);
    let mut page = String::from(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><style>"#,
    );
    page.push_str(PRINT_CSS);
    page.push_str("</style>");
    let mut body = String::new();
    // RcDom tears down all descendants when the root is dropped, even with
    // outstanding child handles. Keep the document alive through traversal.
    let mut stack = dom
        .document
        .children
        .borrow()
        .iter()
        .rev()
        .map(|child| (child.clone(), false))
        .collect::<Vec<_>>();
    while let Some((node, closing)) = stack.pop() {
        match &node.data {
            NodeData::Document => {}
            NodeData::Text { contents } => escape(&mut body, &contents.borrow()),
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref();
                let attrs = attrs.borrow();
                if tag == "style" {
                    page.push_str("<style");
                    for attr in attrs
                        .iter()
                        .filter(|attr| attr.name.local.as_ref() == "media")
                    {
                        attribute(&mut page, "media", &attr.value);
                    }
                    page.push('>');
                    for child in node.children.borrow().iter() {
                        if let NodeData::Text { contents } = &child.data {
                            page.push_str(&contents.borrow().replace("</", "<\\/"));
                        }
                    }
                    page.push_str("</style>");
                    continue;
                }
                if matches!(
                    tag,
                    "script"
                        | "title"
                        | "template"
                        | "noscript"
                        | "object"
                        | "embed"
                        | "iframe"
                        | "frame"
                        | "foreignObject"
                        | "audio"
                        | "video"
                        | "canvas"
                        | "textarea"
                ) {
                    continue;
                }
                if allowed_element(tag) {
                    if closing {
                        body.push_str("</");
                        body.push_str(tag);
                        body.push('>');
                        continue;
                    }
                    body.push('<');
                    body.push_str(tag);
                    for attr in attrs.iter() {
                        let key = attr.name.local.as_ref();
                        let value = &*attr.value;
                        if attr.name.prefix.is_some() {
                            continue;
                        }
                        match (tag, key) {
                            ("img", "src") => {
                                if let Some(data) = image_data(value, &base) {
                                    attribute(&mut body, "src", &data);
                                }
                            }
                            ("a", "href") => {
                                if value.starts_with('#') {
                                    attribute(&mut body, key, value);
                                } else if let Ok(target) = base.join(value)
                                    && matches!(
                                        target.scheme(),
                                        "http" | "https" | "mailto" | "file"
                                    )
                                {
                                    attribute(&mut body, key, target.as_str());
                                }
                            }
                            (
                                _,
                                "id" | "class" | "style" | "title" | "alt" | "lang" | "dir"
                                | "align" | "valign" | "width" | "height" | "colspan" | "rowspan"
                                | "span" | "scope" | "border" | "cellspacing" | "cellpadding"
                                | "start" | "reversed" | "type" | "value" | "open" | "hidden"
                                | "data-source-start",
                            ) => attribute(&mut body, key, value),
                            (
                                "svg" | "path" | "rect" | "line" | "g" | "circle" | "ellipse"
                                | "polygon" | "polyline",
                                "viewBox"
                                | "d"
                                | "transform"
                                | "fill"
                                | "fill-rule"
                                | "stroke"
                                | "fill-opacity"
                                | "stroke-opacity"
                                | "stroke-width"
                                | "stroke-linecap"
                                | "stroke-linejoin"
                                | "stroke-dasharray"
                                | "opacity"
                                | "x"
                                | "y"
                                | "x1"
                                | "y1"
                                | "x2"
                                | "y2"
                                | "rx"
                                | "ry"
                                | "cx"
                                | "cy"
                                | "r"
                                | "points"
                                | "preserveAspectRatio",
                            ) => attribute(&mut body, key, value),
                            _ => {}
                        }
                    }
                    body.push('>');
                    if !matches!(tag, "img" | "br" | "hr" | "wbr" | "col") {
                        stack.push((node.clone(), true));
                    }
                }
            }
            _ => continue,
        }
        stack.extend(
            node.children
                .borrow()
                .iter()
                .rev()
                .map(|child| (child.clone(), false)),
        );
    }
    page.push_str("</head><body>");
    page.push_str(&body);
    page.push_str("</body></html>");
    Ok(page)
}

fn allowed_element(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "abbr"
            | "address"
            | "article"
            | "aside"
            | "b"
            | "bdi"
            | "bdo"
            | "blockquote"
            | "br"
            | "caption"
            | "center"
            | "cite"
            | "code"
            | "col"
            | "colgroup"
            | "dd"
            | "del"
            | "details"
            | "dfn"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "i"
            | "img"
            | "ins"
            | "kbd"
            | "li"
            | "main"
            | "mark"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "q"
            | "rp"
            | "rt"
            | "ruby"
            | "s"
            | "samp"
            | "section"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "summary"
            | "sup"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "time"
            | "tr"
            | "u"
            | "ul"
            | "var"
            | "wbr"
            | "svg"
            | "path"
            | "rect"
            | "line"
            | "g"
            | "circle"
            | "ellipse"
            | "polygon"
            | "polyline"
    )
}

fn image_data(source: &str, base: &Url) -> Option<String> {
    let source = source.trim();
    if source.starts_with("data:image/") {
        return Some(source.to_owned());
    }
    let target = if Path::new(source).is_absolute() {
        Url::from_file_path(source).ok()?
    } else {
        base.join(source).ok()?
    };
    if target.scheme() != "file" || target.host_str().is_some() {
        return None;
    }
    let path = target.to_file_path().ok()?;
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "png" | "apng" => "image/png",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
    if !path.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?.take(MAX_IMAGE_BYTES + 1);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return None;
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
