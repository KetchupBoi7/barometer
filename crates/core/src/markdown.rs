//! Release notes come as Markdown. This keeps what they say and drops the
//! signs, for a window that shows plain lines.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Point,
    Text,
}

pub fn lines(markdown: &str) -> Vec<(Kind, String)> {
    let mut lines: Vec<(Kind, String)> = Vec::new();
    let mut open = false;
    for line in markdown.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("```") || line.starts_with("<!--") {
            open = false;
            continue;
        }
        let heading = line.trim_start_matches('#');
        let point = ["- ", "* ", "+ "]
            .iter()
            .find_map(|sign| line.strip_prefix(sign));
        let (kind, text) = if heading.len() < line.len() {
            (Kind::Heading, heading.trim())
        } else if let Some(point) = point {
            (Kind::Point, point.trim())
        } else {
            (Kind::Text, line)
        };
        let text = plain(text);
        match lines.last_mut() {
            // A long line may have been broken anywhere.
            Some((_, last)) if open && kind == Kind::Text => {
                last.push(' ');
                last.push_str(&text);
            }
            _ => lines.push((kind, text)),
        }
        open = kind != Kind::Heading;
    }
    lines
}

/// Without marks for emphasis, code and links.
fn plain(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '[' {
            let link = rest[1..]
                .split_once("](")
                .and_then(|(name, after)| Some((name, after.split_once(')')?.1)));
            if let Some((name, after)) = link {
                result += &plain(name);
                rest = after;
                continue;
            }
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '*' | '`' => {}
            c => result.push(c),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_the_notes_say() {
        let notes = "## New\n- **Fast** [updates](https://a/b) and `code`\n  on two lines\n\
                     - Next\n\nA text\nin two lines.\n\n```\nx\n```\n### End [open";
        let expected = [
            (Kind::Heading, "New"),
            (Kind::Point, "Fast updates and code on two lines"),
            (Kind::Point, "Next"),
            (Kind::Text, "A text in two lines."),
            (Kind::Text, "x"),
            (Kind::Heading, "End [open"),
        ];
        let expected = expected.map(|(kind, text)| (kind, text.to_owned()));
        assert_eq!(lines(notes), expected);
        assert!(lines("").is_empty());
    }
}
