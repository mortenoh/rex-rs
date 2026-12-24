//! Reads music files.

use std::fs::File;
use std::path::{Path, PathBuf};

use rex_block::serde_json::{Value, json};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTag};
use symphonia::core::units::{Time, TimeBase};

/// The extensions of the files that can be played.
pub const EXTENSIONS: [&str; 13] = [
    "mp3", "flac", "ogg", "oga", "m4a", "m4b", "aac", "wav", "aif", "aiff", "caf", "mka", "mp4",
];

/// More damaged packets than this in a row mean that the rest is unreadable.
const DAMAGED: u32 = 100;

/// What a file says about itself. Empty if it says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
}

impl Tags {
    /// Adds what is still missing.
    fn add(&mut self, from: &MetadataRevision) {
        let set = |to: &mut String, text: &str| {
            if to.is_empty() {
                // Some old files fill the rest of a field with zeros or spaces.
                *to = text
                    .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                    .into();
            }
        };
        let own = from.per_track.iter().flat_map(|t| &t.metadata.tags);
        for tag in from.media.tags.iter().chain(own) {
            match &tag.std {
                Some(StandardTag::TrackTitle(text)) => set(&mut self.title, text),
                Some(StandardTag::Artist(text)) => set(&mut self.artist, text),
                Some(StandardTag::Album(text)) => set(&mut self.album, text),
                _ => {}
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"title": self.title, "artist": self.artist, "album": self.album})
    }
}

/// An open music file.
pub struct Track {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    base: Option<TimeBase>,
    damaged: u32,
    path: PathBuf,
    /// The end of the file was reached.
    over: bool,
    /// Samples before this time in seconds are skipped, because files can only be entered
    /// at certain places.
    from: f64,
    samples: Vec<f32>,
    pub tags: Tags,
    /// Samples per second, for each channel.
    pub rate: f64,
    /// The length in seconds, if the file tells.
    pub length: Option<f64>,
}

impl Track {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = |e: Error| match e {
            Error::Unsupported(_) => "this kind of file cannot be played".to_owned(),
            Error::IoError(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                "this is not a complete music file".into()
            }
            e => e.to_string(),
        };
        let file = File::open(path).map_err(|e| e.to_string())?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(extension);
        }
        let mut format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(text)?;
        let mut tags = Tags::default();
        let mut metadata = format.metadata();
        while let Some(old) = metadata.pop() {
            tags.add(&old);
        }
        if let Some(last) = metadata.current() {
            tags.add(last);
        }
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("there is no sound in this file")?;
        let codec = track.codec_params.as_ref().and_then(|c| c.audio());
        let codec = codec.ok_or("this kind of sound cannot be played")?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(codec, &AudioDecoderOptions::default())
            .map_err(text)?;
        let rate = codec.sample_rate.ok_or("the sample rate is missing")?;
        let base = track.time_base;
        let duration = track.duration.zip(base);
        let length = duration.and_then(|(d, base)| base.calc_duration(d));
        let frames = track.num_frames.map(|n| n as f64 / f64::from(rate));
        let mut track = Self {
            id: track.id,
            base,
            damaged: 0,
            path: path.to_owned(),
            over: false,
            from: 0.0,
            samples: Vec::new(),
            tags,
            rate: rate.into(),
            length: length.map(|t| t.as_secs_f64()).or(frames),
            decoder,
            format,
        };
        track.length = track.length.filter(|l| *l > 0.0);
        Ok(track)
    }

    /// Goes to a time in seconds. The next samples start there.
    pub fn seek(&mut self, seconds: f64) -> Result<(), String> {
        if self.over {
            // The MP4 reader cannot go back from there.
            *self = Self::open(&self.path)?;
        }
        let end = self.length.unwrap_or(f64::MAX);
        let seconds = seconds.clamp(0.0, end);
        let to = SeekTo::Time {
            time: Time::try_from_secs_f64(seconds).ok_or("too far")?,
            track_id: Some(self.id),
        };
        self.format
            .seek(SeekMode::Accurate, to)
            .map_err(|e| e.to_string())?;
        self.decoder.reset();
        self.from = seconds;
        Ok(())
    }

    /// Appends the next samples, from -1 to 1. Returns false at the end of the file.
    pub fn read(&mut self, out: &mut Vec<[f32; 2]>) -> Result<bool, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) | Err(Error::ResetRequired) => {
                    self.over = true;
                    return Ok(false);
                }
                // A file that was cut off just ends.
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.over = true;
                    return Ok(false);
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.id {
                continue;
            }
            let at = self.base.and_then(|b| b.calc_time(packet.pts));
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(Error::DecodeError(_) | Error::IoError(_)) if self.damaged < DAMAGED => {
                    self.damaged += 1;
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            self.damaged = 0;
            let channels = decoded.num_planes().max(1);
            decoded.copy_to_vec_interleaved(&mut self.samples);
            let early = match at {
                Some(at) if self.from > 0.0 => (self.from - at.as_secs_f64()) * self.rate,
                _ => 0.0,
            };
            let skip = early.round().max(0.0) as usize;
            let frames = self.samples.len() / channels;
            if skip >= frames {
                continue;
            }
            self.from = 0.0;
            let frames = self.samples.chunks_exact(channels).skip(skip);
            out.extend(frames.map(stereo));
            return Ok(true);
        }
    }
}

/// Mixes the channels of one moment down to two.
fn stereo(frame: &[f32]) -> [f32; 2] {
    match *frame {
        [one] => [one; 2],
        [left, right] => [left, right],
        // Front left and right, the center in both, and the ones behind on their sides.
        // The low-frequency channel is left out, as usual.
        [l, r, c, _, bl, br, ..] => {
            [l + 0.7 * c + 0.7 * bl, r + 0.7 * c + 0.7 * br].map(|s| s / 2.4)
        }
        [l, r, bl, br, ..] => [l + 0.7 * bl, r + 0.7 * br].map(|s| s / 1.7),
        [l, r, c, ..] => [l + 0.7 * c, r + 0.7 * c].map(|s| s / 1.7),
        [] => [0.0; 2],
    }
}
