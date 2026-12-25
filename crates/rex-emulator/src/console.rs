use rex_block::serde_json::{Value, json};
use rex_game::Screen;
use rex_state::State;

/// Properties shared by all games of a console.
pub struct Info {
    /// The Rex block type, such as `demo.rust.nes`.
    pub id: &'static str,
    /// The display name.
    pub name: &'static str,
    /// The folder in `~/.local/share` for battery saves.
    pub folder: &'static str,
    /// ROM file extensions without the dot. Zip archives containing such files are
    /// supported too.
    pub extensions: &'static [&'static str],
    /// Frames per second.
    pub frames: f64,
    pub buttons: &'static [Button],
    /// Button combinations that are impossible on a real controller and can break games.
    pub never_both: &'static [u32],
    /// A short summary of the controls, shown at the bottom of the pane.
    pub help: &'static str,
}

pub struct Button {
    /// The button name used by the `press` method.
    pub name: &'static str,
    pub bit: u32,
    /// Key names as used by Rex, such as `arrow_up` and `key_x`. Escape, Space, R, V, M,
    /// O, B, K, L, U, - and + are reserved for the emulator block.
    pub keys: &'static [&'static str],
}

/// A console with a game loaded.
pub trait Console: Sized + 'static {
    const INFO: Info;

    /// Loads a game. Errors are shown to the user.
    fn load(game: &[u8]) -> Result<Self, String>;

    /// Sets the sample rate. It is adjusted slightly all the time to keep sound and video
    /// in sync.
    fn set_rate(&mut self, rate: f64);

    /// Runs one frame with these buttons held on the two controllers, and appends the
    /// stereo samples it produced, from -1 to 1.
    fn frame(&mut self, pads: [u32; 2], sound: &mut Vec<[f32; 2]>);

    fn screen(&self) -> Screen;

    /// Battery-backed memory, if the game has any.
    fn battery(&self) -> Option<&[u8]> {
        None
    }

    /// Restores data returned by `battery`. The length is always the same.
    fn restore(&mut self, _memory: &[u8]) {}

    /// Everything that changes while a game runs, if the emulator can save it. Saving also
    /// goes through this, because [`State`] uses the same function for both directions.
    fn state(&mut self) -> Option<&mut dyn State> {
        None
    }

    /// The console's work RAM, for scripts that track a game's state.
    fn memory(&self) -> &[u8] {
        &[]
    }

    /// Whether the CPU has halted, as a real one does after certain invalid instructions.
    fn stopped(&self) -> bool {
        false
    }

    /// Extra fields for the `status` method, as a JSON object.
    fn details(&self) -> Value {
        json!({})
    }
}
