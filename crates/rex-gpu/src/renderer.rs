use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Gpu, Language, Problem, Scene, Shader};

/// A finished picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Three bytes per pixel.
    pub rgb: Vec<u8>,
    /// How long the GPU took, including the way back.
    pub took: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The shader is in use now, on the GPU with this name.
    Loaded(String),
    /// The shader cannot be used. The one before stays.
    Problem(Problem),
    Frame(Frame),
}

enum Order {
    Load(String, Language),
    Draw(Scene, (u32, u32)),
}

/// Runs shaders in a thread of its own.
pub struct Renderer {
    orders: Sender<Order>,
    answers: Receiver<Answer>,
    /// The number of pictures that were ordered but have not come back.
    waiting: u32,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        let (orders, inbox) = channel();
        let (tell, answers) = channel();
        thread::spawn(move || work(&inbox, &tell));
        Self {
            orders,
            answers,
            waiting: 0,
        }
    }

    /// Uses another shader from now on, if it has no errors.
    pub fn load(&self, source: impl Into<String>, language: Language) {
        // The thread only ends together with the renderer.
        let _ = self.orders.send(Order::Load(source.into(), language));
    }

    /// Orders a picture of this size. Order the next one when this one is there, so that a
    /// slow shader leads to fewer pictures and not to a queue.
    pub fn draw(&mut self, scene: Scene, size: (u32, u32)) {
        if self.orders.send(Order::Draw(scene, size)).is_ok() {
            self.waiting += 1;
        }
    }

    pub fn is_busy(&self) -> bool {
        self.waiting > 0
    }

    /// The next answer, if there is one.
    pub fn take(&mut self) -> Option<Answer> {
        let answer = self.answers.try_recv().ok()?;
        if matches!(answer, Answer::Frame(_)) {
            self.waiting -= 1;
        }
        Some(answer)
    }
}

/// An empty picture is the answer when there is nothing to draw with.
fn nothing() -> Answer {
    Answer::Frame(Frame {
        width: 0,
        height: 0,
        rgb: Vec::new(),
        took: Duration::ZERO,
    })
}

fn work(orders: &Receiver<Order>, tell: &Sender<Answer>) {
    let mut gpu: Option<Gpu> = None;
    let mut shader: Option<Shader> = None;
    for order in orders {
        let answer = match order {
            Order::Load(source, language) => {
                let new = gpu.take().map_or_else(Gpu::open, Ok);
                let loaded = new.map_err(Problem::from).and_then(|new| {
                    let new = gpu.insert(new);
                    Ok((new.shader(&source, language)?, new.name.clone()))
                });
                match loaded {
                    Ok((new, name)) => {
                        shader = Some(new);
                        Answer::Loaded(name)
                    }
                    Err(problem) => Answer::Problem(problem),
                }
            }
            Order::Draw(scene, size) => {
                let (Some(open), Some(ready)) = (&mut gpu, &shader) else {
                    if tell.send(nothing()).is_err() {
                        return;
                    }
                    continue;
                };
                let start = Instant::now();
                match open.draw(ready, &scene, size) {
                    Ok(rgb) => Answer::Frame(Frame {
                        width: size.0,
                        height: size.1,
                        rgb,
                        took: start.elapsed(),
                    }),
                    Err(e) => {
                        // The GPU may still be busy with it, so start over with the next.
                        (gpu, shader) = (None, None);
                        if tell.send(Answer::Problem(e.into())).is_err() {
                            return;
                        }
                        nothing()
                    }
                }
            }
        };
        if tell.send(answer).is_err() {
            return;
        }
    }
}
