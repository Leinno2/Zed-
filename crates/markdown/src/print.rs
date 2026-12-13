mod html;

use crate::{
    MarkdownOptions,
    math_renderer::print_math,
    parser::{CodeBlockKind, MarkdownEvent, MarkdownTag, MarkdownTagEnd, parse_markdown},
};
use anyhow::{Context as _, Result};
use collections::{BTreeMap, HashMap};
use language::{Language, LanguageRegistry};
use pulldown_cmark::Alignment;
use std::{fmt::Write as _, ops::Range, path::Path, sync::Arc};
use theme::SyntaxTheme;

const PRINT_CSS: &str = include_str!("print.css");

pub async fn render(
    source: &str,
    directory: &Path,
    registry: Option<&Arc<LanguageRegistry>>,
) -> Result<String> {
    // Keep raw HTML events, including inline closing tags. The preview normally
    // consumes them while building its smaller set of supported GPUI elements.
    let parsed = parse_markdown(
        source,
        MarkdownOptions {
            render_math: true,
            parse_heading_slugs: true,
            render_metadata_blocks: true,
            parse_html: false,
            ..Default::default()
        },
    );
    let mut languages = HashMap::default();
    if let Some(registry) = registry {
        for name in parsed.language_names {
            let mut language = registry.language_for_name_or_extension(&name).await;
            if language.is_err()
                && let Some((first, _)) = name.split_once(char::is_whitespace)
            {
                language = registry.language_for_name_or_extension(first).await;
            }
            if let Ok(language) = language {
                languages.insert(name.to_string(), language);
            }
        }
        for path in parsed.language_paths {
            if let Ok(language) = registry
                .load_language_for_file_path(Path::new(path.as_ref()))
                .await
            {
                languages.insert(path.to_string(), language);
            }
        }
    }
    let slugs = parsed
        .heading_slugs
        .into_iter()
        .map(|(slug, offset)| (offset, slug))
        .collect::<BTreeMap<_, _>>();
    let mut body = String::new();
    let mut formulas = HashMap::<_, _>::default();
    let mut table = Table::default();
    let mut events = parsed.events.into_iter();
    while let Some((range, event)) = events.next() {
        let literal = source
            .get(range.clone())
            .context("Invalid Markdown range")?;
        match event {
            MarkdownEvent::Start(tag) => match tag {
                MarkdownTag::Paragraph => body.push_str("<p>"),
                MarkdownTag::Heading {
                    level,
                    id,
                    classes,
                    attrs,
                } => {
                    write!(body, "<{level}")?;
                    if let Some(id) = id
                        .as_ref()
                        .or_else(|| slugs.range(range).next().map(|(_, slug)| slug))
                    {
                        attribute(&mut body, "id", id);
                    }
                    if !classes.is_empty() {
                        attribute(
                            &mut body,
                            "class",
                            &classes
                                .iter()
                                .map(|name| name.as_ref())
                                .collect::<Vec<&str>>()
                                .join(" "),
                        );
                    }
                    for (name, value) in attrs {
                        if matches!(name.as_ref(), "style" | "title" | "lang" | "dir")
                            && let Some(value) = value
                        {
                            attribute(&mut body, &name, &value);
                        }
                    }
                    body.push('>');
                }
                MarkdownTag::BlockQuote(_) => body.push_str("<blockquote>"),
                MarkdownTag::CodeBlock { kind, .. } => {
                    let name = match &kind {
                        CodeBlockKind::FencedLang(name) => Some(name.as_ref()),
                        CodeBlockKind::FencedSrc(path) => Some(path.path.as_ref()),
                        _ => None,
                    };
                    let code = collect_text(source, &mut events, MarkdownTagEnd::CodeBlock)?;
                    render_code(
                        &mut body,
                        &code,
                        name,
                        name.and_then(|name| languages.get(name)),
                    )?;
                }
                MarkdownTag::List(Some(number)) => write!(body, r#"<ol start="{number}">"#)?,
                MarkdownTag::List(None) => body.push_str("<ul>"),
                MarkdownTag::Item => body.push_str("<li>"),
                MarkdownTag::FootnoteDefinition(label) => {
                    body.push_str("<aside");
                    attribute(&mut body, "id", &format!("fn-{label}"));
                    body.push_str("><sup>");
                    escape(&mut body, &label);
                    body.push_str("</sup> ");
                }
                MarkdownTag::Table(alignments) => {
                    table = Table {
                        alignments,
                        ..Default::default()
                    };
                    body.push_str("<table>");
                }
                MarkdownTag::TableHead => {
                    table.heading = true;
                    body.push_str("<thead><tr>");
                }
                MarkdownTag::TableRow => {
                    table.column = 0;
                    body.push_str("<tr>");
                }
                MarkdownTag::TableCell => {
                    body.push_str(if table.heading { "<th" } else { "<td" });
                    match table.alignments.get(table.column) {
                        Some(Alignment::Left) => body.push_str(r#" align="left""#),
                        Some(Alignment::Center) => body.push_str(r#" align="center""#),
                        Some(Alignment::Right) => body.push_str(r#" align="right""#),
                        _ => {}
                    }
                    body.push('>');
                    table.column += 1;
                }
                MarkdownTag::Emphasis => body.push_str("<em>"),
                MarkdownTag::Strong => body.push_str("<strong>"),
                MarkdownTag::Strikethrough => body.push_str("<del>"),
                MarkdownTag::Superscript => body.push_str("<sup>"),
                MarkdownTag::Subscript => body.push_str("<sub>"),
                MarkdownTag::Link {
                    dest_url,
                    title,
                    link_type,
                    ..
                } => {
                    body.push_str("<a");
                    if link_type == pulldown_cmark::LinkType::Email {
                        attribute(&mut body, "href", &format!("mailto:{dest_url}"));
                    } else {
                        attribute(&mut body, "href", &dest_url);
                    }
                    attribute(&mut body, "title", &title);
                    body.push('>');
                }
                MarkdownTag::Image {
                    dest_url, title, ..
                } => {
                    let alt = collect_text(source, &mut events, MarkdownTagEnd::Image)?;
                    body.push_str("<img");
                    attribute(&mut body, "src", &dest_url);
                    attribute(&mut body, "title", &title);
                    attribute(&mut body, "alt", &alt);
                    body.push('>');
                }
                MarkdownTag::MetadataBlock(_) => body.push_str("<pre>"),
                MarkdownTag::DefinitionList => body.push_str("<dl>"),
                MarkdownTag::DefinitionListTitle => body.push_str("<dt>"),
                MarkdownTag::DefinitionListDefinition => body.push_str("<dd>"),
                MarkdownTag::HtmlBlock => {}
            },
            MarkdownEvent::End(tag) => match tag {
                MarkdownTagEnd::Paragraph => body.push_str("</p>"),
                MarkdownTagEnd::Heading(level) => write!(body, "</{level}>")?,
                MarkdownTagEnd::BlockQuote(_) => body.push_str("</blockquote>"),
                MarkdownTagEnd::List(true) => body.push_str("</ol>"),
                MarkdownTagEnd::List(false) => body.push_str("</ul>"),
                MarkdownTagEnd::Item => body.push_str("</li>"),
                MarkdownTagEnd::FootnoteDefinition => body.push_str("</aside>"),
                MarkdownTagEnd::Table => body.push_str("</tbody></table>"),
                MarkdownTagEnd::TableHead => {
                    table.heading = false;
                    body.push_str("</tr></thead><tbody>");
                }
                MarkdownTagEnd::TableRow => body.push_str("</tr>"),
                MarkdownTagEnd::TableCell => {
                    body.push_str(if table.heading { "</th>" } else { "</td>" })
                }
                MarkdownTagEnd::Emphasis => body.push_str("</em>"),
                MarkdownTagEnd::Strong => body.push_str("</strong>"),
                MarkdownTagEnd::Strikethrough => body.push_str("</del>"),
                MarkdownTagEnd::Superscript => body.push_str("</sup>"),
                MarkdownTagEnd::Subscript => body.push_str("</sub>"),
                MarkdownTagEnd::Link => body.push_str("</a>"),
                MarkdownTagEnd::MetadataBlock(_) => body.push_str("</pre>"),
                MarkdownTagEnd::DefinitionList => body.push_str("</dl>"),
                MarkdownTagEnd::DefinitionListTitle => body.push_str("</dt>"),
                MarkdownTagEnd::DefinitionListDefinition => body.push_str("</dd>"),
                MarkdownTagEnd::HtmlBlock | MarkdownTagEnd::CodeBlock | MarkdownTagEnd::Image => {}
            },
            MarkdownEvent::Text => escape(&mut body, literal),
            MarkdownEvent::SubstitutedText(text) => escape(&mut body, &text),
            MarkdownEvent::Code | MarkdownEvent::SubstitutedCode(_) => {
                body.push_str("<code>");
                if let MarkdownEvent::SubstitutedCode(text) = event {
                    escape(&mut body, &text);
                } else {
                    escape(&mut body, literal);
                }
                body.push_str("</code>");
            }
            MarkdownEvent::Html | MarkdownEvent::InlineHtml => body.push_str(literal),
            MarkdownEvent::Math {
                content_range,
                delimiter,
                normalized_text,
            } => {
                let display = delimiter.is_display();
                let text = normalized_text
                    .as_deref()
                    .or_else(|| source.get(content_range))
                    .context("Invalid formula range")?;
                let vector = formulas
                    .entry((text.to_owned(), display))
                    .or_insert_with(|| formula(text, display));
                let class = if display {
                    "math-display"
                } else {
                    "math-inline"
                };
                write!(
                    body,
                    r#"<span class="{class}" data-source-start="{}">"#,
                    range.start
                )?;
                match vector {
                    Ok(svg) => body.push_str(svg),
                    Err(_) => {
                        body.push_str(r#"<code class="math-error">"#);
                        escape(&mut body, literal);
                        body.push_str("</code>");
                    }
                }
                body.push_str("</span>");
            }
            MarkdownEvent::FootnoteReference(label) => {
                body.push_str("<sup><a");
                attribute(&mut body, "href", &format!("#fn-{label}"));
                body.push('>');
                escape(&mut body, &label);
                body.push_str("</a></sup>");
            }
            MarkdownEvent::SoftBreak => body.push('\n'),
            MarkdownEvent::HardBreak => body.push_str("<br>"),
            MarkdownEvent::Rule => body.push_str("<hr>"),
            MarkdownEvent::TaskListMarker(checked) => {
                body.push_str(if checked { "☑ " } else { "☐ " })
            }
            MarkdownEvent::RootStart | MarkdownEvent::RootEnd(_) => {}
        }
    }
    html::document(body, directory)
}

#[derive(Default)]
struct Table {
    alignments: Vec<Alignment>,
    column: usize,
    heading: bool,
}

fn collect_text(
    source: &str,
    events: &mut impl Iterator<Item = (Range<usize>, MarkdownEvent)>,
    end: MarkdownTagEnd,
) -> Result<String> {
    let mut text = String::new();
    let mut depth = 0;
    for (range, event) in events {
        match event {
            MarkdownEvent::Start(_) => depth += 1,
            MarkdownEvent::End(tag) if depth == 0 && tag == end => break,
            MarkdownEvent::End(_) => depth -= 1,
            MarkdownEvent::Text | MarkdownEvent::Code | MarkdownEvent::Math { .. } => {
                text.push_str(source.get(range).context("Invalid Markdown text range")?);
            }
            MarkdownEvent::SubstitutedText(value) | MarkdownEvent::SubstitutedCode(value) => {
                text.push_str(&value)
            }
            MarkdownEvent::SoftBreak | MarkdownEvent::HardBreak => text.push('\n'),
            _ => {}
        }
    }
    Ok(text)
}

fn escape(output: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(character),
        }
    }
}

fn attribute(output: &mut String, name: &str, value: &str) {
    output.push(' ');
    output.push_str(name);
    output.push_str("=\"");
    escape(output, value);
    output.push('"');
}

fn formula(source: &str, display: bool) -> Result<String> {
    let (body, tag) = print_math(source, display)?;
    if !display {
        return Ok(body);
    }
    let tag = tag.map_or_else(String::new, |tag| {
        format!(r#"<span class="math-tag">{tag}</span>"#)
    });
    Ok(format!(r#"<span class="math-body">{body}</span>{tag}"#))
}

fn render_code(
    body: &mut String,
    code: &str,
    name: Option<&str>,
    language: Option<&Arc<Language>>,
) -> Result<()> {
    body.push_str("<pre><code");
    if let Some(name) = name.and_then(|name| name.split_whitespace().next()) {
        attribute(body, "class", &format!("language-{name}"));
    }
    body.push('>');
    let mut offset = 0;
    if let Some(language) = language {
        const TOKENS: &[&str] = &[
            "attribute",
            "boolean",
            "comment",
            "constant",
            "constructor",
            "enum",
            "function",
            "keyword",
            "label",
            "number",
            "operator",
            "property",
            "string",
            "tag",
            "type",
            "variable",
        ];
        let theme = SyntaxTheme::new(
            TOKENS
                .iter()
                .map(|name| (name.to_string(), Default::default())),
        );
        for (range, id) in language.highlight_text_with_theme(code, &theme) {
            let Some(token) = TOKENS.get(usize::from(id)) else {
                continue;
            };
            escape(
                body,
                code.get(offset..range.start)
                    .context("Invalid highlight boundary")?,
            );
            write!(body, r#"<span class="syntax-{token}">"#)?;
            escape(
                body,
                code.get(range.clone()).context("Invalid highlight range")?,
            );
            body.push_str("</span>");
            offset = range.end;
        }
    }
    escape(body, code.get(offset..).context("Invalid code boundary")?);
    body.push_str("</code></pre>");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    async fn export(source: &str) -> String {
        render(source, Path::new(r"C:\report"), None)
            .await
            .expect("printable document")
    }

    #[gpui::test]
    async fn five_delimiters_and_literal_dollars() {
        let page = export(
            r"单价 $5–$10，\$20。$2x$ 和 \(a<b\)。

$$\begin{bmatrix}1&2\\3&4\end{bmatrix}\tag{7}$$

\[\text{总计}\]

~~~math
\frac{a}{b}
~~~

~~~plain
$no$ <sample>
~~~",
        )
        .await;
        assert_eq!(page.matches(r#"class="math-display""#).count(), 3);
        assert_eq!(page.matches(r#"class="math-inline""#).count(), 2);
        assert_eq!(page.matches(r#"class="math-tag""#).count(), 1);
        assert_eq!(page.matches("<svg ").count(), 6);
        assert!(page.contains("currentColor"));
        assert!(page.contains("viewBox="));
        assert!(page.contains("vertical-align:-"));
        assert!(page.contains("$5–$10，$20"));
        assert!(page.contains("$no$ &lt;sample&gt;"));
        assert!(!page.contains("<image"));
    }

    #[gpui::test]
    async fn formula_inherits_print_color_except_for_explicit_tex_colors() {
        let page = export(r"$$\frac{\text{总计}}{x}+\textcolor{#010203}{y}\tag{5}$$").await;
        assert!(page.contains(r#"fill="rgb(1,2,3)""#));
        assert!(page.matches("currentColor").count() >= 5);
        assert!(!page.contains(r#"opacity="0.5""#));
        assert!(!page.contains("vertical-align:--"));
    }

    #[gpui::test]
    async fn raw_html_styles_without_active_content() {
        let page = export(
            r#"<style>@page { margin-left: 25mm } @media print { p {color:purple} }</style>
<style media="screen">p { color: red }</style>

<h2 style="text-align:center" onclick="bad()">Heading</h2>
<script>bad()</script>
<iframe src="https://example.org"></iframe>

A <b class="label">bold</b> [link](https://example.org/a?x=1&y=2)
<a href="jav&#x61;script:bad()">unsafe</a>

<p class="caption">Figure 1</p>"#,
        )
        .await;
        assert!(page.contains(r#"<h2 style="text-align:center">Heading</h2>"#));
        assert!(page.contains(r#"<b class="label">bold</b>"#));
        assert!(page.contains("href=\"https://example.org/a?x=1&amp;y=2\""));
        assert!(page.contains(r#"<style media="screen">"#));
        assert!(page.contains("margin-left: 25mm"));
        assert!(page.contains("@media print"));
        assert_eq!(page.matches("Figure 1").count(), 1);
        assert!(!page.contains("bad()"));
        assert!(!page.contains("<iframe"));
        assert!(page.contains("default-src 'none'"));
    }

    #[gpui::test]
    async fn formula_failure_keeps_source_and_neighbors() {
        let page = export(r"前 $a$、$\unknown{x<y}$、后 $b$").await;
        assert_eq!(page.matches("<svg ").count(), 2);
        assert!(page.contains(r#"<code class="math-error">$\unknown{x&lt;y}$</code>"#));
    }

    #[gpui::test]
    async fn links_lists_tables_and_quotes() {
        let page = export(
            "# Test\n\n> 1. **term** $x$\n\n| A | B |\n|:--|--:|\n| x | $y$ |\n\n[read](#test)",
        )
        .await;
        for text in [
            r#"<h1 id="test">"#,
            "<blockquote>",
            r#"<ol start="1">"#,
            "<strong>term</strong>",
            "<table><thead><tr>",
            r#"<td align="right">"#,
            r##"href="#test""##,
        ] {
            assert!(page.contains(text), "{text}");
        }
        assert_eq!(page.matches("<svg ").count(), 2);
    }

    #[gpui::test]
    async fn print_highlighting_is_independent_of_the_editor(cx: &mut TestAppContext) {
        let language = language::rust_lang();
        let registry = Arc::new(LanguageRegistry::test(cx.executor()));
        registry.add(language.clone());
        let text = "~~~rust extra\nfn square(n: i64) -> i64 { n * n }\n~~~";
        let directory = Path::new(r"C:\notes");
        let original = language.grammar().expect("Rust grammar").highlight_map();
        let html = render(text, directory, Some(&registry))
            .await
            .expect("Rust code");
        assert!(html.contains(r#"<span class="syntax-keyword">fn</span>"#));
        assert!(
            language
                .grammar()
                .expect("Rust grammar")
                .highlight_map_matches(&original)
        );
        language.set_theme(&SyntaxTheme::new([(
            "keyword".to_string(),
            Default::default(),
        )]));
        assert_eq!(
            html,
            render(text, directory, Some(&registry))
                .await
                .expect("Rust code")
        );
    }

    #[gpui::test]
    async fn image_references_use_the_saved_directory() {
        let folder = tempfile::tempdir().expect("test directory");
        let pictures = folder.path().join("图 片");
        std::fs::create_dir(&pictures).expect("image directory");
        std::fs::write(pictures.join("A[1].png"), b"invalid").expect("draft image");
        let page = render(
            r#"![标签](<图 片/A[1].png>)

<img src="图%20片/A%5B1%5D.png" alt="second" onerror="bad()">

![absent](missing.png) ![web](https://example.org/link.png)"#,
            folder.path(),
            None,
        )
        .await
        .expect("images");
        assert_eq!(page.matches("<img ").count(), 4);
        assert_eq!(page.matches("data:image/png;base64,").count(), 2);
        assert!(!page.contains("bad()"));
        assert!(!page.contains("example.org"));
    }
}
