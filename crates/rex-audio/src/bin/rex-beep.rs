//! Helps to find out where sound is played. Every output device has a number, and
//! pressing its key plays a test tone there, using the same code as the emulators.

use std::io;
use std::time::Duration;

use rex_audio::{self as audio, Audio};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Stylize;
use rex_block::ratatui::text::Line;
use rex_block::ratatui::widgets::Widget;
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Cx, Error, Event, Method, Plugin, Spec};
use serde::{Deserialize, Serialize};

const FRAME: Duration = Duration::from_millis(50);
const SECONDS: f32 = 1.0;
const HERTZ: f32 = 440.0;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Options {}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    /// In percent.
    volume: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Play {
    device: String,
}

struct Beep {
    state: State,
    devices: Vec<String>,
    playing: Option<Audio>,
    /// Devices that have not played yet.
    queue: Vec<String>,
    level: f32,
    /// The peak level sent to the previous device.
    loudest: f32,
    said: String,
}

impl Beep {
    fn play(&mut self, device: &str, cx: &mut Cx<'_>) -> Result<(), String> {
        (self.playing, self.level, self.loudest) = (None, 0.0, 0.0);
        let audio = Audio::open(Some(device))?;
        if audio.device != device {
            return Err(format!("{device} is not here any more"));
        }
        audio.tone(HERTZ, SECONDS, f32::from(self.state.volume) / 100.0);
        self.said = format!("playing on {device}");
        self.playing = Some(audio);
        cx.wake_in(FRAME);
        Ok(())
    }

    fn try_play(&mut self, device: &str, cx: &mut Cx<'_>) {
        if let Err(e) = self.play(device, cx) {
            self.said = format!("{device}: {e}");
            cx.wake_in(FRAME);
        }
    }
}

impl Block for Beep {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = json!({"type": "string"});
        Spec::new(
            "demo.rust.beep",
            "Beep",
            "Play a test tone on each output device to find the one you hear.",
        )
        .method(
            Method::new("play", "Play a test tone on the named output device.")
                .args(json!({"device": string}))
                .returns(json!({"device": string})),
        )
        .method(
            Method::new(
                "status",
                "List the output devices and the level of the last tone.",
            )
            .returns(json!({
                "devices": {"type": "array", "items": string},
                "playing": {"type": ["string", "null"]},
                "loudest": {"type": "number"}, "said": string,
            })),
        )
    }

    fn new(_: Options, saved: Option<State>, _: &mut Cx<'_>) -> Result<Self, Error> {
        Ok(Self {
            state: saved.unwrap_or(State { volume: 50 }),
            devices: audio::devices(),
            playing: None,
            queue: Vec::new(),
            level: 0.0,
            loudest: 0.0,
            said: String::new(),
        })
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "play" => {
                let Play { device } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.queue.clear();
                self.play(&device, cx).map_err(Error::bad_request)?;
                cx.redraw();
                Ok(json!({"device": device}))
            }
            "status" => Ok(json!({
                "devices": self.devices, "loudest": self.loudest, "said": self.said,
                "playing": self.playing.as_ref().map(|a| &a.device),
            })),
            _ => Err(Error::method_not_found(method)),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let Event::Key(key) = event else { return };
        if !key.is_down() {
            return;
        }
        match key.name().as_str() {
            "a" => {
                self.queue = self.devices.iter().rev().cloned().collect();
                self.playing = None;
                cx.wake_in(FRAME);
            }
            "r" => self.devices = audio::devices(),
            "+" => self.state.volume = (self.state.volume + 10).min(100),
            "-" => self.state.volume = self.state.volume.saturating_sub(10),
            other => {
                let number = other.parse::<usize>().ok();
                let Some(device) = number.and_then(|n| self.devices.get(n.checked_sub(1)?)) else {
                    return;
                };
                let device = device.clone();
                self.queue.clear();
                self.try_play(&device, cx);
            }
        }
        cx.redraw();
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        if let Some(audio) = &self.playing {
            self.level = audio.peak();
            self.loudest = self.loudest.max(self.level);
            let problem = audio.problem();
            if problem.is_none() && audio.waiting() > 0 {
                cx.wake_in(FRAME);
            } else {
                self.said = match problem {
                    Some(e) => format!("{}: {e}", audio.device),
                    None => format!("{} took the whole tone. Did you hear it?", audio.device),
                };
                (self.playing, self.level) = (None, 0.0);
                if !self.queue.is_empty() {
                    cx.wake_in(Duration::from_millis(600));
                }
            }
        } else if let Some(device) = self.queue.pop() {
            self.try_play(&device, cx);
        }
        cx.redraw();
    }

    fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        let row = |y: u16| Rect::new(0, y, area.width, 1).intersection(area);
        Line::from(" Which one do you hear?")
            .bold()
            .render(row(0), buffer);
        let playing = self.playing.as_ref().map(|a| a.device.as_str());
        let mut y = 2;
        for (i, device) in self.devices.iter().enumerate() {
            let line = Line::from(format!(" {}  {device}", i + 1));
            let on = playing == Some(device);
            if on { line.green().bold() } else { line }.render(row(y), buffer);
            y += 1;
        }
        if self.devices.is_empty() {
            Line::from(" this machine has no sound device")
                .red()
                .render(row(y), buffer);
            y += 1;
        }
        let width = usize::from(area.width.saturating_sub(2));
        let bar = "█".repeat((self.level.min(1.0) * width as f32) as usize);
        Line::from(format!(" {bar}"))
            .green()
            .render(row(y + 1), buffer);
        Line::from(format!(" {}", self.said))
            .cyan()
            .render(row(y + 2), buffer);
        let help = format!(
            " number play   a all in turn   r look again   -/+ volume {}",
            self.state.volume
        );
        Line::from(help)
            .dim()
            .render(row(area.height.saturating_sub(1).max(y + 3)), buffer);
    }
}

fn main() -> io::Result<()> {
    Plugin::new().block::<Beep>().serve()
}
