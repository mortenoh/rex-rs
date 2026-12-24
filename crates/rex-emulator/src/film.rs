//! Records the video and loudness of a game, for comparison with another emulator:
//!
//! `rex-snes film GAME OUT FRAMES PLAN [FRAME,FRAME]`
//!
//! Each line of PLAN contains the first frame, the frame after the last one, and the
//! buttons as a libretro bit mask. OUT.thumbs receives a 32 by 28 pixel thumbnail for
//! each frame, OUT.loud the loudness as an f32, and OUT-FRAME.ppm a full screenshot of
//! each requested frame.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::{Console, Screen, library};

const ACROSS: usize = 32;
const DOWN: usize = 28;
/// In libretro's bit order.
const NAMES: [&str; 12] = [
    "b", "y", "select", "start", "up", "down", "left", "right", "a", "x", "l", "r",
];

/// Each thumbnail pixel is the average of an area of the screen. Tall SNES frames are
/// cropped to the middle, as other emulators do.
fn small(screen: &Screen) -> Vec<u8> {
    let (w, mut h) = (screen.width, screen.height);
    let mut pixels = screen.rgb.as_chunks::<3>().0;
    if h == 239 {
        (pixels, h) = (&pixels[7 * w..], 224);
    }
    let mut out = Vec::with_capacity(ACROSS * DOWN * 3);
    for i in 0..ACROSS * DOWN {
        let (x, y) = (i % ACROSS, i / ACROSS);
        let (mut sum, mut count) = ([0u32; 3], 0);
        for row in pixels
            .chunks_exact(w)
            .take((y + 1) * h / DOWN)
            .skip(y * h / DOWN)
        {
            for pixel in &row[x * w / ACROSS..(x + 1) * w / ACROSS] {
                for (s, v) in sum.iter_mut().zip(pixel) {
                    *s += u32::from(*v);
                }
                count += 1;
            }
        }
        out.extend(sum.map(|s| (s / count) as u8));
    }
    out
}

fn film<C: Console>(args: &[String]) -> Result<(), String> {
    let [game, out, frames, plan, rest @ ..] = args else {
        return Err("usage: film GAME OUT FRAMES PLAN [FRAME,FRAME]".into());
    };
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let frames: u32 = frames.parse().map_err(|e| text(&e))?;
    let whole: Vec<u32> = rest
        .iter()
        .flat_map(|r| r.split(','))
        .filter_map(|f| f.parse().ok())
        .collect();
    let bit = |name: &str| {
        let mut all = C::INFO.buttons.iter();
        all.find(|b| b.name == name).map_or(0, |b| b.bit)
    };
    let mut steps = Vec::new();
    for line in fs::read_to_string(plan).map_err(|e| text(&e))?.lines() {
        let n: Vec<u32> = line.split(' ').filter_map(|n| n.parse().ok()).collect();
        let [from, to, bits] = n[..] else {
            return Err(format!("invalid step: {line}"));
        };
        let named = NAMES.iter().enumerate();
        let held = named.filter(|(i, _)| bits >> i & 1 != 0);
        steps.push((from..to, held.fold(0, |all, (_, name)| all | bit(name))));
    }
    let bytes = library::load(Path::new(game), C::INFO.extensions)?;
    let mut console = C::load(&bytes)?;
    let create = |end: &str| {
        let file = File::create(format!("{out}.{end}"));
        file.map(BufWriter::new).map_err(|e| text(&e))
    };
    let (mut thumbs, mut loud) = (create("thumbs")?, create("loud")?);
    let mut sound = Vec::new();
    for frame in 1..=frames {
        let now = steps.iter().filter(|(when, _)| when.contains(&frame));
        sound.clear();
        console.frame([now.fold(0, |all, (_, b)| all | b), 0], &mut sound);
        let screen = console.screen();
        let power: f32 = sound.iter().map(|s| s[0] * s[0]).sum();
        let mean = (power / sound.len().max(1) as f32).sqrt();
        thumbs
            .write_all(&small(&screen))
            .and_then(|()| loud.write_all(&mean.to_le_bytes()))
            .map_err(|e| text(&e))?;
        if whole.contains(&frame) {
            let mut ppm = format!("P6 {} {} 255\n", screen.width, screen.height).into_bytes();
            ppm.extend(&screen.rgb);
            fs::write(format!("{out}-{frame}.ppm"), ppm).map_err(|e| text(&e))?;
        }
    }
    Ok(())
}

/// The command line program. Returns the exit code.
pub fn run<C: Console>(args: &[String]) -> std::io::Result<()> {
    film::<C>(args).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_picture_has_the_colours_of_the_big_one() {
        let mut screen = Screen::new(256, 224, 1.0);
        for (i, pixel) in screen.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *pixel = if i % 256 < 128 {
                [200, 0, 0]
            } else {
                [0, 0, 100]
            };
        }
        let small = small(&screen);
        assert_eq!(small.len(), ACROSS * DOWN * 3);
        assert_eq!(small[..3], [200, 0, 0]);
        assert_eq!(small[small.len() - 3..], [0, 0, 100]);
    }
}
