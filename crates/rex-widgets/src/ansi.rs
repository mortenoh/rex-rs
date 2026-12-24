use rex_block::ratatui::style::{Color, Modifier, Style};
use rex_block::ratatui::text::{Line, Span};

/// The width of a tab.
const TAB: usize = 4;

/// Turns the output of a program into lines, with its colors. Everything else that a
/// terminal would do with it is left out.
pub fn ansi(text: &str) -> Vec<Line<'static>> {
    let mut style = Style::new();
    text.split_terminator('\n')
        .map(|line| styled(line, &mut style))
        .collect()
}

fn styled(line: &str, style: &mut Style) -> Line<'static> {
    let mut spans = Vec::new();
    let mut part = String::new();
    let mut width = 0;
    let mut chars = line.trim_end_matches('\r').chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if !part.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut part), *style));
                }
                match chars.next() {
                    Some('[') => {
                        let mut codes = String::new();
                        let end = chars.find(|c| {
                            let ends = ('@'..='~').contains(c);
                            if !ends {
                                codes.push(*c);
                            }
                            ends
                        });
                        if end == Some('m') {
                            *style = change(*style, &codes);
                        }
                    }
                    // A title or a link, up to the bell or the string terminator.
                    Some(']') => {
                        while let Some(c) = chars.next() {
                            if c == '\x07' || c == '\x1b' && chars.next() == Some('\\') {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            '\t' => {
                let more = TAB - width % TAB;
                part.extend(std::iter::repeat_n(' ', more));
                width += more;
            }
            // A progress bar draws its line again.
            '\r' => {
                spans.clear();
                part.clear();
                width = 0;
            }
            c if c.is_control() => {}
            c => {
                part.push(c);
                width += 1;
            }
        }
    }
    if !part.is_empty() {
        spans.push(Span::styled(part, *style));
    }
    Line::from(spans)
}

fn change(mut style: Style, codes: &str) -> Style {
    let mut codes = codes.split([';', ':']).map(|c| c.parse().unwrap_or(0u8));
    while let Some(code) = codes.next() {
        style = match code {
            0 => Style::new(),
            1 => style.add_modifier(Modifier::BOLD),
            2 => style.add_modifier(Modifier::DIM),
            3 => style.add_modifier(Modifier::ITALIC),
            4 => style.add_modifier(Modifier::UNDERLINED),
            7 => style.add_modifier(Modifier::REVERSED),
            9 => style.add_modifier(Modifier::CROSSED_OUT),
            22 => style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => style.remove_modifier(Modifier::ITALIC),
            24 => style.remove_modifier(Modifier::UNDERLINED),
            27 => style.remove_modifier(Modifier::REVERSED),
            29 => style.remove_modifier(Modifier::CROSSED_OUT),
            30..=37 => style.fg(Color::Indexed(code - 30)),
            38 => long(&mut codes).map_or(style, |c| style.fg(c)),
            39 => style.fg(Color::Reset),
            40..=47 => style.bg(Color::Indexed(code - 40)),
            48 => long(&mut codes).map_or(style, |c| style.bg(c)),
            49 => style.bg(Color::Reset),
            90..=97 => style.fg(Color::Indexed(code - 82)),
            100..=107 => style.bg(Color::Indexed(code - 92)),
            _ => style,
        };
    }
    style
}

fn long(codes: &mut impl Iterator<Item = u8>) -> Option<Color> {
    match codes.next()? {
        5 => codes.next().map(Color::Indexed),
        2 => Some(Color::Rgb(codes.next()?, codes.next()?, codes.next()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn keeps_the_colors_and_nothing_else() {
        let lines = ansi("\x1b[1;31mred\x1b[m plain\x1b[K\r\n\x1b]0;title\x07a\tb\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(text(&lines[0]), "red plain");
        let red = Style::new()
            .fg(Color::Indexed(1))
            .add_modifier(Modifier::BOLD);
        assert_eq!(lines[0].spans[0].style, red);
        assert_eq!(lines[0].spans[1].style, Style::new());
        assert_eq!(text(&lines[1]), "a   b");
        assert_eq!(text(&ansi("10%\r20%\n")[0]), "20%");
    }

    #[test]
    fn knows_all_kinds_of_colors() {
        let color = |codes: &str| ansi(&format!("\x1b[{codes}mx"))[0].spans[0].style.fg;
        assert_eq!(color("38;5;208"), Some(Color::Indexed(208)));
        assert_eq!(color("38;2;1;2;3"), Some(Color::Rgb(1, 2, 3)));
        assert_eq!(color("92"), Some(Color::Indexed(10)));
        // A sequence that ends too early changes nothing.
        assert_eq!(color("38;5"), None);
        assert!(ansi("\x1b").len() == 1 && ansi("\x1b[").len() == 1);
    }
}
