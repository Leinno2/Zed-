use crate::{RenderedLine, math_renderer::MathImage};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Point, ShapedLine, SharedString, Size, TextAlign,
    TextLayout, TextRun, Window, WrappedLineLayout, point, size,
};
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use ui::{Tooltip, prelude::*};
use util::ResultExt;

pub(super) struct InlineFormula {
    pub range: Range<usize>,
    pub result: Result<MathImage, SharedString>,
}

pub(super) enum MarkdownLineLayout {
    Text(TextLayout),
    Inline(Rc<InlineLayout>),
    Display {
        source: SharedString,
        bounds: Cell<Bounds<Pixels>>,
    },
}

impl MarkdownLineLayout {
    pub fn text(&self) -> String {
        match self {
            Self::Text(layout) => layout.text(),
            Self::Inline(layout) => layout.text.to_string(),
            Self::Display { source, .. } => source.to_string(),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn wrapped_text(&self) -> String {
        match self {
            Self::Text(layout) => layout.wrapped_text(),
            Self::Display { source, .. } => source.to_string(),
            Self::Inline(layout) => {
                let mut result = String::new();
                let mut prior = None;
                let mut end = 0;
                for part in &layout.flow.borrow().parts {
                    if let Some(gap) = layout.text.get(end..part.range.start) {
                        result.push_str(gap);
                        if gap.is_empty() && prior.is_some_and(|top| top != part.top) {
                            result.push('\n');
                        }
                    }
                    if let Some(text) = layout.text.get(part.range.clone()) {
                        result.push_str(text);
                    }
                    end = part.range.end;
                    prior = Some(part.top);
                }
                if let Some(suffix) = layout.text.get(end..) {
                    result.push_str(suffix);
                }
                result
            }
        }
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Self::Text(layout) => layout.bounds(),
            Self::Inline(layout) => layout.bounds.get(),
            Self::Display { bounds, .. } => bounds.get(),
        }
    }

    pub fn line_height(&self) -> Pixels {
        match self {
            Self::Text(layout) => layout.line_height(),
            Self::Inline(layout) => layout.line_height.get(),
            Self::Display { bounds, .. } => bounds.get().size.height,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Text(layout) => layout.len(),
            Self::Inline(layout) => layout.text.len(),
            Self::Display { source, .. } => source.len(),
        }
    }

    pub fn line_layouts(&self) -> SmallVec<[Arc<WrappedLineLayout>; 1]> {
        match self {
            Self::Text(layout) => layout.line_layouts(),
            Self::Inline(_) | Self::Display { .. } => SmallVec::new(),
        }
    }

    pub fn line_layout_for_index(&self, index: usize) -> Option<Arc<WrappedLineLayout>> {
        match self {
            Self::Text(layout) => layout.line_layout_for_index(index),
            Self::Inline(_) | Self::Display { .. } => None,
        }
    }

    pub fn formula_range_at(&self, index: usize) -> Option<Range<usize>> {
        match self {
            Self::Text(_) => None,
            Self::Display { source, .. } => Some(0..source.len()),
            Self::Inline(layout) => layout.flow.borrow().parts.iter().find_map(|part| {
                (matches!(part.content, Content::Image(_)) && part.range.contains(&index))
                    .then(|| part.range.clone())
            }),
        }
    }

    pub fn position_for_index(&self, index: usize) -> Option<Point<Pixels>> {
        match self {
            Self::Text(layout) => layout.position_for_index(index),
            Self::Display { bounds, .. } => Some(bounds.get().origin),
            Self::Inline(layout) => {
                let flow = layout.flow.borrow();
                let part = flow
                    .parts
                    .iter()
                    .find(|part| index < part.range.end)
                    .or_else(|| flow.parts.last())?;
                Some(layout.bounds.get().origin + point(part.x_for_index(index), part.top))
            }
        }
    }

    pub fn index_for_position(&self, position: Point<Pixels>) -> Result<usize, usize> {
        match self {
            Self::Text(layout) => layout.index_for_position(position),
            Self::Display { bounds, source } => {
                let bounds = bounds.get();
                if bounds.contains(&position) {
                    Ok(0)
                } else if position.y >= bounds.bottom() || position.x >= bounds.right() {
                    Err(source.len())
                } else {
                    Err(0)
                }
            }
            Self::Inline(layout) => {
                let relative = position - layout.bounds.get().origin;
                let flow = layout.flow.borrow();
                let mut last_end = 0;
                for part in &flow.parts {
                    if relative.y < part.top {
                        break;
                    }
                    last_end = part.range.end;
                    if relative.y >= part.top + part.height {
                        continue;
                    }
                    if relative.x < part.origin.x {
                        return Err(part.range.start);
                    }
                    if relative.x < part.origin.x + part.width() {
                        let index = match &part.content {
                            Content::Text(text) => {
                                text.index_for_x(relative.x - part.origin.x).unwrap_or(0)
                            }
                            Content::Image(_) => 0,
                        };
                        return Ok(part.range.start + index);
                    }
                }
                Err(last_end)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct InlineLayout {
    text: SharedString,
    bounds: Cell<Bounds<Pixels>>,
    line_height: Cell<Pixels>,
    flow: RefCell<Flow>,
}

impl InlineLayout {
    pub fn new(text: String) -> Rc<Self> {
        Rc::new(Self {
            text: text.into(),
            ..Default::default()
        })
    }

    pub fn for_each_bounds(&self, range: Range<usize>, mut visit: impl FnMut(Bounds<Pixels>)) {
        let origin = self.bounds.get().origin;
        for part in &self.flow.borrow().parts {
            if range.start >= part.range.end || range.end <= part.range.start {
                continue;
            }
            let (left, right) = match part.content {
                Content::Image(_) => (part.origin.x, part.origin.x + part.width()),
                Content::Text(_) => (part.x_for_index(range.start), part.x_for_index(range.end)),
            };
            visit(Bounds::new(
                origin + point(left, part.top),
                size(right - left, part.height),
            ));
        }
    }
}

#[derive(Clone)]
enum Content {
    Text(Rc<ShapedLine>),
    Image(MathImage),
}

struct Part {
    range: Range<usize>,
    content: Content,
    origin: Point<Pixels>,
    top: Pixels,
    height: Pixels,
}

impl Part {
    fn width(&self) -> Pixels {
        match &self.content {
            Content::Text(text) => text.width(),
            Content::Image(image) => px(image.width),
        }
    }

    fn x_for_index(&self, index: usize) -> Pixels {
        let offset = index.saturating_sub(self.range.start).min(self.range.len());
        self.origin.x
            + match &self.content {
                Content::Text(text) => text.x_for_index(offset),
                Content::Image(_) if offset == self.range.len() => self.width(),
                Content::Image(_) => Pixels::ZERO,
            }
    }
}

#[derive(Default)]
struct Flow {
    parts: Vec<Part>,
    size: Size<Pixels>,
    limit: Option<Pixels>,
    line_height: Pixels,
    row_start: usize,
    row_width: Pixels,
    ascent: Pixels,
    descent: Pixels,
}

impl Flow {
    fn push(&mut self, start: usize, length: usize, content: Content) {
        let (ascent, descent) = match &content {
            Content::Image(image) => (px(image.ascent), px(image.descent)),
            Content::Text(text) => {
                // GPUI centers the font's ascent and descent inside the line height.
                let baseline = (self.line_height + text.ascent - text.descent) / 2.;
                (baseline, self.line_height - baseline)
            }
        };
        let part = Part {
            range: start..start + length,
            content,
            origin: point(self.row_width, -ascent),
            top: self.size.height,
            height: Pixels::ZERO,
        };
        self.row_width += part.width();
        self.ascent = self.ascent.max(ascent);
        self.descent = self.descent.max(descent);
        self.parts.push(part);
    }

    fn finish_row(&mut self, align: TextAlign) {
        let height = self.line_height.max(self.ascent + self.descent);
        let baseline = self.size.height + (height + self.ascent - self.descent) / 2.;
        let space = (self.limit.unwrap_or(self.row_width) - self.row_width).max(px(0.));
        let shift = match align {
            TextAlign::Left => px(0.),
            TextAlign::Center => space / 2.,
            TextAlign::Right => space,
        };
        for part in self.parts.iter_mut().skip(self.row_start) {
            part.origin += point(shift, baseline);
            part.height = height;
        }
        self.size.height += height;
        self.size.width = self.size.width.max(self.row_width);
        self.row_width = Pixels::ZERO;
        self.ascent = Pixels::ZERO;
        self.descent = Pixels::ZERO;
        self.row_start = self.parts.len();
    }

    fn push_text(&mut self, start: usize, line: &Rc<ShapedLine>, align: TextAlign) {
        let Some(limit) = self
            .limit
            .filter(|limit| self.row_width + line.width() > *limit)
        else {
            self.push(start, line.len(), Content::Text(line.clone()));
            return;
        };
        let mut cursor = line.cursor();
        let mut glyphs = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .peekable();
        let mut from = 0;
        let mut previous = 0;
        for (end, _) in unicode_linebreak::linebreaks(&line.text) {
            while glyphs.next_if(|glyph| glyph.index < end).is_some() {}
            let right = glyphs.peek().map_or(line.width(), |glyph| glyph.position.x);
            if self.row_width + right - cursor.x_offset() > limit {
                if previous > from {
                    let text = cursor.take_until(previous);
                    self.push(start + from, text.len(), Content::Text(Rc::new(text)));
                    from = previous;
                }
                if self.row_width > Pixels::ZERO {
                    self.finish_row(align);
                }
                if right - cursor.x_offset() > limit {
                    let word = cursor.take_until(end);
                    let mut word_cursor = word.cursor();
                    let mut word_start = 0;
                    let mut word_glyphs = word
                        .runs
                        .iter()
                        .flat_map(|run| run.glyphs.iter())
                        .peekable();
                    while let Some(glyph) = word_glyphs.next() {
                        while word_glyphs
                            .next_if(|next| next.index == glyph.index)
                            .is_some()
                        {}
                        let next_x = word_glyphs
                            .peek()
                            .map_or(word.width(), |next| next.position.x);
                        if next_x - word_cursor.x_offset() > limit
                            && glyph.index > word_start
                            && word.text.is_char_boundary(glyph.index)
                        {
                            let text = word_cursor.take_until(glyph.index);
                            self.push(
                                start + from + word_start,
                                text.len(),
                                Content::Text(Rc::new(text)),
                            );
                            self.finish_row(align);
                            word_start = glyph.index;
                        }
                    }
                    let text = word_cursor.take_until(word.len());
                    self.push(
                        start + from + word_start,
                        text.len(),
                        Content::Text(Rc::new(text)),
                    );
                    from = end;
                }
            }
            previous = end;
        }
        if from < line.len() {
            let text = cursor.take_until(line.len());
            self.push(start + from, text.len(), Content::Text(Rc::new(text)));
        }
    }
}

enum Span {
    Text(usize, Rc<ShapedLine>),
    Image(Range<usize>, MathImage),
    Break,
}

pub(super) struct Paragraph {
    spans: Vec<Span>,
    line_height: Pixels,
    align: TextAlign,
}

impl Paragraph {
    fn measure(&self, limit: Option<Pixels>) -> Flow {
        let mut flow = Flow {
            limit,
            line_height: self.line_height,
            ..Default::default()
        };
        for span in &self.spans {
            match span {
                Span::Text(start, text) => flow.push_text(*start, text, self.align),
                Span::Image(range, image) => {
                    if flow.row_width > Pixels::ZERO
                        && limit.is_some_and(|width| flow.row_width + px(image.width) > width)
                    {
                        flow.finish_row(self.align);
                    }
                    flow.push(range.start, range.len(), Content::Image(image.clone()));
                }
                Span::Break => flow.finish_row(self.align),
            }
        }
        flow.finish_row(self.align);
        flow
    }

    fn shape(
        &mut self,
        source: &str,
        range: Range<usize>,
        runs: &[TextRun],
        font_size: Pixels,
        window: &Window,
    ) {
        let Some(text) = source.get(range.clone()) else {
            return;
        };
        let mut start = range.start;
        for (index, piece) in text.split('\n').enumerate() {
            if index > 0 {
                self.spans.push(Span::Break);
                start += 1;
            }
            if piece.is_empty() {
                continue;
            }
            let end = start + piece.len();
            let mut offset = 0;
            let mut styles = Vec::new();
            for run in runs {
                let left = offset.max(start);
                offset += run.len;
                let right = offset.min(end);
                if left < right {
                    styles.push(TextRun {
                        len: right - left,
                        ..run.clone()
                    });
                }
                if offset >= end {
                    break;
                }
            }
            let line =
                window
                    .text_system()
                    .shape_line(piece.to_owned().into(), font_size, &styles, None);
            self.spans.push(Span::Text(start, Rc::new(line)));
            start = end;
        }
    }
}

pub(super) struct InlineMathElement {
    pub line: Rc<RenderedLine>,
    pub layout: Rc<InlineLayout>,
    pub runs: Vec<TextRun>,
    pub formulas: Vec<InlineFormula>,
}

impl Element for InlineMathElement {
    type RequestLayoutState = Rc<Paragraph>;
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        self.layout.line_height.set(line_height);
        let mut paragraph = Paragraph {
            spans: Vec::new(),
            line_height,
            align: self.line.text_align,
        };
        let mut start = 0;
        for formula in &self.formulas {
            if let Ok(image) = &formula.result {
                paragraph.shape(
                    &self.layout.text,
                    start..formula.range.start,
                    &self.runs,
                    font_size,
                    window,
                );
                paragraph
                    .spans
                    .push(Span::Image(formula.range.clone(), image.clone()));
                start = formula.range.end;
            }
        }
        paragraph.shape(
            &self.layout.text,
            start..self.layout.text.len(),
            &self.runs,
            font_size,
            window,
        );
        let paragraph = Rc::new(paragraph);
        let id = window.request_measured_layout(Default::default(), {
            let paragraph = paragraph.clone();
            move |known, available, _, _| {
                let limit = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                paragraph.measure(limit).size
            }
        });
        (id, paragraph)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        paragraph: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.layout.bounds.set(bounds);
        self.line
            .visible_bounds
            .set(Some(bounds.intersect(&window.content_mask().bounds)));
        self.layout
            .flow
            .replace(paragraph.measure(Some(bounds.size.width)));
        let mut tooltips = Vec::new();
        for formula in &self.formulas {
            if let Err(error) = &formula.result {
                let source = self
                    .line
                    .source_index_for_rendered_index(formula.range.start);
                self.layout
                    .for_each_bounds(formula.range.clone(), |bounds| {
                        let mut tooltip = div()
                            .id(format!("inline-math-error-{source}-{}", tooltips.len()))
                            .size_full()
                            .tooltip(Tooltip::text(error.clone()))
                            .into_any_element();
                        tooltip.prepaint_as_root(
                            bounds.origin,
                            bounds.size.map(AvailableSpace::Definite),
                            window,
                            cx,
                        );
                        tooltips.push(tooltip);
                    });
            }
        }
        tooltips
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        tooltips: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let flow = self.layout.flow.borrow();
        self.line.paint_code_chips(window);
        for part in &flow.parts {
            if let Content::Text(text) = &part.content {
                text.paint_background(
                    bounds.origin + part.origin,
                    flow.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .log_err();
            }
        }
        self.line.paint_highlights(window);
        for part in &flow.parts {
            let origin = bounds.origin + part.origin;
            match &part.content {
                Content::Text(text) => {
                    text.paint(origin, flow.line_height, TextAlign::Left, None, window, cx)
                        .log_err();
                }
                Content::Image(image) => {
                    let bounds = Bounds::new(
                        origin,
                        size(px(image.width), px(image.ascent + image.descent)),
                    );
                    image.paint(bounds, window);
                }
            }
        }
        for tooltip in tooltips {
            tooltip.paint(window, cx);
        }
    }
}
