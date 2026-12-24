//! Colors the lists and the texts.

use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};

use crate::git::{Commit, Entry, File, Kind, LONGEST, Ref, ago};
use crate::work::short;

pub fn span(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

pub fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::new().dim())
}

pub fn plain(text: &str) -> Vec<Line<'static>> {
    text.lines().map(|l| Line::from(l.to_owned())).collect()
}

/// Colors the diff of a file. Git does it for whole commits.
pub fn colored(diff: &str) -> Vec<Line<'static>> {
    let mut top = true;
    let line = |line: &str| {
        let text = line.trim_end_matches('\r').replace('\t', "    ");
        let color = match line.chars().next() {
            Some('@') => {
                top = false;
                Color::Cyan
            }
            _ if top => return Line::from(Span::styled(text, Style::new().bold())),
            Some('+') => Color::Green,
            Some('-') => Color::Red,
            _ => return Line::from(text),
        };
        Line::from(span(text, color))
    };
    diff.split_terminator('\n').map(line).collect()
}

/// Shortens a text that is too long to show.
pub fn limit(mut text: String) -> String {
    if text.len() > LONGEST {
        let end = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i));
        text.truncate(end.unwrap_or(0));
        text += "\nThe rest is too long to show.\n";
    }
    text
}

pub fn file_row(file: &File) -> Line<'static> {
    let show = |c: char| if c == '.' { ' ' } else { c };
    let staged = if file.conflict || file.is_new() {
        Color::Red
    } else {
        Color::Green
    };
    let name = match &file.from {
        Some(from) => format!("{from} -> {}", file.path),
        None => file.path.clone(),
    };
    let color = match (file.conflict, file.has_staged(), file.has_unstaged()) {
        (true, ..) => Color::Red,
        (_, true, false) => Color::Green,
        (_, true, true) => Color::Yellow,
        _ => Color::Reset,
    };
    Line::from(vec![
        span(show(file.staged).to_string(), staged),
        span(show(file.unstaged).to_string(), Color::Red),
        Span::raw(" "),
        span(name, color),
    ])
}

pub fn ref_row(this: &Ref) -> Line<'static> {
    let mut row = vec![dim(format!("{:>4} ", ago(this.time)))];
    if this.current {
        row.push(span(format!("* {}", this.name), Color::Green));
    } else {
        row.push(Span::raw(this.name.clone()));
    }
    for part in this.track.split(", ").filter(|p| !p.is_empty()) {
        row.push(match part.split_once(' ') {
            Some(("ahead", n)) => span(format!(" ↑{n}"), Color::Yellow),
            Some(("behind", n)) => span(format!(" ↓{n}"), Color::Yellow),
            _ => span(" (deleted on the remote)", Color::Red),
        });
    }
    if this.kind == Kind::Branch && this.upstream.is_some() && this.track.is_empty() {
        row.push(span(" ✓", Color::Green));
    }
    if this.kind == Kind::Tag {
        row.push(dim(format!(" {}", this.subject)));
    }
    Line::from(row)
}

pub fn commit_row(commit: &Commit, marked: bool) -> Line<'static> {
    let color = if commit.pushed {
        Color::Yellow
    } else {
        Color::Red
    };
    let mut hash = span(short(&commit.hash).to_owned(), color);
    if marked {
        hash.style = hash.style.reversed();
    }
    let names = commit.author.split_whitespace();
    let initials: String = names.filter_map(|n| n.chars().next()).take(2).collect();
    let mut row = vec![
        hash,
        dim(format!(" {:>4} ", ago(commit.time))),
        span(format!("{initials:<2} "), Color::Blue),
    ];
    row.push(Span::raw(commit.subject.clone()));
    if !commit.refs.is_empty() {
        row.push(span(format!(" ({})", commit.refs), Color::Magenta));
    }
    Line::from(row)
}

pub fn entry_row(entry: &Entry, with_hash: bool) -> Line<'static> {
    let mut row = vec![dim(format!("{:>4} ", ago(entry.time)))];
    if with_hash {
        row.insert(0, span(format!("{} ", short(&entry.hash)), Color::Blue));
    }
    row.push(Span::raw(entry.text.clone()));
    Line::from(row)
}
