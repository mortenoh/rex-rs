//! Remembers how much of the machine the containers use, and draws it.

use std::collections::{HashMap, VecDeque};

use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};

/// The format of `docker stats` that [`Stats::add`] understands.
pub const FORMAT: &str =
    "{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.NetIO}}\t{{.BlockIO}}\t{{.PIDs}}";
/// How many measurements are kept. There is about one per second.
const KEEP: usize = 300;
/// The rows of a chart.
const ROWS: usize = 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    /// In percent of one processor.
    pub cpu: f64,
    /// In percent of the memory that it may use.
    pub share: f64,
    /// Such as `12MiB / 8GiB`.
    pub memory: String,
    pub network: String,
    pub disk: String,
    pub processes: String,
}

#[derive(Default)]
pub struct Stats {
    /// By the first characters of the container's ID, which is what `docker stats` shows.
    all: HashMap<String, VecDeque<Sample>>,
}

fn key(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

impl Stats {
    /// Takes over a line from `docker stats`. Returns whether it was one.
    pub fn add(&mut self, line: &str) -> bool {
        // The lines are mixed with commands that clear the screen.
        let line = ["\x1b[H", "\x1b[J", "\x1b[K"]
            .iter()
            .fold(line.to_owned(), |line, code| line.replace(code, ""));
        let fields: Vec<_> = line.split('\t').collect();
        let [id, cpu, memory, share, network, disk, processes] = fields[..] else {
            return false;
        };
        let percent = |text: &str| text.trim_end_matches('%').parse();
        let (Ok(cpu), Ok(share)) = (percent(cpu), percent(share)) else {
            // It has just stopped.
            return false;
        };
        let samples = self.all.entry(key(id).to_owned()).or_default();
        samples.push_back(Sample {
            cpu,
            share,
            memory: memory.into(),
            network: network.into(),
            disk: disk.into(),
            processes: processes.into(),
        });
        if samples.len() > KEEP {
            samples.pop_front();
        }
        true
    }

    /// Forgets the containers that are gone.
    pub fn keep(&mut self, is: impl Fn(&str) -> bool) {
        self.all.retain(|id, _| is(id));
    }

    pub fn last(&self, id: &str) -> Option<&Sample> {
        self.all.get(key(id))?.back()
    }

    /// Charts of the last minutes, as wide as the view.
    pub fn draw(&self, id: &str, width: usize) -> Vec<Line<'static>> {
        let Some(samples) = self.all.get(key(id)) else {
            return vec!["Waiting for the first measurement ...".into()];
        };
        let Some(last) = samples.back() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        let values = |of: fn(&Sample) -> f64| samples.iter().map(of).collect::<Vec<_>>();
        let cpu = format!("Processor  {:.1} %", last.cpu);
        chart(&mut lines, cpu, &values(|s| s.cpu), width, Color::Cyan);
        let memory = format!("Memory  {}  ({:.1} %)", last.memory, last.share);
        chart(
            &mut lines,
            memory,
            &values(|s| s.share),
            width,
            Color::Magenta,
        );
        for (name, text) in [
            ("Network, in and out", &last.network),
            ("Disk, read and written", &last.disk),
            ("Processes", &last.processes),
        ] {
            let name = Span::styled(format!("{name}: "), Style::new().fg(Color::Cyan));
            lines.push(Line::from(vec![name, Span::raw(text.clone())]));
        }
        lines
    }
}

/// A round number that is at least as large, for the top of a chart.
fn round(value: f64) -> f64 {
    let scale = 10f64.powf(value.max(0.1).log10().floor());
    let steps = [1.0, 2.0, 5.0, 10.0];
    let step = steps.into_iter().find(|s| s * scale >= value);
    step.unwrap_or(10.0) * scale
}

fn chart(
    lines: &mut Vec<Line<'static>>,
    title: String,
    values: &[f64],
    width: usize,
    color: Color,
) {
    const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    lines.push(Line::from(Span::styled(title, Style::new().bold())));
    let room = width.saturating_sub(9).max(1);
    let shown = &values[values.len().saturating_sub(room)..];
    let top = round(shown.iter().copied().fold(0.0, f64::max));
    for row in (0..ROWS).rev() {
        let label = match row {
            r if r == ROWS - 1 => format!("{top:>5} % "),
            0 => format!("{:>5} % ", 0),
            _ => " ".repeat(8),
        };
        let bar = |v: &f64| {
            let eighths = v / top * (ROWS * 8) as f64 - (row * 8) as f64;
            // Something small is still more than nothing.
            let least = if row == 0 && *v > 0.0 { 1.0 } else { 0.0 };
            BLOCKS[eighths.round().clamp(least, 8.0) as usize]
        };
        let bars: String = shown.iter().map(bar).collect();
        lines.push(Line::from(vec![
            Span::styled(label, Style::new().dim()),
            Span::raw(" ".repeat(room - shown.len())),
            Span::styled(bars, Style::new().fg(color)),
        ]));
    }
    lines.push(Line::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lines_of_docker() {
        let mut stats = Stats::default();
        let line =
            "\x1b[J\x1b[H0123456789ab\t12.50%\t12MiB / 8GiB\t0.15%\t1kB / 2kB\t0B / 0B\t3\x1b[K";
        assert!(stats.add(line));
        assert!(!stats.add("\x1b[K") && !stats.add(""));
        assert!(!stats.add("0123456789ab\t--\t-- / --\t--\t--\t--\t--"));
        let last = stats.last("0123456789abcdef").unwrap();
        assert_eq!((last.cpu, last.memory.as_str()), (12.5, "12MiB / 8GiB"));
        stats.keep(|id| id != "0123456789ab");
        assert_eq!(stats.last("0123456789ab"), None);
    }

    #[test]
    fn draws_charts_that_fit() {
        let mut stats = Stats::default();
        for i in 0..400 {
            stats.add(&format!("a\t{i}%\tm\t0.01%\tn\td\t1"));
        }
        for width in [0, 5, 40, 300] {
            let lines = stats.draw("a", width);
            assert!(lines[0].to_string().contains("399.0 %"));
            assert!(
                lines[1..7].iter().all(|l| l.width() <= width.max(9)),
                "{width}"
            );
        }
        let lines = stats.draw("a", 40);
        assert!(lines[1].to_string().starts_with("  500 % "));
        // The newest value is on the right, and a small one is visible.
        assert!(lines[14].to_string().ends_with('▅'));
    }

    #[test]
    fn rounds_up() {
        let all = [0.0, 0.3, 1.0, 1.1, 37.0, 99.0, 420.0].map(round);
        for (got, want) in all
            .into_iter()
            .zip([0.1, 0.5, 1.0, 2.0, 50.0, 100.0, 500.0])
        {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
    }
}
