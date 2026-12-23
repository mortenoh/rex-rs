use rex_block::serde_json::{Value, json};

/// What is the same for all games of a console.
pub struct Info {
    /// The name of the block type for Rex, such as `demo.rust.nes`.
    pub id: &'static str,
    /// The name for people.
    pub name: &'static str,
    /// The name of its folder in `~/.local/share`, where games are saved.
    pub folder: &'static str,
    /// How the files of its games end, without the dot. Zip files with one of
    /// them inside work too.
    pub extensions: &'static [&'static str],
    /// Pictures in a second.
    pub frames: f64,
    pub buttons: &'static [Button],
    /// Buttons that no controller can press at once, and games fall over.
    pub never_both: &'static [u32],
    /// Which key is which button, for the foot of the pane.
    pub help: &'static str,
}

pub struct Button {
    /// For the method `press`.
    pub name: &'static str,
    pub bit: u32,
    /// Names as Rex gives them, such as `arrow_up` and `key_x`. The emulator
    /// itself uses escape, space, R, V, M, O, - and +.
    pub keys: &'static [&'static str],
}

/// A picture, with three bytes for each pixel.
pub struct Screen {
    pub width: usize,
    pub height: usize,
    /// Width by height as a television shows it, as pixels may not be square.
    pub shape: f64,
    pub rgb: Vec<u8>,
}

impl Screen {
    /// A black one.
    pub fn new(width: usize, height: usize, shape: f64) -> Self {
        Self {
            width,
            height,
            shape,
            rgb: vec![0; width * height * 3],
        }
    }
}

/// A console with a game in it.
pub trait Console: Sized + 'static {
    const INFO: Info;

    /// The error is for the player.
    fn load(game: &[u8]) -> Result<Self, String>;

    /// Samples in a second. It changes by a little all the time, to keep the
    /// sound in step with the picture.
    fn set_rate(&mut self, rate: f64);

    /// Runs until the next picture is ready, with these buttons held on the two
    /// controllers, and adds the sound of that time: left and right, -1 to 1.
    fn frame(&mut self, pads: [u32; 2], sound: &mut Vec<[f32; 2]>);

    fn screen(&self) -> Screen;

    /// The memory that a battery keeps, when the game has one.
    fn battery(&self) -> Option<&[u8]> {
        None
    }

    /// Puts back what `battery` gave before. It has the same length.
    fn restore(&mut self, _memory: &[u8]) {}

    /// The working memory of the console, for scripts that follow a game.
    fn memory(&self) -> &[u8] {
        &[]
    }

    /// The processor has given up, which a real one would do too.
    fn stopped(&self) -> bool {
        false
    }

    /// More for the method `status`: an object.
    fn details(&self) -> Value {
        json!({})
    }
}
