//! The body of a forum-post notification. Port of `NotificationInfo.tsx`: only the post
//! itself is shown, without the author picture and the Moodle links under the message.
//!
//! Slint has no HTML view, so the post becomes blocks: styled text (written as the
//! Markdown that Slint's `StyledText` reads) and pictures.

use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

use scraper::{ElementRef, Html, Node, Selector};
use slint::StyledText;

/// The post block: WeBeep's class, then the one in the stock Moodle template.
static POST: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse(".forum-post, .forumpost").expect("static selector"));

/// Invisible, and neither space nor punctuation: keeps Markdown delimiters working next
/// to any character.
const SEPARATOR: char = '\u{200b}';
/// Slint reserves this character for its own interpolation.
const RESERVED: char = '\u{e541}';
const NBSP: char = '\u{a0}';

/// A piece of the post, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Text {
        markdown: String,
        /// The same text without any styling.
        plain: String,
    },
    Image {
        source: String,
        alt: String,
        /// Where the picture leads when it is inside a link.
        link: Option<String>,
    },
}

/// Turns the Markdown of a text block into what `StyledText` displays.
#[must_use]
pub fn styled(markdown: &str, plain: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|error| {
        tracing::warn!(%error, "message shown without styles");
        StyledText::from_plain_text(plain)
    })
}

/// Turns the HTML of a notification into the blocks shown in its dialog.
///
/// The breadcrumb and the unsubscribe footer around the post are left out. A message
/// without a post block is rendered whole.
#[must_use]
pub fn post_blocks(html: &str) -> Vec<Block> {
    let document = Html::parse_document(html);
    let mut builder = Builder::default();
    match document.select(&POST).next() {
        Some(post) => builder.element(post, Scope::Post),
        None => builder.element(document.root_element(), Scope::Message),
    }
    builder.flush_text();
    builder.blocks
}

/// Where the element being rendered sits, which decides what gets left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// A message with no post block: nothing Moodle-specific is removed.
    Message,
    Post,
    PostHeader,
    /// Inside the message itself, where tables hold data rather than layout.
    Content,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: Option<[u8; 3]>,
    link: Option<Arc<str>>,
}

#[derive(Debug)]
struct Run {
    style: Style,
    text: String,
}

/// Collects styled runs, collapsing whitespace the way a browser does.
#[derive(Debug, Default)]
struct Builder {
    blocks: Vec<Block>,
    lines: Vec<Vec<Run>>,
    line: Vec<Run>,
    /// Line breaks owed before the next visible character.
    breaks: usize,
    space: bool,
    preformatted: bool,
    style: Style,
    /// One entry per open list: the number of the next item, or `None` for bullets.
    lists: Vec<Option<usize>>,
}

impl Builder {
    fn element(&mut self, element: ElementRef<'_>, scope: Scope) {
        let value = element.value();
        let tag = value.name();
        let has_class = |name: &str| value.classes().any(|c| c == name);

        if matches!(tag, "head" | "script" | "style" | "template") {
            return;
        }
        let removed = match scope {
            Scope::Message => false,
            Scope::Post | Scope::Content => has_class("link") || has_class("commands"),
            Scope::PostHeader => has_class("link") || has_class("commands") || has_class("picture"),
        };
        if removed {
            return;
        }
        // only cells below the message's own cell are data columns
        let in_message = scope == Scope::Content;
        let scope = match scope {
            Scope::Post if has_class("header") => Scope::PostHeader,
            Scope::Post if has_class("content") => Scope::Content,
            other => other,
        };

        match tag {
            "br" => self.breaks = (self.breaks + 1).min(2),
            "img" => return self.image(element),
            _ => {}
        }

        // 2 leaves an empty line around the element, 1 only starts a new line.
        let cell = matches!(tag, "td" | "th");
        let margin = match tag {
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" => 2,
            "ul" | "ol" if self.lists.is_empty() => 2,
            "div" | "li" | "ul" | "ol" | "table" | "tr" => 1,
            _ if cell && !in_message => 1,
            _ => 0,
        };
        self.margin(margin);

        let outer_style = self.style.clone();
        let outer_preformatted = self.preformatted;
        self.apply_style(element, has_class("subject"));
        self.preformatted |= tag == "pre";
        match tag {
            "ul" => self.lists.push(None),
            "ol" => {
                let start = value.attr("start").and_then(|s| s.parse().ok());
                self.lists.push(Some(start.unwrap_or(1)));
            }
            "li" => self.bullet(),
            _ => {}
        }
        let follows_cell = cell
            && element
                .prev_siblings()
                .filter_map(ElementRef::wrap)
                .any(|e| matches!(e.value().name(), "td" | "th"));
        if in_message && follows_cell {
            self.space = true;
            self.text("| ");
        }

        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.text(text),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.element(child, scope);
                    }
                }
                _ => {}
            }
        }

        if matches!(tag, "ul" | "ol") {
            self.lists.pop();
        }
        self.style = outer_style;
        self.preformatted = outer_preformatted;
        self.margin(margin);
    }

    /// Adds what the tag and its inline CSS say to the current style.
    fn apply_style(&mut self, element: ElementRef<'_>, subject: bool) {
        let value = element.value();
        let style = &mut self.style;
        match value.name() {
            "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.bold = true,
            "i" | "em" | "cite" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "strike" | "del" => style.strike = true,
            "a" => style.link = value.attr("href").and_then(web_link).or(style.link.take()),
            "font" => style.color = value.attr("color").and_then(color).or(style.color),
            _ => {}
        }
        style.bold |= subject;
        for declaration in value.attr("style").unwrap_or_default().split(';') {
            let Some((property, setting)) = declaration.split_once(':') else {
                continue;
            };
            let setting = setting.trim().to_ascii_lowercase();
            match property.trim().to_ascii_lowercase().as_str() {
                "color" => style.color = color(&setting).or(style.color),
                "font-weight" => style.bold |= matches!(&*setting, "bold" | "700" | "800" | "900"),
                "font-style" => style.italic |= setting == "italic",
                "text-decoration" => {
                    style.underline |= setting.contains("underline");
                    style.strike |= setting.contains("line-through");
                }
                _ => {}
            }
        }
    }

    fn image(&mut self, element: ElementRef<'_>) {
        let value = element.value();
        let alt = value.attr("alt").unwrap_or_default().trim();
        let has_class = |name: &str| value.classes().any(|c| c == name);
        if has_class("emoticon") {
            return self.text(alt);
        }
        // file-type icons sit next to a link that already names the file
        if has_class("icon") {
            return;
        }
        let source = value
            .attr("src")
            .and_then(web_link)
            .filter(|s| s.starts_with("http"));
        let Some(source) = source else {
            return self.text(alt);
        };
        self.flush_text();
        self.blocks.push(Block::Image {
            source: source.to_string(),
            alt: if alt.is_empty() { "Immagine" } else { alt }.to_owned(),
            link: self.style.link.as_deref().map(str::to_owned),
        });
    }

    fn bullet(&mut self) {
        let depth = self.lists.len().saturating_sub(1);
        let marker = match self.lists.last_mut() {
            Some(Some(number)) => {
                let marker = format!("{number}. ");
                *number += 1;
                marker
            }
            _ => "• ".to_owned(),
        };
        for _ in 0..depth * 4 {
            self.push(NBSP);
        }
        self.text(&marker);
    }

    fn margin(&mut self, lines: usize) {
        self.breaks = self.breaks.max(lines);
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if self.preformatted {
                match c {
                    '\n' => self.breaks = (self.breaks + 1).min(2),
                    ' ' | '\t' => self.push(NBSP),
                    _ => self.push(c),
                }
            } else if c.is_ascii_whitespace() {
                self.space = true;
            } else {
                self.push(c);
            }
        }
    }

    fn push(&mut self, c: char) {
        if c == RESERVED || c.is_control() {
            return;
        }
        let started = !self.line.is_empty() || !self.lines.is_empty();
        if self.breaks > 0 && started {
            self.lines.push(std::mem::take(&mut self.line));
            for _ in 1..self.breaks {
                self.lines.push(Vec::new());
            }
        } else if self.space
            && let Some(last) = self.line.last()
        {
            // a space between two styles has neither, but stays part of their link
            let style = if last.style == self.style {
                self.style.clone()
            } else {
                Style {
                    link: self
                        .style
                        .link
                        .clone()
                        .filter(|link| last.style.link.as_ref() == Some(link)),
                    ..Style::default()
                }
            };
            self.append(style, ' ');
        }
        self.breaks = 0;
        self.space = false;
        self.append(self.style.clone(), c);
    }

    fn append(&mut self, style: Style, c: char) {
        match self.line.last_mut() {
            Some(run) if run.style == style => run.text.push(c),
            _ => self.line.push(Run {
                style,
                text: c.into(),
            }),
        }
    }

    /// Ends the current text block, keeping at most one empty line between paragraphs.
    fn flush_text(&mut self) {
        let mut lines = std::mem::take(&mut self.lines);
        lines.push(std::mem::take(&mut self.line));
        self.breaks = 0;
        self.space = false;

        let blank = |line: &Vec<Run>| line.iter().all(|r| r.text.chars().all(char::is_whitespace));
        for line in &mut lines {
            while let Some(run) = line.last_mut() {
                run.text.truncate(run.text.trim_end().len());
                if !run.text.is_empty() {
                    break;
                }
                line.pop();
            }
        }
        lines.dedup_by(|a, b| blank(a) && blank(b));
        while lines.last().is_some_and(blank) {
            lines.pop();
        }
        let first = lines.iter().position(|l| !blank(l)).unwrap_or(lines.len());
        lines.drain(..first);
        if lines.is_empty() {
            return;
        }

        // Markdown drops empty lines, so an empty line is written as a non-breaking space.
        let markdown: Vec<String> = lines
            .iter()
            .map(|line| {
                if line.is_empty() {
                    NBSP.into()
                } else {
                    markdown_line(line)
                }
            })
            .collect();
        let plain: Vec<String> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .flat_map(|run| run.text.chars())
                    .map(|c| if c == NBSP { ' ' } else { c })
                    .collect()
            })
            .collect();
        self.blocks.push(Block::Text {
            markdown: markdown.join("\n"),
            plain: plain.join("\n"),
        });
    }
}

fn markdown_line(line: &[Run]) -> String {
    let mut out = String::new();
    for group in line.chunk_by(|a, b| a.style.link == b.style.link) {
        let link = group.first().and_then(|run| run.style.link.as_deref());
        if link.is_some() {
            out.push('[');
        }
        for run in group {
            markdown_run(&mut out, run);
        }
        if let Some(url) = link {
            // `&` would otherwise start an entity
            let _ = write!(out, "](<{}>)", url.replace('&', "&amp;"));
        }
    }
    out
}

fn markdown_run(out: &mut String, run: &Run) {
    let style = &run.style;
    let mut tags: Vec<(String, &str)> = Vec::new();
    if let Some([r, g, b]) = style.color {
        tags.push((
            format!("<font color=\"#{r:02x}{g:02x}{b:02x}\">"),
            "</font>",
        ));
    }
    for (on, open, close) in [
        (style.underline, "<u>", "</u>"),
        (style.strike, "~~", "~~"),
        (style.bold, "**", "**"),
        (style.italic, "*", "*"),
    ] {
        if on {
            tags.push((open.to_owned(), close));
        }
    }

    for (open, _) in &tags {
        out.push(SEPARATOR);
        out.push_str(open);
    }
    if !tags.is_empty() {
        out.push(SEPARATOR);
    }
    for c in run.text.chars() {
        // every ASCII punctuation mark may be escaped, so none is read as Markdown
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    for (_, close) in tags.iter().rev() {
        out.push(SEPARATOR);
        out.push_str(close);
    }
    if !tags.is_empty() {
        out.push(SEPARATOR);
    }
}

/// An absolute web or mail link, in a form safe to write between `<` and `>`.
fn web_link(href: &str) -> Option<Arc<str>> {
    let url = url::Url::parse(href.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return None;
    }
    let url = url
        .as_str()
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('\\', "%5C")
        .replace(' ', "%20");
    Some(url.into())
}

/// A CSS colour, unless it is black, white or grey: those are the default text colour of
/// pasted documents and would vanish in one of the two themes.
fn color(value: &str) -> Option<[u8; 3]> {
    let value = value.trim().to_ascii_lowercase();
    let rgb = if let Some(hex) = value.strip_prefix('#') {
        let number = u32::from_str_radix(hex, 16).ok()?;
        let [_, r, g, b] = number.to_be_bytes();
        match hex.len() {
            6 => [r, g, b],
            3 => [(number >> 8) as u8, (number >> 4) as u8, number as u8].map(|n| (n & 0xf) * 17),
            _ => return None,
        }
    } else if let Some(list) = value.strip_prefix("rgb(") {
        let mut parts = list.trim_end_matches(')').split(',').map(str::trim);
        let mut next = || parts.next()?.parse().ok();
        [next()?, next()?, next()?]
    } else {
        match value.as_str() {
            "red" => [0xff, 0, 0],
            "green" => [0, 0x80, 0],
            "blue" => [0, 0, 0xff],
            "orange" => [0xff, 0xa5, 0],
            "purple" => [0x80, 0, 0x80],
            _ => return None,
        }
    };
    let spread = rgb.iter().max()? - rgb.iter().min()?;
    (spread >= 48).then_some(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The only block of a post without pictures: its Markdown, checked to be readable by
    /// Slint, and its plain text.
    fn text(html: &str) -> (String, String) {
        match post_blocks(html).as_slice() {
            [Block::Text { markdown, plain }] => {
                if let Err(error) = StyledText::from_markdown(markdown) {
                    panic!("{error}: {markdown:?}");
                }
                (markdown.clone(), plain.clone())
            }
            other => panic!("expected one text block, got {other:?}"),
        }
    }

    /// The layout of Moodle's `forum_post_email_htmlemail_body` template.
    fn email(post_class: &str) -> String {
        format!(
            r##"
            <div class="navbar">
                <a href="#">000000 - CORSO</a>
                &raquo;
                <a href="#">Forum</a> &raquo; <a href="#">Annunci</a>
            </div>
            <table class="{post_class}">
                <tr class="header">
                    <td class="picture left"><span class="userinitials">MR</span></td>
                    <td class="topic starter">
                        <div class="subject">
                            Lezione online
                        </div>
                        <div class="author">
                            di <a href="https://webeep.polimi.it/user/view.php?id=1&amp;course=2">Mario Rossi</a> - luned&igrave;
                        </div>
                    </td>
                </tr>
                <tr>
                    <td class="left side">&nbsp;</td>
                    <td class="content">
                        <p>Cari studenti,</p>
                        <p>la lezione si svolger&agrave;
                           <strong>online</strong>.</p>
                        <p>&nbsp;</p>
                        <p>saluti<br>Mario</p>
                        <div class="commands"><a href="#">Rispondi</a></div>
                        <div class="link">
                            <a href="#">Visualizza questo intervento nel contesto</a>
                        </div>
                    </td>
                </tr>
            </table>
            <hr>
            <div class="mdl-align">
                <a href="#">Modifica preferenze e-mail di riepilogo</a>
            </div>
        "##
        )
    }

    #[test]
    fn only_the_post_is_shown() {
        for class in ["forum-post", "forumpost"] {
            let (markdown, plain) = text(&email(class));
            assert_eq!(
                plain,
                "Lezione online\ndi Mario Rossi - lunedì\n\n\
                 Cari studenti,\n\nla lezione si svolgerà online.\n\nsaluti\nMario"
            );
            assert!(markdown.contains(
                "[Mario Rossi](<https://webeep.polimi.it/user/view.php?id=1&amp;course=2>)"
            ));
        }
    }

    #[test]
    fn links_are_kept_and_other_schemes_are_not() {
        let (markdown, _) = text(
            r#"<a href="https://polimi.webex.com/meet/a b">aula <b>Webex</b></a>,
               <a href="mailto:prof@polimi.it">mail</a>, <a href="javascript:x()">no</a>"#,
        );
        assert!(markdown.starts_with("[aula "));
        assert!(markdown.contains("](<https://polimi.webex.com/meet/a%20b>)"));
        assert!(markdown.contains("[mail](<mailto:prof@polimi.it>)"));
        assert!(!markdown.contains("javascript"));
    }

    #[test]
    fn message_text_is_never_read_as_markup() {
        for line in [
            "# 1. *a* _b_ [c](d) <e> &amp; ~~f~~ `g`",
            "- not a list",
            "1) nor this",
            "---",
            "===",
            "> no quote",
            "![x](y) | a | b |",
            r"back\slash <script>",
        ] {
            let escaped = line.replace('&', "&amp;").replace('<', "&lt;");
            let (markdown, plain) = text(&escaped);
            assert_eq!(plain, line);
            assert_eq!(
                StyledText::from_markdown(&markdown).unwrap(),
                StyledText::from_plain_text(line)
            );
        }
    }

    #[test]
    fn styles_apply_next_to_any_character() {
        let (markdown, plain) = text(
            r#"a<b>(x)</b>b<i> y </i>c<b><i>.z.</i></b><b>1</b><b><u>2</u></b><s>3</s>
               <u>4</u><br><u>5</u> <span style="color: rgb(255, 0, 0)">rosso</span>
               <span style="color:#000000">nero</span>"#,
        );
        assert_eq!(plain, "a(x)b y c.z.123 4\n5 rosso nero");
        let shown = format!("{:?}", StyledText::from_markdown(&markdown).unwrap());
        // every delimiter became a style: none is left in the text
        assert!(!shown.contains('*') && !shown.contains('~') && !shown.contains("<u>"));
        assert!(markdown.contains("#ff0000") && !markdown.contains("#000000"));
    }

    #[test]
    fn a_message_without_a_post_block_is_kept_whole() {
        let (_, plain) = text(
            r#"<style>p{}</style><div class="link">Ciao &amp; benvenuti<br/>riga 2</div>
               <p>&#232; tutto</p><script>x()</script>"#,
        );
        assert_eq!(plain, "Ciao & benvenuti\nriga 2\n\nè tutto");
    }

    #[test]
    fn lists_tables_and_preformatted_text_keep_their_shape() {
        let (_, plain) = text(
            "<ul>\n <li>uno<ol><li>a</li><li>b</li></ol></li>\n <li>due</li>\n</ul>\
             <pre>x\n  y</pre>",
        );
        assert_eq!(plain, "• uno\n    1. a\n    2. b\n• due\n\nx\n  y");
        let (_, plain) = text(
            r#"<table class="forumpost"><tr><td class="content">
               <table><tr><td>lun</td><td>8:30</td></tr></table></td></tr></table>"#,
        );
        assert_eq!(plain, "lun | 8:30");
    }

    #[test]
    fn pictures_split_the_text() {
        let blocks = post_blocks(
            r#"<p>prima</p><a href="https://x.it/p"><img src="https://x.it/a.png" alt="mappa"></a>
               <img class="icon" src="https://x.it/pdf.svg"><p>dopo <img class="icon emoticon" alt=":)"></p>"#,
        );
        assert!(matches!(&blocks[0], Block::Text { plain, .. } if plain == "prima"));
        assert_eq!(
            blocks[1],
            Block::Image {
                source: "https://x.it/a.png".into(),
                alt: "mappa".into(),
                link: Some("https://x.it/p".into()),
            }
        );
        assert!(matches!(&blocks[2], Block::Text { plain, .. } if plain == "dopo :)"));
    }
}
