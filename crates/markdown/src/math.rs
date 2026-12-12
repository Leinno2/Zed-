use crate::math_renderer::{MathImage, RenderedMath, render_math};
use crate::{
    Markdown, MarkdownEvent, MarkdownStyle, MarkdownTag, MarkdownTagEnd, ParsedMarkdown,
    heading_level_style,
};
use collections::HashMap;
use gpui::{App, Context, Hsla, Pixels, ScrollHandle, SharedString, Task, Window, canvas};
use pulldown_cmark::HeadingLevel;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use ui::{ScrollAxes, Scrollbars, WithScrollbar, prelude::*};

type MathResult = Result<RenderedMath, SharedString>;
type CachedMath = Rc<OnceCell<MathResult>>;

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
struct Formula {
    source: SharedString,
    display: bool,
    color: Hsla,
    font_size: Pixels,
}

#[derive(Clone, Copy, PartialEq)]
struct HeadingAppearance {
    level: HeadingLevel,
    font_size: Option<Pixels>,
    color: Option<Hsla>,
}

#[derive(Clone, Copy, PartialEq)]
struct Appearance {
    color: Hsla,
    font_size: Pixels,
    scale_factor: f32,
    headings: [HeadingAppearance; 6],
    link_color: Option<Hsla>,
    quote_color: Option<Hsla>,
}

pub(super) struct MathView {
    pub result: CachedMath,
    scroll: Option<(SharedString, ScrollHandle)>,
}

#[derive(Default)]
pub(super) struct MathState {
    parsed: Option<Arc<ParsedMarkdown>>,
    appearance: Option<Appearance>,
    cache: HashMap<Formula, CachedMath>,
    views: Rc<BTreeMap<usize, MathView>>,
    task: Option<Task<()>>,
    #[cfg(test)]
    render_count: usize,
}

impl MathState {
    pub fn is_pending(&self) -> bool {
        self.task.is_some()
    }

    pub fn reset_scroll(&self) {
        for view in self.views.values() {
            if let Some((_, scroll)) = &view.scroll {
                scroll.set_offset(Default::default());
            }
        }
    }

    pub fn clear(&mut self, cx: &mut App) {
        self.task.take();
        self.views = Rc::default();
        self.parsed = None;
        for (_, entry) in self.cache.drain() {
            drop_images(entry, cx);
        }
    }

    pub fn update(
        &mut self,
        parsed: &Arc<ParsedMarkdown>,
        style: &MarkdownStyle,
        window: &Window,
        cx: &mut Context<Markdown>,
    ) -> Rc<BTreeMap<usize, MathView>> {
        use HeadingLevel::{H1, H2, H3, H4, H5, H6};
        let appearance = Appearance {
            color: style.base_text_style.color,
            font_size: style.base_text_style.font_size.to_pixels(window.rem_size()),
            scale_factor: window.scale_factor(),
            headings: [H1, H2, H3, H4, H5, H6].map(|level| {
                let heading = heading_level_style(level, style.heading_level_styles.as_ref());
                HeadingAppearance {
                    level,
                    font_size: style
                        .heading
                        .text
                        .font_size
                        .or_else(|| heading.and_then(|text| text.font_size))
                        .map(|size| size.to_pixels(window.rem_size())),
                    color: heading
                        .and_then(|text| text.color)
                        .or(style.heading.text.color),
                }
            }),
            link_color: style.link.color,
            quote_color: style.block_quote.color,
        };
        if self
            .parsed
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, parsed))
            && self.appearance == Some(appearance)
        {
            return self.views.clone();
        }
        self.task.take();
        let prior = self.parsed.replace(parsed.clone());
        let mut previous = std::mem::take(&mut self.cache);
        let same_scale = self
            .appearance
            .replace(appearance)
            .is_some_and(|previous| previous.scale_factor == appearance.scale_factor);

        // Reusing handles by formula text alone transfers scroll offsets between
        // duplicates when an earlier copy is edited or removed.
        let before = prior
            .as_ref()
            .map_or("", |document| document.source.as_str());
        let after = parsed.source.as_str();
        let prefix = if before.len() == after.len() {
            after.len()
        } else {
            before
                .bytes()
                .zip(after.bytes())
                .take_while(|(old, new)| old == new)
                .count()
        };
        let suffix = before
            .bytes()
            .rev()
            .zip(after.bytes().rev())
            .take(before.len().min(after.len()) - prefix)
            .take_while(|(old, new)| old == new)
            .count();

        let mut pending = Vec::new();
        let mut views = BTreeMap::new();
        let mut color = appearance.color;
        let mut font_size = appearance.font_size;
        let mut parents = Vec::new();
        for (range, event) in parsed.events.iter() {
            match event {
                MarkdownEvent::Start(MarkdownTag::Heading { level, .. }) => {
                    parents.push((color, font_size));
                    if let Some(heading) = appearance
                        .headings
                        .iter()
                        .find(|heading| heading.level == *level)
                    {
                        font_size = heading.font_size.unwrap_or(font_size);
                        color = heading.color.unwrap_or(color);
                    }
                }
                MarkdownEvent::Start(MarkdownTag::BlockQuote(_)) => {
                    parents.push((color, font_size));
                    color = appearance.quote_color.unwrap_or(color);
                }
                MarkdownEvent::Start(MarkdownTag::Link { .. }) => {
                    parents.push((color, font_size));
                    color = appearance.link_color.unwrap_or(color);
                }
                MarkdownEvent::End(
                    MarkdownTagEnd::Heading(_)
                    | MarkdownTagEnd::BlockQuote(_)
                    | MarkdownTagEnd::Link,
                ) => {
                    if let Some(parent) = parents.pop() {
                        (color, font_size) = parent;
                    }
                }
                _ => {}
            }
            let MarkdownEvent::Math {
                content_range,
                delimiter,
                normalized_text,
            } = event
            else {
                continue;
            };
            let Some(source) = normalized_text
                .as_deref()
                .or_else(|| parsed.source.get(content_range.clone()))
            else {
                continue;
            };
            let source = if source.trim_end().ends_with('\\') {
                source.trim_start()
            } else {
                source.trim()
            };
            let key = Formula {
                source: source.to_owned().into(),
                display: delimiter.is_display(),
                color,
                font_size,
            };
            let scroll = key.display.then(|| {
                let previous_start = if range.end <= prefix {
                    Some(range.start)
                } else if range.start >= after.len() - suffix {
                    Some(before.len() - (after.len() - range.start))
                } else {
                    None
                };
                let handle = previous_start
                    .and_then(|start| self.views.get(&start))
                    .and_then(|view| view.scroll.as_ref())
                    .filter(|(source, _)| *source == key.source)
                    .map(|(_, handle)| handle.clone())
                    .unwrap_or_default();
                (key.source.clone(), handle)
            });
            let result = self.cache.entry(key.clone()).or_insert_with(|| {
                let entry = if same_scale {
                    previous.remove(&key).unwrap_or_default()
                } else {
                    CachedMath::default()
                };
                if entry.get().is_none() {
                    pending.push((key, entry.clone()));
                }
                entry
            });
            views.insert(
                range.start,
                MathView {
                    result: result.clone(),
                    scroll,
                },
            );
        }
        for (_, entry) in previous {
            drop_images(entry, cx);
        }
        self.views = Rc::new(views);
        if !pending.is_empty() {
            #[cfg(test)]
            {
                self.render_count += pending.len();
            }
            let renderer = cx.svg_renderer();
            self.task = Some(cx.spawn(async move |this, cx| {
                // Bound work in flight and coalesce invalidations for long documents.
                let mut pending = pending.into_iter().peekable();
                while pending.peek().is_some() {
                    let jobs = pending
                        .by_ref()
                        .take(24)
                        .map(|(key, result)| {
                            let renderer = renderer.clone();
                            let job = cx.background_spawn(async move {
                                render_math(
                                    &key.source,
                                    key.display,
                                    key.font_size.into(),
                                    key.color.into(),
                                    appearance.scale_factor,
                                    &renderer,
                                )
                            });
                            (result, job)
                        })
                        .collect::<Vec<_>>();
                    for (cell, job) in jobs {
                        let result = job
                            .await
                            .map_err(|error| SharedString::from(format!("{error:#}")));
                        cell.get_or_init(|| result);
                    }
                    if this
                        .update(cx, |markdown, cx| {
                            if pending.peek().is_none()
                                && let Some(state) = markdown.math.as_mut()
                            {
                                state.task.take();
                                state.log_layout();
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }));
        }
        self.views.clone()
    }

    fn log_layout(&self) {
        if !log::log_enabled!(log::Level::Debug) {
            return;
        }
        let mut failures = 0;
        // Formula contents can contain private notes. Geometry is enough to
        // diagnose missing rows, incorrect baselines and misplaced tags.
        for (offset, view) in self.views.iter() {
            if let Some(Ok(math)) = view.rendered() {
                log::trace!(
                    "formula offset={offset} display={} width={} ascent={} descent={} tag_width={}",
                    view.scroll.is_some(),
                    math.body.width,
                    math.body.ascent,
                    math.body.descent,
                    math.tag.as_ref().map_or(0., |tag| tag.width),
                );
            } else {
                failures += 1;
            }
        }
        log::debug!(
            "formula layout complete: positions={} unique={} failures={failures}",
            self.views.len(),
            self.cache.len(),
        );
    }
}

fn drop_images(entry: CachedMath, cx: &mut App) {
    if let Some(Ok(rendered)) = entry.get() {
        cx.drop_image(rendered.body.image.clone(), None);
        if let Some(tag) = &rendered.tag {
            cx.drop_image(tag.image.clone(), None);
        }
    }
}

impl MathImage {
    pub fn paint(&self, bounds: gpui::Bounds<Pixels>, window: &mut Window) {
        if bounds.intersects(&window.content_mask().bounds)
            && let Err(error) = window.paint_image(
                bounds,
                bounds,
                Default::default(),
                self.image.clone(),
                0,
                false,
            )
        {
            // A failed atlas upload is only observable during paint, after layout.
            self.paint_error
                .get_or_init(|| format!("Could not draw the formula. {error:#}"));
            window.request_animation_frame();
        }
    }
}

fn formula_image(image: &MathImage) -> impl IntoElement {
    let width = px(image.width);
    let height = px(image.ascent + image.descent);
    let image = image.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            image.paint(bounds, window);
        },
    )
    .w(width)
    .h(height)
    .flex_none()
}

impl MathView {
    pub fn rendered(&self) -> Option<Result<&RenderedMath, SharedString>> {
        let math = match self.result.get()? {
            Ok(math) => math,
            Err(error) => return Some(Err(error.clone())),
        };
        if let Some(message) = math
            .body
            .paint_error
            .get()
            .or_else(|| math.tag.as_ref()?.paint_error.get())
        {
            return Some(Err(message.clone().into()));
        }
        Some(Ok(math))
    }

    pub fn display(
        &self,
        rendered: &RenderedMath,
        offset: usize,
        style: &MarkdownStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Some((_, scroll)) = &self.scroll else {
            return formula_image(&rendered.body).into_any_element();
        };
        let theme = style.effective_theme(cx);
        let height = |image: &MathImage| px(image.ascent + image.descent);
        let content_height =
            height(&rendered.body).max(rendered.tag.as_ref().map_or(px(0.), height));
        let viewport = div()
            .id(("math-body", offset))
            .w_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(scroll)
            .child(
                h_flex()
                    .h(content_height)
                    .justify_center()
                    .min_w_full()
                    .w(px(rendered.body.width))
                    .child(formula_image(&rendered.body)),
            );
        // Reserve space before the first scroll: discovering overflow a frame later
        // would move the tag and all subsequent paragraphs as the user scrolls.
        let scrollbars = Scrollbars::always_visible(ScrollAxes::Horizontal)
            .id(("math-scrollbar", offset))
            .tracked_scroll_handle(scroll)
            .theme(theme.clone())
            .with_stable_track_along(ScrollAxes::Horizontal, theme.colors().editor_background)
            .notify_content();
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .mt_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .custom_scrollbars(scrollbars, window, cx)
                    .child(viewport),
            )
            .when_some(rendered.tag.as_ref(), |row, tag| {
                row.child(
                    h_flex()
                        .debug_selector(|| format!("math-tag-{offset}"))
                        .h(content_height)
                        .ml_3()
                        .flex_none()
                        .child(formula_image(tag)),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MarkdownElement, MarkdownOptions, RenderedText, tests::ensure_theme_initialized};
    use gpui::{
        Bounds, Entity, Modifiers, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
        TouchPhase, VisualTestContext, point, size,
    };
    use std::cell::{Cell, RefCell};
    use std::ops::Range;
    use std::time::Duration;

    #[derive(Clone)]
    struct Preview {
        markdown: Entity<Markdown>,
        style: MarkdownStyle,
        scroll: ScrollHandle,
        text: Rc<RefCell<Option<RenderedText>>>,
        clicked: Rc<Cell<Option<usize>>>,
    }

    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = self.text.clone();
            let clicked = self.clicked.clone();
            div()
                .id("preview")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .restrict_scroll_to_axis()
                .child(
                    MarkdownElement::new(self.markdown.clone(), self.style.clone())
                        .on_render(move |rendered| *text.borrow_mut() = Some(rendered))
                        .on_source_click(move |offset, _, _, _| {
                            clicked.set(Some(offset));
                            true
                        }),
                )
        }
    }

    impl Preview {
        fn open(
            source: impl Into<SharedString>,
            cx: &mut TestAppContext,
        ) -> (Self, Entity<Self>, &mut VisualTestContext) {
            ensure_theme_initialized(cx);
            cx.update(|cx| cx.set_reduce_motion(true));
            let markdown = cx.new(|cx| {
                Markdown::new_with_options(
                    source.into(),
                    None,
                    None,
                    MarkdownOptions {
                        render_math: true,
                        ..Default::default()
                    },
                    cx,
                )
            });
            let preview = Preview {
                markdown,
                style: MarkdownStyle::default(),
                scroll: ScrollHandle::new(),
                text: Rc::default(),
                clicked: Rc::default(),
            };
            let (view, cx) = cx.add_window_view(|_, _| preview.clone());
            cx.simulate_resize(size(px(300.), px(240.)));
            cx.run_until_parked();
            (preview, view, cx)
        }

        fn state<T>(&self, cx: &mut VisualTestContext, inspect: impl FnOnce(&MathState) -> T) -> T {
            self.markdown.read_with(cx, |markdown, _| {
                assert!(!markdown.has_pending_render());
                inspect(markdown.math.as_deref().expect("math enabled"))
            })
        }

        fn bounds(&self, range: Range<usize>) -> Bounds<Pixels> {
            self.text
                .borrow()
                .as_ref()
                .expect("laid out")
                .bounds_for_source_range(range)
                .into_iter()
                .next()
                .expect("visible formula")
        }

        fn replace(&self, source: impl Into<SharedString>, cx: &mut VisualTestContext) {
            self.markdown
                .update(cx, |markdown, cx| markdown.replace(source, cx));
            cx.run_until_parked();
        }
    }

    fn error_count(state: &MathState) -> usize {
        state
            .views
            .values()
            .filter(|view| view.result.get().expect("cached").is_err())
            .count()
    }

    fn first(state: &MathState) -> CachedMath {
        state
            .views
            .first_key_value()
            .expect("first formula")
            .1
            .result
            .clone()
    }

    #[gpui::test]
    fn test_math_cache_uses_style_and_mode_but_not_position(cx: &mut TestAppContext) {
        let source = indoc::indoc! {r#"
            $x$ and \(x\)

            $$x$$
            \[x\]

            ```math
            x
            ```
        "#};
        let (preview, view, cx) = Preview::open(source, cx);
        let original = preview.state(cx, |state| {
            assert_eq!(state.views.len(), 5);
            assert_eq!(state.render_count, 2);
            assert_eq!(error_count(state), 0);
            first(state)
        });
        preview.replace(format!("a {source}\n\n$z$"), cx);
        preview.state(cx, |state| {
            assert_eq!(state.render_count, 3);
            assert_eq!(state.views.len(), 6);
            assert!(Rc::ptr_eq(&original, &first(state)));
        });
        cx.simulate_scale_factor_change(1.25);
        cx.run_until_parked();
        preview.state(cx, |state| assert_eq!(state.render_count, 6));
        view.update(cx, |view, cx| {
            view.style.base_text_style.color = gpui::red();
            cx.notify();
        });
        cx.run_until_parked();
        preview.state(cx, |state| assert_eq!(state.render_count, 9));
        view.update(cx, |view, cx| {
            view.style.base_text_style.font_size = px(23.).into();
            cx.notify();
        });
        cx.run_until_parked();
        preview.state(cx, |state| assert_eq!(state.render_count, 12));
        preview.replace("", cx);
        preview.state(cx, |state| {
            assert!(state.views.is_empty());
            assert!(state.cache.is_empty());
        });
    }

    #[gpui::test]
    fn test_math_inherits_the_heading_size_without_resizing_body_formulas(cx: &mut TestAppContext) {
        let source = "# Head $x$\n\nBody $x$";
        let (preview, view, cx) = Preview::open(source, cx);
        let start = source.find('$').expect("heading");
        let end = source.rfind("$x$").expect("body");
        let original = preview.bounds(end..end + 1);
        for size in [24., 32.] {
            view.update(cx, |view, cx| {
                view.style.heading_level_styles = Some(crate::HeadingLevelStyles {
                    h1: Some(gpui::TextStyleRefinement {
                        font_size: Some(px(size).into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                cx.notify();
            });
            cx.run_until_parked();
            let heading = preview.bounds(start..start + 1);
            assert!(heading.size.width > original.size.width);
            assert_eq!(preview.bounds(end..end + 1).size.width, original.size.width);
        }
        preview.state(cx, |state| assert_eq!(state.render_count, 3));
    }

    #[gpui::test]
    fn test_math_inline_wrap_click_and_selection(cx: &mut TestAppContext) {
        let formula = r"$\frac{\sqrt{r^2+s^2}}{2}$";
        let source = format!("**距离 {formula}** and {formula} 末尾");
        let (preview, _, cx) = Preview::open(source.clone(), cx);
        cx.simulate_resize(size(px(115.), px(360.)));
        cx.run_until_parked();
        let mut previous: Option<Bounds<Pixels>> = None;
        for (start, _) in source.match_indices(formula) {
            let range = start..start + formula.len();
            let bounds = preview.bounds(range.clone());
            if let Some(previous) = previous {
                assert!(bounds.top() >= previous.bottom() - px(0.01));
            }
            preview.state(cx, |state| {
                let image = &state
                    .views
                    .get(&start)
                    .expect("formula")
                    .result
                    .get()
                    .expect("cached")
                    .as_ref()
                    .expect("rendered")
                    .body;
                assert!(bounds.size.height >= px(image.ascent + image.descent) - px(0.01));
                assert!((bounds.size.width - px(image.width)).abs() < px(0.01));
            });
            assert_eq!(
                preview
                    .text
                    .borrow()
                    .as_ref()
                    .expect("layout")
                    .text_for_range(range.clone()),
                formula
            );
            assert_eq!(
                preview
                    .text
                    .borrow()
                    .as_ref()
                    .expect("layout")
                    .surrounding_word_range(start),
                range,
            );
            cx.simulate_click(bounds.center(), Modifiers::default());
            assert_eq!(preview.clicked.take(), Some(start));
            previous = Some(bounds);
        }
        cx.simulate_resize(size(px(800.), px(360.)));
        cx.run_until_parked();
        let first = source.find(formula).expect("first");
        let last = source.rfind(formula).expect("last");
        assert_eq!(
            preview.bounds(first..first + 1).top(),
            preview.bounds(last..last + 1).top()
        );
        preview.state(cx, |state| assert_eq!(state.render_count, 1));
    }

    #[gpui::test]
    fn test_math_display_copy_and_search(cx: &mut TestAppContext) {
        let equation = r"$$x+y\tag{1}$$";
        let source = format!("A\n\n{equation}\n\nB");
        let start = source.find(equation).expect("display");
        let selection = start..start + equation.len();
        let search = start + 2..start + 5;
        let (preview, _, cx) = Preview::open(source.clone(), cx);
        preview.markdown.update(cx, |markdown, cx| {
            markdown.set_search_highlights(vec![search.clone()], Some(0), cx);
        });
        cx.run_until_parked();
        let text = preview.text.borrow();
        let rendered = text.as_ref().expect("layout");
        assert_eq!(
            rendered.text_for_range(0..source.len()),
            format!("A\n{equation}\nB")
        );
        assert_eq!(rendered.surrounding_word_range(start), selection);
        assert_eq!(rendered.text_for_range(selection), equation);
        assert!(
            rendered
                .visible_lines()
                .any(|line| { line.highlights.iter().any(|(range, _)| *range == search) })
        );
        let bounds = preview.bounds(search);
        assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
        assert_eq!(
            rendered.source_index_for_position(bounds.center()),
            Ok(start)
        );
    }

    #[gpui::test]
    fn test_math_wraps_long_words_at_the_glyph_right_edge(cx: &mut TestAppContext) {
        let word = "abcdefghijklmno";
        let (preview, _, cx) = Preview::open(format!("$x${word}"), cx);
        let first = preview.bounds(3..4);
        let limit = first.size.width * 2.5;
        cx.simulate_resize(size(limit, px(500.)));
        cx.run_until_parked();
        for index in 3..word.len() + 3 {
            let bounds = preview.bounds(index..index + 1);
            assert!(bounds.right() <= limit + px(0.01), "{bounds:?} > {limit:?}");
        }
    }

    fn scroll(position: Point<Pixels>, horizontal: f32, vertical: f32, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(horizontal), px(vertical))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn test_math_scroll_is_local_and_tag_stays_visible(cx: &mut TestAppContext) {
        let equation = format!(r"$$x={}x\tag{{2.3}}$$", "w+".repeat(23));
        let source = format!("{equation}\n\n{equation}\n\n{}", "page\n\n".repeat(20));
        let (preview, _, cx) = Preview::open(source.clone(), cx);
        let (first, second) = preview.state(cx, |state| {
            let mut handles = state
                .views
                .values()
                .filter_map(|view| view.scroll.as_ref().map(|(_, handle)| handle.clone()));
            (
                handles.next().expect("first"),
                handles.next().expect("second"),
            )
        });
        assert!(first.max_offset().x > px(100.));
        assert_eq!(second.max_offset().x, first.max_offset().x);
        let position = first.bounds().center();
        #[cfg(debug_assertions)]
        let tag = cx.debug_bounds("math-tag-0").expect("fixed tag");
        scroll(position, -110., 0., cx);
        assert_eq!(preview.scroll.offset().y, px(0.));
        assert!(first.offset().x < px(0.));
        assert_eq!(second.offset().x, px(0.));
        #[cfg(debug_assertions)]
        {
            assert!(tag.left() > first.bounds().right());
            assert!(tag.right() <= px(300.));
            assert_eq!(cx.debug_bounds("math-tag-0"), Some(tag));
            cx.simulate_click(tag.center(), Modifiers::default());
            assert_eq!(preview.clicked.take(), Some(0));
        }
        let offset = first.offset().x;
        scroll(position, 0., -20., cx);
        assert!(preview.scroll.offset().y < px(0.));
        assert_eq!(first.offset().x, offset);
        preview.replace(format!("intro\n\n{source}"), cx);
        preview.state(cx, |state| {
            assert_eq!(state.render_count, 1);
            let (_, display) = state.views.first_key_value().expect("shifted display");
            assert_eq!(
                display.scroll.as_ref().expect("scroller").1.offset().x,
                offset
            );
        });
        cx.simulate_resize(size(px(2000.), px(480.)));
        cx.run_until_parked();
        assert_eq!(first.max_offset().x, px(0.));
        assert_eq!(first.offset().x, px(0.));
    }

    #[gpui::test]
    fn test_math_scroll_follows_the_unchanged_duplicate_across_edits(cx: &mut TestAppContext) {
        let equation = format!(r"$$x={}x$$", "w+".repeat(23));
        let source = format!("{equation}\n\n{equation}");
        let (preview, _, cx) = Preview::open(source.clone(), cx);
        let handles = |state: &MathState| {
            let mut handles = state
                .views
                .values()
                .filter_map(|view| view.scroll.as_ref().map(|(_, handle)| handle.clone()));
            (
                handles.next().expect("first"),
                handles.next().expect("second"),
            )
        };
        let (first, second) = preview.state(cx, handles);
        scroll(first.bounds().center(), -110., 0., cx);
        scroll(second.bounds().center(), -42., 0., cx);
        let saved = second.offset().x;
        assert!(saved < px(0.) && saved != first.offset().x);
        for replacement in ["y=", r"\unknown{z}=", "x="] {
            preview.replace(source.replacen("x=", replacement, 1), cx);
            assert_eq!(preview.state(cx, handles).1.offset().x, saved);
        }
        preview
            .markdown
            .read_with(cx, |markdown, _| markdown.reset_math_scroll());
        assert_eq!(preview.state(cx, handles).1.offset().x, px(0.));
    }

    #[gpui::test]
    fn test_math_falls_back_if_a_tag_cannot_be_painted(cx: &mut TestAppContext) {
        let source = r"$$p=q\tag{8}$$";
        let (preview, view, cx) = Preview::open(source, cx);
        preview.state(cx, |state| {
            let cached = first(state);
            let math = cached.get().expect("cached").as_ref().expect("valid");
            math.tag
                .as_ref()
                .expect("tag")
                .paint_error
                .set("The image could not be drawn".into())
                .expect("first failure");
            assert!(matches!(
                state.views.get(&0).and_then(MathView::rendered),
                Some(Err(_))
            ));
        });
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(
            preview
                .text
                .borrow()
                .as_ref()
                .expect("layout")
                .text_for_range(0..source.len()),
            source,
        );
        preview.replace(r"$$p=q\tag{9}$$", cx);
        preview.state(cx, |state| {
            assert!(matches!(
                state.views.get(&0).and_then(MathView::rendered),
                Some(Ok(_))
            ));
        });
    }

    #[gpui::test]
    fn test_math_errors_hover_recover_and_undo(cx: &mut TestAppContext) {
        let source = r"$x$ and $\invalidcommand$ then $y$

$$\frac{3}{4$$";
        let (preview, _, cx) = Preview::open(source, cx);
        let good = preview.state(cx, |state| {
            assert_eq!(state.views.len(), 4);
            assert_eq!(error_count(state), 2);
            first(state)
        });
        for raw in [r"$\invalidcommand$", r"$$\frac{3}{4$$"] {
            let start = source.find(raw).expect("broken formula");
            let range = start..start + raw.len();
            assert_eq!(
                preview
                    .text
                    .borrow()
                    .as_ref()
                    .expect("layout")
                    .text_for_range(range.clone()),
                raw
            );
            let bounds = preview.bounds(range);
            let before = cx.update(|window, _| window.painted_quads().len());
            cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            assert!(cx.update(|window, _| window.painted_quads().len()) > before);
            cx.simulate_mouse_move(point(px(295.), px(235.)), None, Modifiers::default());
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            assert_eq!(cx.update(|window, _| window.painted_quads().len()), before);
        }
        preview.markdown.update(cx, |markdown, cx| {
            for exponent in 0..35 {
                markdown.replace(format!("$x$ then $z^{exponent}$"), cx);
            }
            markdown.replace("$x$ then $z$ and $y$\n\n$$3$$", cx);
        });
        cx.run_until_parked();
        preview.state(cx, |state| {
            assert_eq!(state.views.len(), 4);
            assert_eq!(error_count(state), 0);
            assert!(Rc::ptr_eq(&good, &first(state)));
        });
        preview.replace(source, cx);
        preview.state(cx, |state| {
            assert_eq!(error_count(state), 2);
            assert!(Rc::ptr_eq(&good, &first(state)));
        });
    }
}
