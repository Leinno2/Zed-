use crate::parser::PARSE_OPTIONS;
use collections::HashMap;
use linkify::{LinkFinder, LinkKind};
use pulldown_cmark::{CowStr, Event, LinkType, Parser, Tag, TagEnd};
use std::{borrow::Cow, iter, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathDelimiter {
    Dollar,
    DoubleDollar,
    Parenthesis,
    Bracket,
    Fence,
}

impl MathDelimiter {
    pub fn is_display(self) -> bool {
        matches!(self, Self::DoubleDollar | Self::Bracket | Self::Fence)
    }

    pub(super) fn opening(text: &str) -> Option<(Self, usize)> {
        match text.as_bytes() {
            [b'$', b'$', ..] => Some((Self::DoubleDollar, 2)),
            [b'$', ..] => Some((Self::Dollar, 1)),
            [b'\\', b'(', ..] => Some((Self::Parenthesis, 2)),
            [b'\\', b'[', ..] => Some((Self::Bracket, 2)),
            _ => None,
        }
    }
}

pub(super) struct MathSource<'source> {
    original: &'source str,
    pub text: Cow<'source, str>,
    formulas: Vec<Range<usize>>,
    fences: HashMap<usize, Range<usize>>,
}

impl<'source> MathSource<'source> {
    pub fn new(original: &'source str, enabled: bool) -> Self {
        let mut formulas = Vec::new();
        let mut fences = HashMap::default();
        if enabled
            && (has_opener(original)
                || (original.contains("math")
                    && (original.contains("```") || original.contains("~~~"))))
        {
            let mut start = 0;
            for protected in protected_ranges(original, &mut fences) {
                if start < protected.start {
                    scan(original, start..protected.start, &mut formulas);
                }
                start = start.max(protected.end);
            }
            scan(original, start..original.len(), &mut formulas);
        }

        // TeX can contain table separators, emphasis, escapes and even lines that
        // look like a new list. Keep every surrounding Markdown byte offset intact.
        let text = if formulas.is_empty() {
            Cow::Borrowed(original)
        } else {
            let mut masked = String::with_capacity(original.len());
            let mut start = 0;
            for formula in &formulas {
                masked.push_str(&original[start..formula.start]);
                masked.extend(iter::repeat_n('x', formula.len()));
                start = formula.end;
            }
            masked.push_str(&original[start..]);
            Cow::Owned(masked)
        };
        Self {
            original,
            text,
            formulas,
            fences,
        }
    }

    pub fn fence_content(&self, start: usize, body_start: usize) -> Option<Range<usize>> {
        let range = self.fences.get(&start.checked_sub(body_start)?)?;
        Some(range.start + body_start..range.end + body_start)
    }

    pub fn events<'a>(
        &'a self,
        parser: Parser<'a>,
    ) -> impl Iterator<Item = (Event<'a>, Range<usize>)> {
        let mut parser = parser.into_offset_iter().peekable();
        let mut formulas = self.formulas.iter().peekable();
        iter::from_fn(move || {
            if formulas.peek().is_none() {
                return parser.next();
            }
            let (Event::Text(text), range) = parser.peek_mut()? else {
                return parser.next();
            };
            while formulas
                .next_if(|formula| formula.start < range.start)
                .is_some()
            {}
            let Some(&formula) = formulas.peek().filter(|formula| formula.end <= range.end) else {
                return parser.next();
            };
            let (event, part) = if range.start < formula.start {
                let prefix = range.start..formula.start;
                (
                    Event::Text(CowStr::Borrowed(&self.original[prefix.clone()])),
                    prefix,
                )
            } else {
                formulas.next()?;
                let source = &self.original[formula.clone()];
                let (delimiter, width) = MathDelimiter::opening(source)?;
                let content = CowStr::Borrowed(&source[width..source.len() - width]);
                let event = if delimiter.is_display() {
                    Event::DisplayMath(content)
                } else {
                    Event::InlineMath(content)
                };
                (event, formula.clone())
            };
            if part.end < range.end {
                range.start = part.end;
                *text = CowStr::Borrowed(&self.original[range.clone()]);
            } else {
                parser.next()?;
            }
            Some((event, part))
        })
    }
}

fn has_opener(text: &str) -> bool {
    text.contains('$') || text.contains(r"\(") || text.contains(r"\[")
}

pub(super) fn normalized_quote_text(text: &str, quote_depth: usize) -> Option<Box<str>> {
    if quote_depth == 0 || !text.contains('\n') || !text.contains('>') {
        return None;
    }
    let mut lines = text.split_inclusive('\n');
    let mut normalized = String::with_capacity(text.len());
    normalized.push_str(lines.next()?);
    for mut line in lines {
        // Only remove the enclosing quote levels. Another '>' can be a TeX operator.
        for _ in 0..quote_depth {
            let Some(rest) = line.trim_start_matches([' ', '\t']).strip_prefix('>') else {
                break;
            };
            line = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
        }
        normalized.push_str(line);
    }
    (normalized.len() != text.len()).then(|| normalized.into_boxed_str())
}

fn protected_ranges(source: &str, fences: &mut HashMap<usize, Range<usize>>) -> Vec<Range<usize>> {
    let parser = Parser::new_ext(source, PARSE_OPTIONS);
    let mut ranges = parser
        .reference_definitions()
        .iter()
        .map(|(_, definition)| definition.span.clone())
        .collect::<Vec<_>>();
    let mut label_end = None;
    let mut code_start = None;
    let mut math_fence: Option<Range<usize>> = None;
    for (event, range) in parser.into_offset_iter() {
        if let Event::End(TagEnd::Link) = event {
            if let Some(end) = label_end.take() {
                ranges.push(end..range.end);
            }
            continue;
        }
        if let Some(end) = &mut label_end {
            *end = range.end.max(*end);
        }
        match event {
            Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(info)))
                if info.trim() == "math" =>
            {
                if let Some(newline) = source[range.clone()].find('\n') {
                    let start = range.start + newline + 1;
                    math_fence = Some(start..start);
                }
                ranges.push(range);
            }
            Event::Text(_) if let Some(content) = &mut math_fence => {
                content.end = range.end;
            }
            Event::End(TagEnd::CodeBlock) => {
                // Pulldown reports an End even for an unclosed block. Only a real
                // closing fence is excluded from the last text event, including in lists.
                if let Some(content) = math_fence.take()
                    && source[content.end..range.end]
                        .trim_start_matches([' ', '\t', '>'])
                        .starts_with(['`', '~'])
                {
                    fences.insert(range.start, content);
                }
            }
            Event::Start(Tag::FootnoteDefinition(_)) => {
                if let Some(end) = source[range.clone()].find("]:") {
                    ranges.push(range.start..range.start + end + 2);
                }
            }
            Event::Start(Tag::Heading {
                id, classes, attrs, ..
            }) if id.is_some() || !classes.is_empty() || !attrs.is_empty() => {
                if let Some(start) = source[range.clone()].rfind('{') {
                    ranges.push(range.start + start..range.end);
                }
            }
            // A TeX expression such as $f[x](t)$ can itself look like a link.
            Event::Start(Tag::Link { .. }) if !has_opener(&source[range.clone()]) => {}
            Event::Start(Tag::Link {
                link_type: LinkType::Inline | LinkType::Reference,
                ..
            }) => {
                label_end = Some(range.start + 1);
                ranges.push(range.start..range.start + 1);
            }
            Event::Start(
                Tag::CodeBlock(_)
                | Tag::MetadataBlock(_)
                | Tag::HtmlBlock
                | Tag::Image { .. }
                | Tag::Link { .. },
            )
            | Event::Code(_)
            | Event::FootnoteReference(_) => ranges.push(range),
            Event::InlineHtml(html)
                if html
                    .trim_end_matches('>')
                    .split_ascii_whitespace()
                    .next()
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("<code")) =>
            {
                code_start = Some(range.start);
            }
            Event::InlineHtml(html) if html.eq_ignore_ascii_case("</code>") => {
                if let Some(start) = code_start.take() {
                    ranges.push(start..range.end);
                }
            }
            Event::InlineHtml(html) if has_opener(&html) => ranges.push(range),
            _ => {}
        }
    }
    if source.contains("://") {
        let mut finder = LinkFinder::new();
        finder.kinds(&[LinkKind::Url]);
        ranges.extend(
            finder
                .links(source)
                .filter(|link| has_opener(link.as_str()))
                .map(|link| link.start()..link.end()),
        );
    }
    ranges.sort_unstable_by_key(|range| range.start);
    ranges
}

fn scan(source: &str, range: Range<usize>, formulas: &mut Vec<Range<usize>>) {
    let mut groups = None;
    let mut cursor = range.start;
    while let Some(offset) = source[cursor..range.end].find(['$', '\\']) {
        let start = cursor + offset;
        let candidate = &source[start..range.end];
        let Some((delimiter, width)) = MathDelimiter::opening(candidate) else {
            cursor = start
                + if candidate.starts_with(r"\\") || candidate.starts_with(r"\$") {
                    2
                } else {
                    1
                };
            continue;
        };
        cursor = start + width;
        let body = &candidate[width..];
        if delimiter == MathDelimiter::Dollar && body.starts_with(char::is_whitespace) {
            continue;
        }
        let groups = groups.get_or_insert_with(|| group_exits(source, range.clone()));
        let Some(length) = find_closing(body, delimiter, cursor, groups) else {
            continue;
        };
        let end = cursor + length + width;
        let content = &body[..length];
        if delimiter == MathDelimiter::Dollar {
            if content.ends_with(char::is_whitespace) {
                continue;
            }
            // Don't reuse the second dollar in "$5–$10" as the start of
            // a formula that would swallow the next real opener.
            if source.as_bytes().get(end).is_some_and(u8::is_ascii_digit) {
                cursor = end;
                continue;
            }
        }
        cursor = end;
        formulas.push(start..end);
    }
}

// Jump past balanced arguments such as \text{if $x$}, but let an unmatched
// brace reach the renderer for diagnostics. Scanning backwards avoids revisiting
// every nested argument when trying successive unclosed delimiters.
fn group_exits(source: &str, range: Range<usize>) -> HashMap<usize, usize> {
    let mut groups = HashMap::default();
    let mut closing = Vec::new();
    let mut next = range.end;
    for (offset, token) in source[range.clone()].rmatch_indices(['{', '}', '$', '\\', '\n']) {
        let position = range.start + offset;
        match token {
            "{" | "}" => {
                let escapes = source[..position]
                    .bytes()
                    .rev()
                    .take_while(|byte| *byte == b'\\')
                    .count();
                if escapes % 2 == 1 {
                    continue;
                }
                if token == "}" {
                    closing.push(next);
                } else if let Some(exit) = closing.pop() {
                    groups.insert(position, exit);
                    next = exit;
                }
            }
            "\n" if starts_blank_line(&source[position + 1..range.end]) => {
                closing.clear();
                next = position;
            }
            "\\" | "$" => next = position,
            _ => {}
        }
    }
    groups
}

fn starts_blank_line(line: &str) -> bool {
    line.trim_start_matches([' ', '\t', '\r']).starts_with('\n')
}

fn find_closing(
    body: &str,
    delimiter: MathDelimiter,
    start: usize,
    groups: &HashMap<usize, usize>,
) -> Option<usize> {
    let mut cursor = 0;
    while let Some((index, token)) = body[cursor..].match_indices(['{', '\\', '$', '\n']).next() {
        let offset = cursor + index;
        let rest = &body[offset..];
        cursor = offset + 1;
        match token {
            "{" if let Some(next) = groups.get(&(start + offset)) => {
                cursor = *next - start;
            }
            "\\" => {
                if rest[1..].starts_with(['\\', '$']) {
                    cursor += 1;
                } else if (delimiter == MathDelimiter::Parenthesis && rest.starts_with(r"\)"))
                    || (delimiter == MathDelimiter::Bracket && rest.starts_with(r"\]"))
                {
                    return Some(offset);
                } else if rest.starts_with(r"\(") || rest.starts_with(r"\[") {
                    return None;
                }
            }
            "$" if delimiter == MathDelimiter::Dollar => return Some(offset),
            "$" if delimiter == MathDelimiter::DoubleDollar && rest.starts_with("$$") => {
                let before = body[..offset].trim_end_matches([' ', '\t']);
                if before.trim().is_empty()
                    || (before.ends_with('\n')
                        && !rest[2..].starts_with('$')
                        && !rest[2..].starts_with(char::is_whitespace)
                        && rest[2..]
                            .lines()
                            .next()
                            .is_some_and(|line| line.contains("$$")))
                {
                    return None;
                }
                return Some(offset);
            }
            "\n" if starts_blank_line(&rest[1..]) => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::MathDelimiter::{self, *};
    use crate::{
        MarkdownOptions,
        parser::{MarkdownEvent, MarkdownTag, ParsedMarkdownData, parse_markdown},
    };

    fn parse(source: &str) -> ParsedMarkdownData {
        parse_markdown(
            source,
            MarkdownOptions {
                render_math: true,
                parse_html: true,
                parse_heading_slugs: true,
                render_metadata_blocks: true,
                ..Default::default()
            },
        )
    }

    fn formulas(source: &str) -> Vec<(&str, MathDelimiter, &str)> {
        parse(source)
            .events
            .into_iter()
            .filter_map(|(range, event)| {
                let MarkdownEvent::Math {
                    content_range,
                    delimiter,
                    ..
                } = event
                else {
                    return None;
                };
                Some((&source[range], delimiter, &source[content_range]))
            })
            .collect()
    }

    fn normalized_texts(source: &str) -> Vec<Option<Box<str>>> {
        parse(source)
            .events
            .into_iter()
            .filter_map(|(_, event)| match event {
                MarkdownEvent::Math {
                    normalized_text, ..
                } => Some(normalized_text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn source_ranges_preserve_all_five_forms() {
        let source = "---\r\ntitle: $raw$\r\n---\r\n已知 $a^2$，\\(b^2\\)\\[c^2\\]\r\n$$\r\nd^2\r\n$$\r\n~~~math\r\ne^2\r\n~~~";
        assert_eq!(
            formulas(source),
            [
                ("$a^2$", Dollar, "a^2"),
                (r"\(b^2\)", Parenthesis, "b^2"),
                (r"\[c^2\]", Bracket, "c^2"),
                ("$$\r\nd^2\r\n$$", DoubleDollar, "\r\nd^2\r\n"),
                ("~~~math\r\ne^2\r\n~~~", Fence, "e^2\r\n"),
            ]
        );
        assert!(
            parse_markdown(source, MarkdownOptions::default())
                .events
                .iter()
                .all(|(_, event)| !matches!(event, MarkdownEvent::Math { .. }))
        );
    }

    #[test]
    fn pandoc_dollar_boundaries() {
        for literal in [
            r"约 $5到$10",
            r"$20,000 and $30,000",
            r"$x$2",
            r"\$5",
            r"$ x$",
            r"$x $",
            "$\tx$",
            "$x\u{3000}$",
            r"\\(x\\)",
            r"\\[x\\]",
            r"\$x\$",
        ] {
            assert!(formulas(literal).is_empty(), "{literal}");
        }
        assert_eq!(
            formulas(r"$5到$10，$1 / N$；$x$2，$2 \times 2$，\(x\)2；price $5 then $2x$"),
            [
                ("$1 / N$", Dollar, "1 / N"),
                (r"$2 \times 2$", Dollar, r"2 \times 2"),
                (r"\(x\)", Parenthesis, "x"),
                ("$2x$", Dollar, "2x"),
            ]
        );
    }

    #[test]
    fn adjacent_formulas_and_escaped_delimiters() {
        assert_eq!(
            formulas(r"\\$a\$$$b$\(c\)$$d$$$$e$$"),
            [
                (r"$a\$$", Dollar, r"a\$"),
                ("$b$", Dollar, "b"),
                (r"\(c\)", Parenthesis, "c"),
                ("$$d$$", DoubleDollar, "d"),
                ("$$e$$", DoubleDollar, "e"),
            ]
        );
    }

    #[test]
    fn delimiters_in_balanced_arguments_do_not_close_the_outer_formula() {
        assert_eq!(
            formulas(r"$\text{if $x$}$ and $a_{b$ then $c$"),
            [
                (r"$\text{if $x$}$", Dollar, r"\text{if $x$}"),
                ("$a_{b$", Dollar, "a_{b"),
                ("$c$", Dollar, "c"),
            ]
        );
    }

    #[test]
    fn list_and_table_preserve_tex_instead_of_parsing_markdown_inside_it() {
        let matrix = "\\[\n \\begin{array}{c}a_1 \\\\[1pt] b^2\\end{array}\n\\]";
        let source = format!(
            "- **已知 $a$ 和 $a$**\n    {matrix}\n\n| A | B |\n|---|---|\n| $|x|$ | $f[x](t)$ |"
        );
        assert_eq!(
            formulas(&source),
            [
                ("$a$", Dollar, "a"),
                ("$a$", Dollar, "a"),
                (
                    matrix,
                    Bracket,
                    "\n \\begin{array}{c}a_1 \\\\[1pt] b^2\\end{array}\n"
                ),
                ("$|x|$", Dollar, "|x|"),
                ("$f[x](t)$", Dollar, "f[x](t)"),
            ]
        );
        let events = parse(&source).events;
        assert!(
            events
                .iter()
                .any(|(_, event)| matches!(event, MarkdownEvent::Start(MarkdownTag::Strong)))
        );
        assert!(
            events
                .iter()
                .any(|(_, event)| matches!(event, MarkdownEvent::Start(MarkdownTag::Table(_))))
        );
        let positions = events
            .iter()
            .filter_map(|(range, event)| {
                (matches!(event, MarkdownEvent::Math { .. })
                    && source.get(range.clone()) == Some("$a$"))
                .then_some(range.start)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            positions,
            source
                .match_indices("$a$")
                .map(|(start, _)| start)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn malformed_tex_is_a_formula_but_unclosed_delimiters_do_not_capture_later_formulas() {
        assert_eq!(
            formulas(r"$a$ $$\frac{1}{b$$ $\unknown{c}$ $d$"),
            [
                ("$a$", Dollar, "a"),
                (r"$$\frac{1}{b$$", DoubleDollar, r"\frac{1}{b"),
                (r"$\unknown{c}$", Dollar, r"\unknown{c}"),
                ("$d$", Dollar, "d"),
            ]
        );
        for prefix in ["$bad ", "\\(bad ", "\\[bad ", "$$bad\n\n", "$$bad\n"] {
            assert_eq!(
                formulas(&format!("{prefix}$$x$$")),
                [("$$x$$", DoubleDollar, "x")]
            );
        }
        assert!(formulas("$$a\n \t\nb$$").is_empty());
    }

    #[test]
    fn preserve_code_metadata_and_link_targets() {
        let source = "+++\ntitle = '$a$'\n+++\n\n~~~rust\n$b$\n~~~\n\n    $c$\n\n<code>$d$</code> [link $e$](https://example.org/$f$) ![$g$](img)\n\nhttps://example.org/$h$ <span title='$i$'>$j$</span>\n\n[name]: https://example.org/$k$\n\n~~~math\n$l$";
        assert_eq!(
            formulas(source),
            [("$e$", Dollar, "e"), ("$j$", Dollar, "j")]
        );
        let parsed = parse(source);
        assert!(parsed.language_names.contains("rust"));
        assert!(parsed.language_names.contains("math"));
        assert!(parsed.events.iter().any(|(_, event)| matches!(
            event,
            MarkdownEvent::Start(MarkdownTag::Link { dest_url, .. })
                if dest_url.as_ref() == "https://example.org/$f$"
        )));
    }

    #[test]
    fn markdown_identifiers_are_not_math() {
        let source =
            "# $a$ {#note-$b$}\n\nSee [^$c$]. <code class=\"raw\">$d$</code>\n\n[^$c$]: $e$";
        assert_eq!(
            formulas(source),
            [("$a$", Dollar, "a"), ("$e$", Dollar, "e")]
        );
        let parsed = parse(source);
        assert!(parsed.footnote_definitions.contains_key("$c$"));
        assert!(parsed.events.iter().any(|(_, event)| matches!(
            event,
            MarkdownEvent::Start(MarkdownTag::Heading { id: Some(id), .. })
                if id.as_ref() == "note-$b$"
        )));
    }

    #[test]
    fn math_fence_is_a_single_root_block() {
        let source = "~~~~math\nx^2\n~~~~\n\n正文";
        let parsed = parse(source);
        assert!(parsed.language_names.is_empty());
        assert_eq!(parsed.root_block_starts, [0, source.len() - "正文".len()]);
        assert!(matches!(
            &parsed.events[..],
            [
                (_, MarkdownEvent::RootStart),
                (
                    _,
                    MarkdownEvent::Math {
                        delimiter: Fence,
                        ..
                    }
                ),
                (_, MarkdownEvent::RootEnd(0)),
                (_, MarkdownEvent::RootStart),
                ..
            ]
        ));
    }

    #[test]
    fn nested_fences_and_inline_code() {
        let source =
            "`$x$` ``\\(x\\)``\n\n- item\n    ```math\n    y^2\n    ```\n\n```mermaid\n$raw$\n```";
        assert_eq!(
            formulas(source),
            [("```math\n    y^2\n    ```", Fence, "    y^2\n")]
        );
        assert_eq!(normalized_texts(source), [Some("y^2\n".into())]);
        assert!(parse(source).language_names.contains("mermaid"));
        assert!(formulas("- item\n    ~~~math\n    y\n       ~~~").is_empty());
    }

    #[test]
    fn quoted_math_fences_keep_source_and_strip_container_prefixes_for_layout() {
        let source = "> - ```math\r\n>   x > y\r\n>   ```\r\n\r\n~~~math\r\nz\r\n~~~";
        assert_eq!(
            formulas(source),
            [
                ("```math\r\n>   x > y\r\n>   ```", Fence, ">   x > y\r\n"),
                ("~~~math\r\nz\r\n~~~", Fence, "z\r\n"),
            ]
        );
        assert_eq!(normalized_texts(source), [Some("x > y\n".into()), None]);
        assert_eq!(
            normalized_texts("- > ~~~math\n  > a \\\\\n  > b\n  > ~~~"),
            [Some("a \\\\\nb\n".into())]
        );
        assert!(formulas("> ~~~math\n> x").is_empty());
        assert!(formulas("> ~~~math\n> x\n>     ~~~").is_empty());
    }

    #[test]
    fn quote_prefixes_do_not_consume_inequalities() {
        let source = "> $$\r\n> x > 0\r\n> > y\r\n> $$\r\n\r\n> > \\[\n> > > z\n> > \\]\n\n$$\n> x\n$$\n\n> $a>b$";
        assert_eq!(
            normalized_texts(source),
            [
                Some("\r\nx > 0\r\n> y\r\n".into()),
                Some("\n> z\n".into()),
                None,
                None
            ]
        );
        assert_eq!(
            formulas(source),
            [
                (
                    "$$\r\n> x > 0\r\n> > y\r\n> $$",
                    DoubleDollar,
                    "\r\n> x > 0\r\n> > y\r\n> "
                ),
                ("\\[\n> > > z\n> > \\]", Bracket, "\n> > > z\n> > "),
                ("$$\n> x\n$$", DoubleDollar, "\n> x\n"),
                ("$a>b$", Dollar, "a>b"),
            ]
        );
    }
}
