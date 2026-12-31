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

/// What a changelog says below the heading for one version.
pub fn section<'a>(changelog: &'a str, version: &str) -> &'a str {
    let is_start = |line: &str| {
        let name = line.strip_prefix("## ").unwrap_or_default();
        name.trim_matches(['[', ']', ' '])
            .split([' ', ']'])
            .next()
            .is_some_and(|name| name == version)
    };
    let mut at = 0;
    let mut start = None;
    for line in changelog.split_inclusive('\n') {
        let next = at + line.len();
        match start {
            None if is_start(line.trim_end()) => start = Some(next),
            Some(start) if line.starts_with("## ") => return changelog[start..at].trim(),
            _ => {}
        }
        at = next;
    }
    start.map_or("", |start| changelog[start..].trim())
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

    #[test]
    fn finds_one_version() {
        let changelog = "# Changelog\n\nText\n\n## 0.3.0 (2027-01-02)\n\n### New\n- One\n\n\
                         ## [0.2.0] - 2026-12-29\n- Two\n\n## 0.1.0\n- Three\n";
        assert_eq!(section(changelog, "0.3.0"), "### New\n- One");
        assert_eq!(section(changelog, "0.2.0"), "- Two");
        assert_eq!(section(changelog, "0.1.0"), "- Three");
        assert_eq!(section(changelog, "0.1"), "");
        assert_eq!(section("", "0.1.0"), "");
    }
}
