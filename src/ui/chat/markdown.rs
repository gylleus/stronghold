//! CommonMark blocks and inline styling shared by King and agent conversations.

use eframe::egui::{
    self, Align, Color32, Layout, Margin, Rect, Response, RichText, Shape, Ui, Vec2, pos2, vec2,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag};

use super::tools::{copy_button, mono_text};
use crate::model::NodeId;
use crate::ui::kit;
use crate::ui::tokens::{self, Font, Weight, radius, space, ty};

/// The display name of a node id that names a node; `None` for anything else.
pub type Names<'a> = &'a dyn Fn(&NodeId) -> Option<String>;

/// The marker of an unordered list item.
const BULLET: &str = "•";

/// Whether `s` is an http(s) url with something after the scheme.
pub fn is_web_url(s: &str) -> bool {
    ["http://", "https://"]
        .iter()
        .any(|p| s.len() > p.len() && s.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes()))
}

/// The length of a bare http(s) url starting at `text[i..]`, with trailing punctuation
/// (and unbalanced closing brackets) trimmed off.
fn url_len(text: &str, i: usize) -> Option<usize> {
    if !text.as_bytes()[i].eq_ignore_ascii_case(&b'h') {
        return None;
    }
    let boundary = text[..i]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric());
    if !boundary {
        return None;
    }
    let rest = &text[i..];
    let len = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
        .unwrap_or(rest.len());
    let url = trim_url(&rest[..len]);
    is_web_url(url).then_some(url.len())
}

/// Trims trailing punctuation off a bare url; `)` and `]` only when unbalanced.
pub fn trim_url(url: &str) -> &str {
    let mut url = url;
    while let Some(c) = url.chars().next_back() {
        let strip = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => url.matches('(').count() < url.matches(')').count(),
            ']' => url.matches('[').count() < url.matches(']').count(),
            _ => false,
        };
        if !strip {
            break;
        }
        url = &url[..url.len() - c.len_utf8()];
    }
    url
}

/// Pushes inline code, cutting out any urls in it as code-styled links.
fn push_code(spans: &mut Vec<Span>, code: &str) {
    if crate::file_paths::explicit(code)
        && !code.contains(['\n', '\r'])
        && crate::file_paths::Location::resolve(code, None).is_some()
    {
        spans.push(Span::Link {
            text: code.into(),
            url: code.into(),
            code: true,
        });
        return;
    }
    let mut start = 0;
    let mut i = 0;
    while i < code.len() {
        if let Some(len) = crate::file_paths::path_len(code, i).or_else(|| url_len(code, i)) {
            if start < i {
                spans.push(Span::Code(code[start..i].to_owned()));
            }
            let url = &code[i..i + len];
            spans.push(Span::Link {
                text: url.to_owned(),
                url: url.to_owned(),
                code: true,
            });
            i += len;
            start = i;
            continue;
        }
        i += code[i..].chars().next().map_or(1, char::len_utf8);
    }
    if start < code.len() || code.is_empty() {
        spans.push(Span::Code(code[start..].to_owned()));
    }
}

pub(super) fn looks_like_node(s: &str) -> bool {
    ["term:", "sub:", "dispatch:"]
        .iter()
        .any(|p| s.starts_with(p) && s.len() > p.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
}

/// Pushes `text` as plain (or bold) spans, cutting out node ids and web urls.
pub(super) fn push_plain(spans: &mut Vec<Span>, text: &str, names: Names, bold: bool) {
    push_plain_with_labels(spans, text, names, bold, &[]);
}

fn push_plain_with_labels(
    spans: &mut Vec<Span>,
    text: &str,
    names: Names,
    bold: bool,
    labels: &[(String, NodeId)],
) {
    let wrap = |s: &str| {
        if bold {
            Span::Bold(s.to_owned())
        } else {
            Span::Plain(s.to_owned())
        }
    };
    let mut start = 0;
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < text.len() {
        if let Some(len) = crate::file_paths::path_len(text, i).or_else(|| url_len(text, i)) {
            if start < i {
                spans.push(wrap(&text[start..i]));
            }
            let url = &text[i..i + len];
            spans.push(Span::Link {
                text: url.to_owned(),
                url: url.to_owned(),
                code: false,
            });
            i += len;
            start = i;
            continue;
        }
        let at_boundary = i == 0 || !is_id_char(bytes[i - 1] as char);
        if at_boundary
            && ["term:", "sub:", "dispatch:"]
                .iter()
                .any(|p| text[i..].starts_with(p))
        {
            let len = text[i..]
                .find(|c: char| !is_id_char(c))
                .unwrap_or(text.len() - i);
            let candidate = text[i..i + len].trim_end_matches(['.', ':', '-']);
            let id = NodeId(candidate.to_owned());
            if looks_like_node(candidate)
                && let Some(name) = names(&id)
            {
                if start < i {
                    spans.push(wrap(&text[start..i]));
                }
                spans.push(Span::Node { id, name });
                i += candidate.len();
                start = i;
                continue;
            }
        }
        if let Some((label, id)) = labels.iter().find(|(label, _)| {
            text[i..].starts_with(label)
                && text[..i]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !is_word_char(c))
                && text[i + label.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !is_word_char(c))
        }) {
            if start < i {
                spans.push(wrap(&text[start..i]));
            }
            spans.push(Span::Node {
                id: id.clone(),
                name: label.clone(),
            });
            i += label.len();
            start = i;
            continue;
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    if start < text.len() {
        spans.push(wrap(&text[start..]));
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.')
}

/// Inline text, retaining Stronghold's clickable agent ids and bare web links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Plain(String),
    Bold(String),
    Code(String),
    /// A node of the snapshot, shown by name.
    Node {
        id: NodeId,
        name: String,
    },
    Link {
        text: String,
        url: String,
        code: bool,
    },
    Styled {
        span: Box<Span>,
        bold: bool,
        italic: bool,
        strike: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Vec<Span>),
    Paragraph(Vec<Span>),
    Quote(Vec<Block>),
    List(Vec<(String, Vec<Block>)>),
    Code {
        /// The fence's info string, e.g. `rust`.
        lang: Option<String>,
        text: String,
    },
    Table(Vec<Alignment>, Vec<Vec<Vec<Span>>>),
    Rule,
}

/// An event tree keeps container nesting, including loose lists and quoted code. Inline
/// events are interpreted in their original document so reference links remain resolved.
struct Element<'a> {
    event: Event<'a>,
    children: Vec<Element<'a>>,
}

fn elements<'a>(events: &mut impl Iterator<Item = Event<'a>>) -> Vec<Element<'a>> {
    let mut out = Vec::new();
    while let Some(event) = events.next() {
        if matches!(event, Event::End(_)) {
            break;
        }
        let children = if matches!(event, Event::Start(_)) {
            elements(events)
        } else {
            vec![]
        };
        out.push(Element { event, children });
    }
    out
}

fn document(text: &str) -> Vec<Element<'_>> {
    elements(&mut Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    ))
}

#[cfg(test)]
pub fn parse_blocks(text: &str) -> Vec<Block> {
    blocks(&document(text), &|_| None, &[])
}

fn blocks(nodes: &[Element<'_>], names: Names, labels: &[(String, NodeId)]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut inline = Vec::new();
    for node in nodes {
        let block = match &node.event {
            Event::Start(Tag::Paragraph) => {
                Some(Block::Paragraph(inlines(&node.children, names, labels)))
            }
            Event::Start(Tag::Heading { level, .. }) => Some(Block::Heading(
                *level as u8,
                inlines(&node.children, names, labels),
            )),
            Event::Start(Tag::BlockQuote(_)) => {
                Some(Block::Quote(blocks(&node.children, names, labels)))
            }
            Event::Start(Tag::List(start)) => Some(Block::List(
                node.children
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let marker = start.map_or_else(
                            || BULLET.into(),
                            |n| format!("{}.", n.saturating_add(i as u64)),
                        );
                        (marker, blocks(&item.children, names, labels))
                    })
                    .collect(),
            )),
            Event::Start(Tag::CodeBlock(kind)) => Some(Block::Code {
                lang: match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().map(str::to_owned)
                    }
                    CodeBlockKind::Indented => None,
                },
                text: literal(&node.children).trim_end_matches('\n').into(),
            }),
            Event::Start(Tag::HtmlBlock) => {
                Some(Block::Paragraph(vec![Span::Plain(literal(&node.children))]))
            }
            Event::Start(Tag::Table(alignments)) => Some(Block::Table(
                alignments.clone(),
                node.children
                    .iter()
                    .map(|row| {
                        row.children
                            .iter()
                            .map(|cell| inlines(&cell.children, names, labels))
                            .collect()
                    })
                    .collect(),
            )),
            Event::Rule => Some(Block::Rule),
            _ => None,
        };
        if let Some(block) = block {
            if !inline.is_empty() {
                out.push(Block::Paragraph(inlines(&inline, names, labels)));
                inline.clear();
            }
            out.push(block);
        } else {
            inline.push(node);
        }
    }
    if !inline.is_empty() {
        out.push(Block::Paragraph(inlines(&inline, names, labels)));
    }
    out
}

fn literal(nodes: &[Element<'_>]) -> String {
    let mut text = String::new();
    for node in nodes {
        match &node.event {
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                text.push_str(t)
            }
            Event::SoftBreak | Event::HardBreak => text.push('\n'),
            _ => text.push_str(&literal(&node.children)),
        }
    }
    text
}

#[cfg(test)]
pub fn parse_spans(text: &str, names: Names) -> Vec<Span> {
    inlines(&document(text), names, &[])
}

fn inlines<'a>(
    nodes: &[impl AsRef<Element<'a>>],
    names: Names,
    labels: &[(String, NodeId)],
) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut text_run = String::new();
    for node in nodes {
        let node = node.as_ref();
        if let Event::Text(text) = &node.event {
            text_run.push_str(text);
            continue;
        }
        push_plain_with_labels(&mut spans, &text_run, names, false, labels);
        text_run.clear();
        match &node.event {
            Event::Html(text) | Event::InlineHtml(text) => {
                spans.push(Span::Plain(text.to_string()))
            }
            Event::Code(code) => {
                let id = NodeId(code.to_string());
                if looks_like_node(code)
                    && let Some(name) = names(&id)
                {
                    spans.push(Span::Node { id, name });
                } else {
                    push_code(&mut spans, code);
                }
            }
            Event::Start(Tag::Strong | Tag::Emphasis | Tag::Strikethrough) => {
                let bold = matches!(node.event, Event::Start(Tag::Strong));
                let italic = matches!(node.event, Event::Start(Tag::Emphasis));
                let strike = matches!(node.event, Event::Start(Tag::Strikethrough));
                spans.extend(
                    inlines(&node.children, names, labels)
                        .into_iter()
                        .map(|span| match span {
                            Span::Plain(text) if bold => Span::Bold(text),
                            span => Span::Styled {
                                span: Box::new(span),
                                bold,
                                italic,
                                strike,
                            },
                        }),
                );
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let alt = literal(&node.children);
                let text = format!(
                    "Image: {}",
                    if alt.is_empty() {
                        dest_url.as_ref()
                    } else {
                        &alt
                    }
                );
                if crate::links::resolve(dest_url, None).is_some() {
                    spans.push(Span::Link {
                        text,
                        url: dest_url.to_string(),
                        code: false,
                    });
                } else {
                    spans.push(Span::Plain(text));
                }
            }
            Event::Start(Tag::Link { dest_url, .. })
                if looks_like_node(dest_url) && names(&NodeId(dest_url.to_string())).is_some() =>
            {
                spans.push(Span::Node {
                    id: NodeId(dest_url.to_string()),
                    name: literal(&node.children),
                });
            }
            Event::Start(Tag::Link { dest_url, .. })
                if crate::links::resolve(dest_url, None).is_some() =>
            {
                for span in inlines(&node.children, &|_| None, &[]) {
                    spans.push(link_span(span, dest_url));
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                // Unsupported schemes stay readable and inert.
                spans.push(Span::Plain(format!(
                    "[{}]({dest_url})",
                    literal(&node.children)
                )));
            }
            Event::SoftBreak => spans.push(Span::Plain(" ".into())),
            Event::HardBreak => spans.push(Span::Plain("\n".into())),
            Event::TaskListMarker(done) => {
                spans.push(Span::Plain(if *done { "☑ " } else { "☐ " }.into()))
            }
            _ => spans.extend(inlines(&node.children, names, labels)),
        }
    }
    push_plain_with_labels(&mut spans, &text_run, names, false, labels);
    // The parser may split literal markers/entities across events; keep adjacent text as
    // one widget so words, URLs and node ids still wrap and link as a unit.
    let mut merged = Vec::new();
    for span in spans {
        match (merged.last_mut(), &span) {
            (Some(Span::Plain(a)), Span::Plain(b)) => a.push_str(b),
            _ => merged.push(span),
        }
    }
    merged
}

impl<'a> AsRef<Element<'a>> for Element<'a> {
    fn as_ref(&self) -> &Self {
        self
    }
}

fn link_span(span: Span, url: &str) -> Span {
    match span {
        Span::Styled {
            span,
            bold,
            italic,
            strike,
        } => Span::Styled {
            span: Box::new(link_span(*span, url)),
            bold,
            italic,
            strike,
        },
        Span::Bold(text) => Span::Styled {
            span: Box::new(Span::Link {
                text,
                url: url.into(),
                code: false,
            }),
            bold: true,
            italic: false,
            strike: false,
        },
        Span::Plain(text) | Span::Link { text, .. } => Span::Link {
            text,
            url: url.into(),
            code: false,
        },
        Span::Code(text) => Span::Link {
            text,
            url: url.into(),
            code: true,
        },
        Span::Node { id, .. } => Span::Link {
            text: id.0,
            url: url.into(),
            code: true,
        },
    }
}

/// Parsed once by the file reader, then painted without reparsing on every frame.
#[derive(Debug)]
pub struct PreparedMarkdown(Vec<Block>);

impl PreparedMarkdown {
    pub fn new(text: &str, base: &std::path::Path) -> Self {
        let mut content = blocks(&document(text), &|_| None, &[]);
        resolve_block_links(&mut content, base);
        Self(content)
    }

    pub fn show(&self, ui: &mut Ui) {
        render_blocks(ui, &self.0, &mut None);
    }
}

pub fn markdown(ui: &mut Ui, text: &str, is_node: &dyn Fn(&NodeId) -> bool) -> Option<NodeId> {
    markdown_with_base(ui, text, is_node, None)
}

/// Resolve relative destinations against the sending dwarf's worktree when known.
pub fn markdown_with_base(
    ui: &mut Ui,
    text: &str,
    is_node: &dyn Fn(&NodeId) -> bool,
    base: Option<&std::path::Path>,
) -> Option<NodeId> {
    markdown_with_names(ui, text, &names_from(is_node), base)
}

/// [`Names`] for callers that only know which ids are nodes: a node shows its id.
pub(super) fn names_from(
    is_node: &dyn Fn(&NodeId) -> bool,
) -> impl Fn(&NodeId) -> Option<String> + '_ {
    move |id| is_node(id).then(|| id.0.clone())
}

/// [`markdown_with_base`], node references shown by the name `names` gives them.
pub fn markdown_with_names(
    ui: &mut Ui,
    text: &str,
    names: Names,
    base: Option<&std::path::Path>,
) -> Option<NodeId> {
    markdown_with_labels(ui, text, names, base, &[])
}

/// King replies also recognize unique live dwarf labels in ordinary prose.
pub(super) fn markdown_with_labels(
    ui: &mut Ui,
    text: &str,
    names: Names,
    base: Option<&std::path::Path>,
    labels: &[(String, NodeId)],
) -> Option<NodeId> {
    let mut clicked = None;
    let mut blocks = blocks(&document(text), names, labels);
    if let Some(base) = base {
        resolve_block_links(&mut blocks, base);
    }
    render_blocks(ui, &blocks, &mut clicked);
    clicked
}

fn resolve_block_links(blocks: &mut [Block], base: &std::path::Path) {
    fn spans(content: &mut [Span], base: &std::path::Path) {
        for span in content {
            match span {
                Span::Link { url, .. } => {
                    if let Some(location) = crate::file_paths::Location::resolve(url, Some(base))
                        && let Some(file_url) = location.url()
                    {
                        *url = file_url;
                    }
                }
                Span::Styled { span, .. } => spans(std::slice::from_mut(span.as_mut()), base),
                _ => {}
            }
        }
    }
    for block in blocks {
        match block {
            Block::Heading(_, content) | Block::Paragraph(content) => spans(content, base),
            Block::Quote(children) => resolve_block_links(children, base),
            Block::List(items) => {
                for (_, children) in items {
                    resolve_block_links(children, base);
                }
            }
            Block::Table(_, rows) => {
                for row in rows {
                    for cell in row {
                        spans(cell, base);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Reading text's line height at `size` points.
pub(super) fn line_height(size: f32) -> f32 {
    (size * 1.5).round()
}

/// Space between blocks, and between list items.
const BLOCK_GAP: f32 = space::MD;
pub(super) const ITEM_GAP: f32 = space::XS;
/// Room each side of an inline code chip.
const CHIP_PAD: f32 = 3.0;

/// How a run of spans is set: its size and whether it is strong (headings, table headers).
#[derive(Clone, Copy)]
struct Text {
    size: f32,
    strong: bool,
}

fn render_blocks(ui: &mut Ui, blocks: &[Block], clicked: &mut Option<NodeId>) {
    let t = tokens::of(ui);
    let body = egui::TextStyle::Body.resolve(ui.style()).size;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                ui.add_space(BLOCK_GAP);
            }
            // Equal tables/code/quotes in the same message need distinct widget identities.
            ui.push_id(index, |ui| match block {
                Block::Heading(level, spans) => {
                    let size = body
                        + match level {
                            1 => 6.0,
                            2 => 3.0,
                            3 => 1.0,
                            _ => 0.0,
                        };
                    if index > 0 {
                        ui.add_space(space::XS);
                    }
                    paragraph(ui, spans, Text { size, strong: true }, Align::Min, clicked);
                }
                Block::Paragraph(spans) => paragraph(
                    ui,
                    spans,
                    Text {
                        size: body,
                        strong: false,
                    },
                    Align::Min,
                    clicked,
                ),
                Block::Quote(children) => {
                    let frame = egui::Frame::new()
                        .inner_margin(Margin {
                            left: 14,
                            right: 4,
                            top: 2,
                            bottom: 2,
                        })
                        .show(ui, |ui| {
                            ui.visuals_mut().widgets.noninteractive.fg_stroke.color =
                                t.p.text_secondary;
                            render_blocks(ui, children, clicked)
                        });
                    let rect = frame.response.rect;
                    ui.painter().rect_filled(
                        Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
                        1,
                        t.p.border_strong,
                    );
                }
                Block::List(items) => list(ui, items, body, clicked),
                Block::Code { lang, text } => {
                    code_block(ui, lang.as_deref().unwrap_or("Code"), text)
                }
                Block::Table(alignments, rows) => table(ui, alignments, rows, body, clicked),
                Block::Rule => {
                    ui.add_space(space::XS);
                    kit::hairline(ui);
                    ui.add_space(space::XS);
                }
            });
        }
    });
}

/// Items under a painted bullet or a right-aligned number.
fn list(ui: &mut Ui, items: &[(String, Vec<Block>)], body: f32, clicked: &mut Option<NodeId>) {
    let t = tokens::of(ui);
    let line = line_height(body);
    let font = egui::FontId::proportional(body);
    let widest = items
        .iter()
        .map(|(marker, _)| marker)
        .filter(|marker| *marker != BULLET)
        .max_by_key(|marker| marker.len());
    let marker_width = widest.map_or(18.0, |marker| {
        let width = ui
            .fonts_mut(|f| f.layout_no_wrap(marker.clone(), font.clone(), Color32::WHITE))
            .size()
            .x;
        (width + space::MD).max(18.0)
    });
    for (i, (marker, children)) in items.iter().enumerate() {
        if i > 0 {
            ui.add_space(ITEM_GAP);
        }
        ui.push_id(i, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) =
                    ui.allocate_exact_size(vec2(marker_width, line), egui::Sense::hover());
                if marker == BULLET {
                    ui.painter().circle_filled(
                        pos2(rect.left() + 6.0, rect.center().y),
                        2.5,
                        t.p.text_tertiary,
                    );
                } else {
                    ui.painter().text(
                        pos2(rect.right() - space::SM, rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        marker,
                        font.clone(),
                        t.p.text_tertiary,
                    );
                }
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width());
                    render_blocks(ui, children, clicked);
                });
            });
        });
    }
}

/// A code block: `label` and a copy button over mono text.
pub(super) fn code_block(ui: &mut Ui, label: &str, text: &str) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .fill(t.p.sunken)
        .stroke(t.hairline())
        .corner_radius(radius::MD)
        .inner_margin(Margin {
            left: 12,
            right: 4,
            top: 2,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = space::XXS;
            ui.horizontal(|ui| {
                kit::text_line(ui, label, ty::SMALL, t.p.text_tertiary);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    copy_button(ui, text);
                });
            });
            mono_text(ui, text, ty::MONO, t.p.text);
        });
}

fn table(
    ui: &mut Ui,
    alignments: &[Alignment],
    rows: &[Vec<Vec<Span>>],
    body: f32,
    clicked: &mut Option<NodeId>,
) {
    let t = tokens::of(ui);
    egui::Frame::new()
        .stroke(if t.dark { t.hairline() } else { t.border() })
        .corner_radius(radius::MD)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            let columns = alignments.len().max(1);
            let gap = 14.0;
            let width =
                ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).max(100.0);
            egui::ScrollArea::horizontal()
                .id_salt("table_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::XS;
                    for (r, row) in rows.iter().enumerate() {
                        if r > 0 {
                            kit::hairline(ui);
                        }
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for (c, cell) in row.iter().enumerate() {
                                ui.allocate_ui_with_layout(
                                    vec2(width, line_height(body)),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(width);
                                        let align = match alignments.get(c) {
                                            Some(Alignment::Center) => Align::Center,
                                            Some(Alignment::Right) => Align::Max,
                                            _ => Align::Min,
                                        };
                                        let text = Text {
                                            size: body,
                                            strong: r == 0,
                                        };
                                        paragraph(ui, cell, text, align, clicked);
                                    },
                                );
                            }
                        });
                    }
                });
        });
}

/// Spans as one paragraph of the scope's Body text, without markdown.
pub(super) fn body_paragraph(ui: &mut Ui, spans: &[Span]) {
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let text = Text {
        size,
        strong: false,
    };
    paragraph(ui, spans, text, Align::Min, &mut None);
}

/// Spans flowing as one paragraph, wrapping at the available width.
fn paragraph(ui: &mut Ui, spans: &[Span], text: Text, align: Align, clicked: &mut Option<NodeId>) {
    let line = line_height(text.size);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), line),
        Layout::left_to_right(Align::Center)
            .with_main_wrap(true)
            .with_main_align(align),
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.spacing_mut().interact_size.y = line;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for span in spans {
                span_ui(ui, span, text, Marks::default(), clicked);
            }
        },
    );
}

#[derive(Clone, Copy, Default)]
struct Marks {
    bold: bool,
    italic: bool,
    strike: bool,
}

fn span_ui(ui: &mut Ui, span: &Span, text: Text, marks: Marks, clicked: &mut Option<NodeId>) {
    if let Span::Styled {
        span,
        bold,
        italic,
        strike,
    } = span
    {
        let marks = Marks {
            bold: marks.bold || *bold,
            italic: marks.italic || *italic,
            strike: marks.strike || *strike,
        };
        return span_ui(ui, span, text, marks, clicked);
    }
    let (s, code) = match span {
        Span::Plain(s) | Span::Bold(s) => (s.as_str(), false),
        Span::Code(s) => (s.as_str(), true),
        Span::Link { text, code, .. } => (text.as_str(), *code),
        Span::Node { name, .. } => (name.as_str(), false),
        Span::Styled { .. } => unreachable!(),
    };
    let strong = text.strong || marks.bold || matches!(span, Span::Bold(_));
    let weight = if strong {
        Weight::Semibold
    } else if matches!(span, Span::Node { .. } | Span::Link { code: false, .. }) {
        Weight::Medium
    } else {
        Weight::Regular
    };
    let font = Font {
        size: if code { text.size - 1.5 } else { text.size },
        weight: if code { Weight::Regular } else { weight },
        mono: code,
        line_height: None,
        tracking: 0.0,
    }
    .resolve(ui.ctx());
    let leading = s.chars().take_while(|c| *c == ' ').count();
    if leading > 0 {
        let space = ui.fonts_mut(|fonts| fonts.glyph_width(&font, ' '));
        ui.add_space(space * leading as f32);
    }
    let s = s.trim_start_matches(' ');
    // A space between styled spans is already allocated above. An empty Label's
    // galley starts at x=0, which rewinds egui's wrapping cursor over the prior text.
    if s.is_empty() {
        return;
    }
    let mut rich = RichText::new(s)
        .font(font.clone())
        .line_height(Some(line_height(text.size)));
    if strong {
        rich = rich.strong();
    }
    if marks.italic {
        rich = rich.italics();
    }
    if marks.strike {
        rich = rich.strikethrough();
    }
    // Code that fits a line sits on a rounded chip, painted behind it once it is placed; wider
    // code wraps on a flat background.
    let t = tokens::of(ui);
    let chip = code && {
        // Mono: one glyph's width per character.
        let width = ui.fonts_mut(|f| f.glyph_width(&font, '0')) * s.chars().count() as f32;
        width + 2.0 * CHIP_PAD <= ui.max_rect().width()
    };
    if code && !chip {
        rich = rich.background_color(t.p.active);
    }
    let wrap = ui.style().wrap_mode;
    let slot = chip.then(|| {
        ui.add_space(CHIP_PAD);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.painter().add(Shape::Noop)
    });
    let response = match span {
        Span::Node { id, .. } => {
            let response = node_link(ui, rich, id);
            if response.clicked() {
                *clicked = Some(id.clone());
            }
            response
        }
        Span::Link { url, .. } => link_ui(ui, rich, url),
        _ => ui.add(egui::Label::new(rich)),
    };
    if let Some(slot) = slot {
        ui.add_space(CHIP_PAD);
        ui.style_mut().wrap_mode = wrap;
        let r = response.rect;
        let mut bg = Rect::from_center_size(
            r.center(),
            vec2(
                r.width() + 2.0 * CHIP_PAD,
                (font.size + 6.0).min(r.height()),
            ),
        );
        // A chip that wrapped to a new row starts at the column's edge.
        bg.min.x = bg.min.x.max(ui.max_rect().left());
        ui.painter().set(
            slot,
            egui::epaint::RectShape::filled(bg, radius::XS, t.p.active),
        );
    }
}

/// A node reference: its name as a link; the handle shows on hover.
pub(super) fn node_link(ui: &mut Ui, text: RichText, id: &NodeId) -> Response {
    // Explicit, so a strong (bold) span keeps the link colour.
    ui.link(text.color(ui.visuals().hyperlink_color))
        .on_hover_ui(|ui| {
            ui.label(format!("{} · Select this node", id.as_str()));
        })
}

/// Shared by markdown and literal user messages.
pub(super) fn link_ui(ui: &mut Ui, text: RichText, url: &str) -> Response {
    // Explicit, so a strong (bold) span keeps the link colour.
    let link = text.clone().color(ui.visuals().hyperlink_color);
    match crate::links::resolve(url, None) {
        Some(crate::links::Target::Web(_)) => ui
            .add(egui::Hyperlink::from_label_and_url(link, url))
            .on_hover_text(url),
        Some(crate::links::Target::Local(_)) => {
            let response = ui.link(link).on_hover_text(format!("Open in Files: {url}"));
            if response.clicked()
                && let Some(location) = crate::file_paths::Location::resolve(url, None)
            {
                crate::ui::file_viewer::request_open(ui.ctx(), location);
            }
            response
        }
        None => ui.label(text).on_hover_text(url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Vec<(String, NodeId)> {
        vec![
            ("Sigurd Keyreader".into(), NodeId::terminal("sigurd")),
            ("Sigurd".into(), NodeId::terminal("short")),
            ("Tóva Flint".into(), NodeId::terminal("tova")),
        ]
    }

    fn mention(label: &str, handle: &str) -> Span {
        Span::Node {
            id: NodeId::terminal(handle),
            name: label.into(),
        }
    }

    #[test]
    fn markdown_node_links_keep_the_caption_and_require_a_known_node() {
        for destination in ["term:term_sigurd", "dispatch:d1", "sub:s1:a2"] {
            let id = NodeId(destination.into());
            assert_eq!(
                parse_spans(&format!("[Read **Sigurd**]({destination})"), &|n| {
                    (n == &id).then(|| "Other label".into())
                }),
                vec![Span::Node {
                    id: id.clone(),
                    name: "Read Sigurd".into()
                }]
            );
            let text = format!("[Sigurd Keyreader]({destination})");
            assert_eq!(
                inlines(&document(&text), &|_| None, &labels()),
                vec![Span::Plain(text)]
            );
        }
        for destination in [
            "javascript:alert(1)",
            "data:text/plain,hello",
            "unknown:agent",
        ] {
            let text = format!("[Sigurd Keyreader]({destination})");
            assert_eq!(
                inlines(&document(&text), &|_| Some("known".into()), &labels()),
                vec![Span::Plain(text)]
            );
        }
    }

    #[test]
    fn exact_label_mentions_use_word_boundaries_and_prefer_the_longest_name() {
        assert_eq!(
            inlines(
                &document("Sigurd Keyreader, Sigurd; (Tóva Flint)."),
                &|_| None,
                &labels()
            ),
            vec![
                mention("Sigurd Keyreader", "sigurd"),
                Span::Plain(", ".into()),
                mention("Sigurd", "short"),
                Span::Plain("; (".into()),
                mention("Tóva Flint", "tova"),
                Span::Plain(").".into()),
            ]
        );
        // Use just the full name so a separate, valid shorter name cannot match.
        for text in [
            "sigurd Keyreader",
            "XSigurd Keyreader",
            "Sigurd Keyreaders",
            "_Sigurd Keyreader",
            "Sigurd Keyreader_",
            "éSigurd Keyreader",
            "Sigurd Keyreaderö",
        ] {
            assert_eq!(
                inlines(&document(text), &|_| None, &labels()[..1]),
                vec![Span::Plain(text.into())]
            );
        }
    }

    #[test]
    fn labels_skip_code_and_existing_links_but_work_inside_emphasis() {
        let spans = inlines(
            &document(
                "`Sigurd Keyreader` [Sigurd Keyreader](https://example.com) **Sigurd Keyreader**",
            ),
            &|_| None,
            &labels(),
        );
        assert_eq!(spans[0], Span::Code("Sigurd Keyreader".into()));
        assert!(
            matches!(&spans[2], Span::Link { text, url, .. } if text == "Sigurd Keyreader" && url == "https://example.com")
        );
        assert!(
            matches!(&spans[4], Span::Styled { span, bold: true, .. } if **span == mention("Sigurd Keyreader", "sigurd"))
        );
        let blocks = blocks(
            &document(
                "```text\nSigurd Keyreader\n```\n\n> - Sigurd Keyreader\n\n| Dwarf |\n| --- |\n| Sigurd Keyreader |",
            ),
            &|_| None,
            &labels(),
        );
        assert!(matches!(&blocks[0], Block::Code { text, .. } if text == "Sigurd Keyreader"));
        let Block::Quote(quote) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        let Block::List(items) = &quote[0] else {
            panic!("{quote:?}")
        };
        assert_eq!(
            items[0].1[0],
            Block::Paragraph(vec![mention("Sigurd Keyreader", "sigurd")])
        );
        let Block::Table(_, rows) = &blocks[2] else {
            panic!("{blocks:?}")
        };
        assert_eq!(rows[1][0], vec![mention("Sigurd Keyreader", "sigurd")]);
    }

    #[test]
    fn clicking_markdown_node_links_and_mentions_selects_the_node() {
        for text in ["[Sigurd Keyreader](term:sigurd)", "Sigurd Keyreader"] {
            let clicked = crate::ui::test_util::click_label("Sigurd Keyreader", |ui| {
                let selected = markdown_with_labels(
                    ui,
                    text,
                    &|id| (id == &NodeId::terminal("sigurd")).then(|| "Sigurd Keyreader".into()),
                    None,
                    &labels(),
                );
                assert!(ui.ctx().output(|o| o.commands.is_empty()));
                selected
            });
            assert_eq!(clicked, Some(NodeId::terminal("sigurd")));
        }
    }

    #[test]
    fn local_markdown_destinations_are_links() {
        for destination in [
            "/Users/gylleus/mockups/index.html",
            "~/mockups/index.html",
            "file:///tmp/mockup.html",
            "./mockups/index.html",
            "src/main.rs:42",
            "/tmp/my%20mockup.html",
            "</tmp/my mockup.html>",
        ] {
            let spans = parse_spans(&format!("[mockup]({destination})"), &|_| None);
            assert!(
                matches!(&spans[..], [Span::Link { text, .. }] if text == "mockup"),
                "{destination}: {spans:?}"
            );
        }
    }

    #[test]
    fn clicking_a_missing_local_link_requests_the_viewer_without_opening_a_browser() {
        let path = std::path::PathBuf::from("/missing/report.html");
        let message = format!("Open the [report]({}).", path.display());
        let target = crate::ui::test_util::click_label("report", |ui| {
            markdown(ui, &message, &|_| false);
            assert!(ui.ctx().output(|o| o.commands.is_empty()));
            crate::ui::file_viewer::take_request(ui.ctx())
        });
        assert_eq!(
            target,
            Some(crate::file_paths::Location { path, line: None })
        );
    }

    #[test]
    fn relative_links_in_nested_markdown_resolve_against_the_worktree() {
        let mut blocks = parse_blocks(
            "> - [**source**](src/main.rs:42)\n\n| file |\n| --- |\n| [mockup](my%20mockup.html) |\n\n[web](https://example.com/a%20b)",
        );
        resolve_block_links(&mut blocks, std::path::Path::new("/worktree"));
        let Block::Quote(quote) = &blocks[0] else {
            panic!("{blocks:?}")
        };
        let Block::List(items) = &quote[0] else {
            panic!("{quote:?}")
        };
        let Block::Paragraph(spans) = &items[0].1[0] else {
            panic!("{items:?}")
        };
        assert!(
            matches!(&spans[0], Span::Styled { span, .. } if matches!(span.as_ref(), Span::Link {url, ..} if url == "file:///worktree/src/main.rs#L42"))
        );
        let Block::Table(_, rows) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert!(
            matches!(&rows[1][0][0], Span::Link { url, .. } if url == "file:///worktree/my%20mockup.html")
        );
        assert!(
            matches!(&blocks[2], Block::Paragraph(spans) if matches!(&spans[0], Span::Link { url, .. } if url == "https://example.com/a%20b"))
        );
    }

    #[test]
    fn nested_quotes_lists_and_loose_continuations_keep_their_structure() {
        let blocks = parse_blocks(
            "> first\n>\n> > nested\n>\n> 3. parent\n>    continuation\n>    - child\n>\n>    second paragraph",
        );
        let Block::Quote(quote) = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            quote[0],
            Block::Paragraph(vec![Span::Plain("first".into())])
        );
        assert!(matches!(&quote[1], Block::Quote(inner) if inner.len() == 1));
        let Block::List(items) = &quote[2] else {
            panic!("{quote:?}")
        };
        assert_eq!(items[0].0, "3.");
        assert_eq!(
            items[0].1[0],
            Block::Paragraph(vec![Span::Plain("parent continuation".into())])
        );
        assert!(matches!(&items[0].1[1], Block::List(children) if children[0].0 == "•"));
        assert_eq!(
            items[0].1[2],
            Block::Paragraph(vec![Span::Plain("second paragraph".into())])
        );
    }

    #[test]
    fn tables_require_delimiters_keep_escaped_pipes_and_alignment() {
        let blocks = parse_blocks("Left | Right\n:--- | ---:\n`a\\|b` | **value**");
        let Block::Table(align, rows) = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(align, &[Alignment::Left, Alignment::Right]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][0], vec![Span::Code("a|b".into())]);
        assert_eq!(rows[1][1], vec![Span::Bold("value".into())]);
        assert!(matches!(
            &parse_blocks("| ordinary prose |\n\nNext")[0],
            Block::Paragraph(_)
        ));
    }

    #[test]
    fn fences_headings_rules_and_hard_breaks_follow_commonmark() {
        let blocks = parse_blocks(
            "Title\n=====\n\n###### Small\n\n#not-heading\n\n* * *\n\n~~~~rust\n> literal\n```\n~~~~\n\n    indented\n\nline  \nbreak",
        );
        assert!(matches!(&blocks[0], Block::Heading(1, _)));
        assert!(matches!(&blocks[1], Block::Heading(6, _)));
        assert_eq!(
            blocks[2],
            Block::Paragraph(vec![Span::Plain("#not-heading".into())])
        );
        assert_eq!(blocks[3], Block::Rule);
        assert_eq!(
            blocks[4],
            Block::Code {
                lang: Some("rust".into()),
                text: "> literal\n```".into()
            }
        );
        assert_eq!(
            blocks[5],
            Block::Code {
                lang: None,
                text: "indented".into()
            }
        );
        assert_eq!(
            blocks[6],
            Block::Paragraph(vec![Span::Plain("line\nbreak".into())])
        );
        assert_eq!(
            parse_blocks("```rust\nunclosed"),
            vec![Block::Code {
                lang: Some("rust".into()),
                text: "unclosed".into()
            }]
        );
    }

    #[test]
    fn emphasis_code_escapes_and_reference_links_survive_parsing() {
        let spans = parse_spans(
            "***both*** __bold__ _italic_ ``a ` b`` \\*literal\\*",
            &|_| None,
        );
        assert!(
            matches!(&spans[0], Span::Styled { italic: true, span, .. } if matches!(span.as_ref(), Span::Bold(text) if text == "both"))
        );
        assert!(spans.contains(&Span::Bold("bold".into())));
        assert!(spans.contains(&Span::Code("a ` b".into())));
        assert!(matches!(spans.last(), Some(Span::Plain(text)) if text.ends_with("*literal*")));
        let blocks = parse_blocks("[**docs**][d]\n\n[d]: https://example.com/a_(b)");
        assert!(
            matches!(&blocks[0], Block::Paragraph(spans) if matches!(&spans[0], Span::Styled { bold: true, span, .. } if matches!(span.as_ref(), Span::Link {url, ..} if url == "https://example.com/a_(b)")))
        );
    }

    #[test]
    fn table_headers_are_visible_and_do_not_overlap_wrapped_body_rows() {
        let ctx = egui::Context::default();
        let text = "| Header | Result |\n| --- | --- |\n| Body | a very long cell that needs several lines to fit |\n| End | done |";
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    markdown(ui, text, &|_| false);
                },
            );
            let bounds = |label: &str| {
                output.shapes.iter().find_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape
                        && text.galley.text() == label
                    {
                        let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                        assert!(
                            shape.clip_rect.expand(1.0).contains_rect(rect),
                            "clipped {label}: {rect:?} in {:?}",
                            shape.clip_rect
                        );
                        Some(rect)
                    } else {
                        None
                    }
                })
            };
            let header = bounds("Header").unwrap();
            let body = bounds("Body").unwrap();
            let wrapped = bounds("a very long cell that needs several lines to fit").unwrap();
            let end = bounds("End").unwrap();
            assert!(header.bottom() <= body.top());
            assert!(wrapped.bottom() <= end.top());
            output.textures_delta.clear();
        }
    }

    #[test]
    fn narrow_chat_keeps_long_text_code_quotes_and_lists_inside_the_pane() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let text = format!(
            "# Heading\n\n> {}\n\n- **bold** {}\n  - `nested`\n\n```\n{}\n```",
            "longword".repeat(30),
            "longword".repeat(30),
            "code".repeat(60)
        );
        let mut right = 0.0_f32;
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 1600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    markdown(ui, &text, &|_| false);
                    right = ui.min_rect().right();
                },
            );
            output.textures_delta.clear();
        }
        assert!(right <= 301.0, "content expanded to {right}");
    }
}

#[cfg(test)]
mod layout_tests;
