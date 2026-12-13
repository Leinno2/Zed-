use anyhow::{Context as _, Result, anyhow, ensure};
use gpui::{RenderImage, Rgba, SMOOTH_SVG_SCALE_FACTOR, SvgRenderer};
use ratex_layout::{FallbackGlyphMetrics, LayoutOptions, layout_with_fallback_metrics};
use ratex_parser::ParseNode;
use ratex_types::{
    color::Color,
    display_item::{DisplayItem, DisplayList},
    math_style::MathStyle,
};
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, LazyLock, OnceLock},
};
use ttf_parser::{Face, OutlineBuilder};

#[derive(Clone, Debug)]
pub(super) struct RenderedMath {
    pub body: MathImage,
    pub tag: Option<MathImage>,
}

#[derive(Clone, Debug)]
pub(super) struct MathImage {
    pub image: Arc<RenderImage>,
    pub paint_error: Arc<OnceLock<String>>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

pub(super) fn render_math(
    source: &str,
    display: bool,
    font_size: f32,
    color: Rgba,
    scale_factor: f32,
    renderer: &SvgRenderer,
) -> Result<RenderedMath> {
    ensure!(
        font_size.is_finite() && font_size > 0.0,
        "Invalid formula font size"
    );
    ensure!(
        scale_factor.is_finite() && scale_factor > 0.0,
        "Invalid formula scale"
    );
    let (body, tag) = typeset(
        source,
        display,
        Color::new(color.r, color.g, color.b, color.a),
    )?;
    let rasterize = |list: DisplayList| -> Result<MathImage> {
        let expects_ink = list.items.iter().any(|item| {
            matches!(item, DisplayItem::GlyphPath { char_code, color, .. }
                if color.a > 0.0 && char::from_u32(*char_code).is_some_and(|character| !character.is_whitespace()))
        });
        let MathSvg {
            svg,
            width,
            ascent,
            descent,
        } = math_svg(list, font_size)?;

        // Cap the backing texture independently of the logical size, particularly on high-DPI displays.
        let height = ascent + descent;
        let max_scale = (8192.0 / width.max(height)).min((4_194_304.0 / (width * height)).sqrt());
        let scale = scale_factor.min(max_scale / SMOOTH_SVG_SCALE_FACTOR);
        let image = renderer.render_single_frame(svg.as_bytes(), scale)?;
        if expects_ink {
            let pixels = image.as_bytes(0).context("Missing formula image")?;
            ensure!(
                pixels
                    .chunks_exact(4)
                    .any(|pixel| pixel.last().is_some_and(|alpha| *alpha > 0)),
                "The formula produced a blank image"
            );
        }
        Ok(MathImage {
            image,
            paint_error: Arc::default(),
            width,
            ascent,
            descent,
        })
    };
    Ok(RenderedMath {
        body: rasterize(body)?,
        tag: tag.map(rasterize).transpose()?,
    })
}

fn typeset(
    source: &str,
    display: bool,
    color: Color,
) -> Result<(DisplayList, Option<DisplayList>)> {
    ensure!(source.len() <= 64 * 1024, "Formula exceeds 64 KiB");
    let mut nodes = ratex_parser::Parser::new(source).parse().map_err(|error| {
        if error.message == "Unexpected end of input in a macro argument" {
            anyhow!("{error}. Check for a missing argument or closing '}}'.")
        } else {
            anyhow!(error)
        }
    })?;
    let mut tag = None;
    if display {
        // Only detach root tags. Array and alignment tags belong to individual rows.
        for node in &mut nodes {
            if let ParseNode::Tag { tag: contents, .. } = node {
                ensure!(tag.is_none(), r"Only one top-level \tag is allowed");
                tag = Some(std::mem::take(contents));
            }
        }
        nodes.retain(|node| !matches!(node, ParseNode::Tag { .. }));
    }

    let mut metrics = HashMap::new();
    for character in source.chars().filter(|character| !character.is_ascii()) {
        let font = fallback_font()?;
        let Some(glyph) = font.glyph_index(character) else {
            continue;
        };
        let Some(bounds) = font.glyph_bounding_box(glyph) else {
            continue;
        };
        let Some(advance) = font.glyph_hor_advance(glyph) else {
            continue;
        };
        let units = f64::from(font.units_per_em());
        metrics.insert(
            character,
            FallbackGlyphMetrics {
                width: f64::from(advance) / units,
                height: f64::from(bounds.y_max.max(0)) / units,
                depth: -f64::from(bounds.y_min.min(0)) / units,
            },
        );
    }
    let metrics = Arc::new(metrics);
    let layout = |nodes: &[ParseNode], style| -> Result<DisplayList> {
        let options = LayoutOptions {
            style,
            color,
            ..Default::default()
        };
        let tree = layout_with_fallback_metrics(nodes, &options, metrics.clone());
        ratex_layout::validate_layout(&tree).map_err(anyhow::Error::msg)?;
        let list = ratex_layout::to_display_list(&tree);
        ensure!(
            list.items.len() <= 8192,
            "Too many drawing operations in the formula"
        );
        Ok(list)
    };
    let style = if display {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let body = layout(&nodes, style)?;
    let tag = tag
        .map(|nodes| layout(&nodes, MathStyle::Text))
        .transpose()?;
    Ok((body, tag))
}

fn fallback_font() -> Result<&'static Face<'static>> {
    static FONT: LazyLock<Result<Face<'static>, ttf_parser::FaceParsingError>> =
        LazyLock::new(|| Face::parse(include_bytes!("../fonts/NotoSansSC-Regular.ttf"), 0));
    FONT.as_ref()
        .map_err(|error| anyhow!("Cannot load the bundled Noto Sans SC font: {error}"))
}

#[derive(Default)]
struct GlyphOutline(String);

impl OutlineBuilder for GlyphOutline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push_str(&format!("M{x} {y}"));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push_str(&format!("L{x} {y}"));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push_str(&format!("Q{x1} {y1} {x} {y}"));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push_str(&format!("C{x1} {y1} {x2} {y2} {x} {y}"));
    }

    fn close(&mut self) {
        self.0.push('Z');
    }
}

fn embed_fallbacks(list: &mut DisplayList, em: f64) -> Result<String> {
    let mut paths = String::new();
    let mut math_fonts = HashMap::new();
    let mut items = Vec::with_capacity(list.items.len());
    for item in std::mem::take(&mut list.items) {
        let DisplayItem::GlyphPath {
            x,
            y,
            scale,
            ref font,
            char_code,
            color,
        } = item
        else {
            items.push(item);
            continue;
        };
        let font_id = ratex_font::FontId::parse(font).context("Unknown math font")?;
        let character = ratex_font::katex_ttf_glyph_char(font_id, char_code);
        if character.is_whitespace() {
            continue;
        }
        // RaTeX otherwise looks up a system font or leaves unresolved SVG text.
        let math_face = math_fonts.entry(font_id).or_insert_with(|| {
            match ratex_katex_fonts::ttf_bytes(&format!("KaTeX_{font}.ttf")) {
                Some(Cow::Borrowed(bytes)) => Face::parse(bytes, 0).map(Some),
                _ => Ok(None),
            }
        });
        let face = math_face
            .as_ref()
            .map_err(|error| anyhow!("Cannot load math font '{font}': {error}"))?;
        if face
            .as_ref()
            .and_then(|face| {
                face.glyph_index(character)
                    .and_then(|glyph| face.glyph_bounding_box(glyph))
            })
            .is_some()
        {
            items.push(item);
            continue;
        }
        let face = fallback_font()?;
        let mut outline = GlyphOutline::default();
        face.glyph_index(character)
            .and_then(|glyph| face.outline_glyph(glyph, &mut outline))
            .with_context(|| format!("No bundled glyph for '{character}' (U+{char_code:04X})"))?;
        let factor = em * scale / f64::from(face.units_per_em());
        let x = x * em;
        let y = y * em;
        let [red, green, blue] = [color.r, color.g, color.b]
            .map(|channel| (255.0 * channel.clamp(0.0, 1.0)).round() as u8);
        // Each glyph must stay a single compound path so counters remain hollow.
        paths.push_str(&format!(
            r#"<path d="{}" transform="translate({x} {y}) scale({factor} -{factor})" fill="rgb({red},{green},{blue})" fill-opacity="{}"/>"#,
            outline.0, color.a,
        ));
        ensure!(
            paths.len() <= 8 * 1024 * 1024,
            "Formula outlines exceed 8 MiB"
        );
    }
    list.items = items;
    Ok(paths)
}

struct MathSvg {
    svg: String,
    width: f32,
    ascent: f32,
    descent: f32,
}

#[cfg(windows)]
pub(super) fn print_math(source: &str, display: bool) -> Result<(String, Option<String>)> {
    // Half alpha cannot occur in an 8-bit TeX color. Mark only the inherited
    // paint so even an explicit #010203 survives a change of print color.
    const EM: f32 = 16.0;
    let inherited = Color::new(1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 0.5);
    let (body, tag) = typeset(source, display, inherited)?;
    let vector = |list| -> Result<String> {
        let MathSvg {
            svg,
            width,
            descent,
            ..
        } = math_svg(list, EM)?;
        let (_, attributes) = svg
            .split_once("<svg ")
            .context("Missing formula viewport")?;
        Ok(format!(
            r#"<svg style="width:{}em;height:auto;vertical-align:{}em" {}"#,
            width / EM,
            -descent / EM,
            attributes
                .replace(r#"rgb(1,2,3)" fill-opacity="0.5""#, r#"currentColor""#)
                .replace(r#"rgb(1,2,3)" stroke-opacity="0.5""#, r#"currentColor""#)
        ))
    };
    Ok((vector(body)?, tag.map(vector).transpose()?))
}

fn math_svg(mut list: DisplayList, font_size: f32) -> Result<MathSvg> {
    let em = f64::from(font_size);
    let width = (list.width * em) as f32;
    let height = (list.total_height() * em) as f32;
    let baseline = (list.height * em) as f32;
    ensure!(
        [width, height, baseline]
            .iter()
            .all(|value| value.abs() <= 65_536.0),
        "Formula dimensions exceed the preview limit"
    );
    let fallback_paths = embed_fallbacks(&mut list, em)?;
    let options = ratex_svg::SvgOptions {
        font_size: em,
        padding: 0.0,
        stroke_width: em * 0.0375,
        embed_glyphs: true,
        ..Default::default()
    };
    let rendered =
        ratex_svg::render_to_svg_with_color_syntax(&list, &options, ratex_svg::SvgColorSyntax::Rgb);
    ensure!(
        !rendered.contains("<text") && !rendered.contains("<image"),
        "Could not outline a formula glyph"
    );

    // RaTeX emits point sizes. GPUI needs logical pixels and a viewport that
    // includes ink extending beyond the TeX advance (e.g. italic overhangs).
    let (_, content) = rendered.split_once('>').context("Invalid formula SVG")?;
    let content = content
        .strip_suffix("</svg>")
        .context("Incomplete formula SVG")?;
    let viewport = |left: f32, top: f32, width: f32, height: f32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{left} {top} {width} {height}" width="{width}" height="{height}">{content}{fallback_paths}</svg>"#
        )
    };
    let width = width.max(1.0);
    let height = height.max(1.0);
    let tree = usvg::Tree::from_str(
        &viewport(0.0, 0.0, width, height),
        &usvg::Options::default(),
    )?;
    let ink = tree.root().abs_stroke_bounding_box();
    let left = (ink.left() - 1.0).min(0.0).floor();
    let right = (ink.right() + 1.0).max(width).ceil();
    let top = (ink.top() - 1.0).min(0.0).floor();
    let bottom = (ink.bottom() + 1.0).max(height).ceil();
    let width = right - left;
    let height = bottom - top;
    ensure!(
        width <= 65_536.0 && height <= 65_536.0,
        "Formula ink exceeds the preview limit"
    );
    Ok(MathSvg {
        svg: viewport(left, top, width, height),
        width,
        ascent: baseline - top,
        descent: bottom - baseline,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(list: &DisplayList) -> String {
        list.items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::GlyphPath { char_code, .. } => char::from_u32(*char_code),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn test_math_numbering() -> Result<()> {
        let (body, tag) = typeset(r"a+b\tag{7.2}", true, Color::BLACK)?;
        assert_eq!(glyphs(&body), "a+b");
        assert_eq!(tag.as_ref().map(glyphs).as_deref(), Some("(7.2)"));
        let (_, tag) = typeset(r"a+b\tag*{C}", true, Color::BLACK)?;
        assert_eq!(tag.as_ref().map(glyphs).as_deref(), Some("C"));
        let (body, tag) = typeset(r"a+b\quad(9)", true, Color::BLACK)?;
        assert_eq!(glyphs(&body), "a+b(9)");
        assert!(tag.is_none());
        let (body, tag) = typeset(
            r"\begin{align}x&=y\tag{1}\\z&=1\tag{2}\end{align}",
            true,
            Color::BLACK,
        )?;
        assert_eq!(glyphs(&body), "x=y(1)z=1(2)");
        assert!(tag.is_none());
        assert!(typeset(r"x\tag{1}\tag{2}", true, Color::BLACK).is_err());
        Ok(())
    }

    #[test]
    fn test_math_embeds_outlines_and_respects_ink_bounds() -> Result<()> {
        for source in [
            r"\begin{cases}a&\text{中文，}\\b&\text { 其他。}\end{cases}",
            r"\begin{bmatrix}1&2\\3&\left(\begin{array}{cc}x&y\\z&w\end{array}\right)\end{bmatrix}",
            r"\mathllap{x}y\mathrlap{z}",
            r"\int_0^\infty \sum_{n=0}^k \sqrt{n}\,dx",
        ] {
            let (body, _) = typeset(source, true, Color::BLACK)?;
            let glyph_count = glyphs(&body)
                .chars()
                .filter(|character| !character.is_whitespace())
                .count();
            let result = math_svg(body, 18.0)?;
            assert!(!result.svg.contains("<text"));
            assert!(!result.svg.contains("href="));
            assert!(result.svg.matches("<path").count() >= glyph_count);
            let tree = usvg::Tree::from_str(&result.svg, &usvg::Options::default())?;
            let ink = tree.root().abs_stroke_bounding_box();
            assert!(ink.left() > 0.0 && ink.top() > 0.0);
            assert!(ink.right() < result.width && ink.bottom() < result.ascent + result.descent);
        }
        Ok(())
    }

    #[test]
    fn test_math_raster_and_baseline() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let render =
            |source, scale| render_math(source, false, 18.0, gpui::rgb(0x112233), scale, &renderer);
        let source = r"\frac{1}{\sqrt{x}}";
        let normal = render(source, 1.0)?.body;
        let scaled = render(source, 2.0)?.body;
        assert!(normal.ascent > 0.0 && normal.descent > 0.0);
        assert_eq!(normal.width, scaled.width);
        assert_eq!(normal.ascent, scaled.ascent);
        assert_eq!(normal.descent, scaled.descent);
        assert_eq!(
            scaled.image.size(0).width.0,
            normal.image.size(0).width.0 * 2
        );
        let pixels = normal.image.as_bytes(0).context("Missing formula frame")?;
        assert!(
            pixels
                .chunks_exact(4)
                .any(|pixel| pixel.last().is_some_and(|alpha| *alpha > 0))
        );
        assert!(render(r"\quad", 1.0)?.body.width >= 18.0);
        assert!(render("\\text{\u{10fffd}}", 1.0).is_err());
        Ok(())
    }

    #[test]
    fn test_math_diagnostics_and_limits() {
        for (source, diagnostic) in [
            (r"\frac{2}{x", "}"),
            (r"\unknown{a}", r"\unknown"),
            (r"\def\a{\a}\a", "expansion"),
            (r"\includegraphics{unavailable}", r"\includegraphics"),
        ] {
            let result = typeset(source, true, Color::BLACK);
            assert!(result.is_err_and(|error| error.to_string().contains(diagnostic)));
        }
        let nested = format!("{}x{}", "{".repeat(100), "}".repeat(100));
        assert!(typeset(&nested, true, Color::BLACK).is_err());
        assert!(typeset(&"x".repeat(8193), true, Color::BLACK).is_err());
        assert!(typeset(&"x".repeat(65_537), true, Color::BLACK).is_err());
    }
}
