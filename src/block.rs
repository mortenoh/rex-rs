use std::time::Duration;

use ratatui::buffer::Buffer;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{Error, Event, Picture, Room, Spec, log};

/// One block type. A value of the type is one block.
///
/// Calls come one at a time, and a slow one holds up every block of the
/// program, so do long work in a thread and look at its result in `wake`.
pub trait Block: Sized + 'static {
    /// What a caller may choose when it makes a block. Put
    /// `#[serde(deny_unknown_fields)]` on it, because Rex 1.0.1 does not
    /// compare options with the schema.
    type Options: DeserializeOwned;

    /// What has to survive a restart of the program or of the server.
    type State: Serialize + DeserializeOwned;

    fn spec() -> Spec;

    /// Makes a new block, or one that was there before if `saved` is set.
    fn new(
        options: Self::Options,
        saved: Option<Self::State>,
        cx: &mut Cx<'_>,
    ) -> Result<Self, Error>;

    fn state(&self) -> Self::State;

    fn draw(&self, buffer: &mut Buffer);

    /// Real pixels behind the text, from Server 1.1 on. Older servers and the
    /// method `screen` show only what [`Block::draw`] draws.
    fn picture(&self, _room: Room) -> Option<Picture> {
        None
    }

    fn call(&mut self, method: &str, _args: Value, _cx: &mut Cx<'_>) -> Result<Value, Error> {
        Err(Error::method_not_found(method))
    }

    fn event(&mut self, _event: Event, _cx: &mut Cx<'_>) {}

    /// Runs once after the time given to [`Cx::wake_in`].
    fn wake(&mut self, _cx: &mut Cx<'_>) {}
}

/// What a block can ask for while it handles something.
pub struct Cx<'a> {
    pub(crate) id: &'a str,
    pub(crate) session: &'a str,
    pub(crate) asked: Asked,
}

#[derive(Default)]
pub(crate) struct Asked {
    pub redraw: bool,
    pub wake: Option<Duration>,
    pub events: Vec<(String, Value)>,
}

impl<'a> Cx<'a> {
    pub(crate) fn new(id: &'a str, session: &'a str) -> Self {
        Self {
            id,
            session,
            asked: Asked::default(),
        }
    }

    pub fn id(&self) -> &str {
        self.id
    }

    pub fn session_id(&self) -> &str {
        self.session
    }

    /// Says that the block looks different now. Server 1.1 gets a new drawing,
    /// 1.0 the event `changed`.
    pub fn redraw(&mut self) {
        self.asked.redraw = true;
    }

    /// Calls [`Block::wake`] once. A second call replaces the first.
    pub fn wake_in(&mut self, time: Duration) {
        self.asked.wake = Some(time);
    }

    /// Sends an event that the [`Spec`] declares.
    pub fn emit(&mut self, name: &str, payload: Value) {
        self.asked.events.push((name.into(), payload));
    }

    /// Writes to the file named by `REX_BLOCK_LOG`. Rex sends the standard
    /// output and error of a plugin to `/dev/null`.
    pub fn log(&self, message: &str) {
        log::line(&format!("{} {message}", self.id));
    }
}
