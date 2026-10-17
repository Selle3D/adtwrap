//! Markdown to HTML for NOTES.md and the generated documents. Raw HTML in the source is
//! shown as text, never interpreted, so a document cannot inject markup into the window.

use pulldown_cmark::{Event, Options, Parser, html};

pub fn to_html(src: &str) -> String {
    let parser = Parser::new_ext(src, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH).map(
        |e| match e {
            Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
            other => other,
        },
    );
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}
