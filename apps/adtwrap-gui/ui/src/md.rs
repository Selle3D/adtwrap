//! Markdown to HTML for NOTES.md and the generated documents. Raw HTML in the source is
//! shown as text, never interpreted, so a document cannot inject markup into the window.
//! Comments (`<!-- … -->`, the hints in NOTES.md) are left out, as any Markdown viewer does.

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};

fn is_comment(t: &str) -> bool {
    let t = t.trim();
    t.starts_with("<!--") && t.ends_with("-->")
}

pub fn to_html(src: &str) -> String {
    let mut events: Vec<Event> = Vec::new();
    // The lines of the HTML block being read; a block can hold a comment over several lines.
    let mut block: Option<String> = None;
    for e in Parser::new_ext(src, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match e {
            Event::Start(Tag::HtmlBlock) => block = Some(String::new()),
            Event::End(TagEnd::HtmlBlock) => {
                if let Some(t) = block.take().filter(|t| !is_comment(t)) {
                    events.push(Event::Start(Tag::Paragraph));
                    events.push(Event::Text(CowStr::from(t)));
                    events.push(Event::End(TagEnd::Paragraph));
                }
            }
            Event::Html(t) if block.is_some() => block.as_mut().unwrap().push_str(&t),
            Event::InlineHtml(t) if is_comment(&t) => {}
            Event::Html(t) | Event::InlineHtml(t) => events.push(Event::Text(t)),
            other => events.push(other),
        }
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    out
}

#[cfg(test)]
mod tests {
    use super::to_html;

    #[test]
    fn comments_are_left_out() {
        let h = to_html(
            "## Prerequisites\n\n<!-- What must be\non the computer first -->\n\nText <!-- hint --> here",
        );
        assert!(!h.contains("&lt;!--"), "{h}");
        assert!(!h.contains("What must be"), "{h}");
        assert!(h.contains("Text  here"), "{h}");
    }

    #[test]
    fn other_html_is_shown_as_text() {
        let h = to_html("<script>alert(1)</script>\n\nA <b>bold</b> word");
        assert!(!h.contains("<script>"), "{h}");
        assert!(h.contains("&lt;script&gt;"), "{h}");
        assert!(h.contains("&lt;b&gt;bold&lt;/b&gt;"), "{h}");
    }
}
