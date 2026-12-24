use std::collections::VecDeque;
use std::time::Duration;

use rex_block::Job;
use rex_block::process::{Output, Program};

/// How many commands are remembered.
const LOG: usize = 200;

/// Runs commands that the user asked for, one at a time, and remembers them.
#[derive(Default)]
pub struct Runner {
    work: Option<Work>,
    log: Vec<String>,
}

struct Work {
    what: String,
    /// The command that is running, as it would be typed.
    text: String,
    next: VecDeque<(String, Program)>,
    job: Job<Output>,
    said: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// What the commands wrote.
    Well { what: String, said: String },
    /// The command that failed, and why.
    Badly {
        what: String,
        text: String,
        error: String,
    },
}

/// Writes a command the way a person would type it.
pub fn typed<'a>(name: &str, args: impl IntoIterator<Item = &'a str>) -> String {
    let quote = |a: &str| {
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@^{}+,".contains(c);
        if !a.is_empty() && a.chars().all(plain) {
            a.to_owned()
        } else {
            format!("'{}'", a.replace('\'', "'\\''"))
        }
    };
    let words = std::iter::once(name.to_owned()).chain(args.into_iter().map(quote));
    words.collect::<Vec<_>>().join(" ")
}

impl Runner {
    /// Runs commands one after the other, until one of them fails. `what` says what
    /// they do, such as `Pushing`. Returns whether they were started, because nothing
    /// happens while others are running.
    pub fn start(
        &mut self,
        what: &str,
        steps: impl IntoIterator<Item = (String, Program)>,
    ) -> bool {
        let mut next: VecDeque<_> = steps.into_iter().collect();
        if self.work.is_some() {
            return false;
        }
        self.log.extend(next.iter().map(|(text, _)| text.clone()));
        let extra = self.log.len().saturating_sub(LOG);
        self.log.drain(..extra);
        if let Some((text, program)) = next.pop_front() {
            self.work = Some(Work {
                what: what.into(),
                text,
                next,
                job: program.job(),
                said: String::new(),
            });
        }
        true
    }

    /// What is being done at the moment.
    pub fn what(&self) -> Option<&str> {
        self.work.as_ref().map(|w| w.what.as_str())
    }

    /// How long the current command has been running.
    pub fn age(&self) -> Option<Duration> {
        self.work.as_ref().map(|w| w.job.age())
    }

    /// The commands that ran, the last one at the end.
    pub fn log(&self) -> &[String] {
        &self.log
    }

    /// Call this often while something is running. Returns the result once.
    pub fn poll(&mut self) -> Option<Ended> {
        let work = self.work.as_mut()?;
        let output = match work.job.poll()? {
            Ok(output) => output,
            Err(err) => Output {
                err,
                ..Output::default()
            },
        };
        if output.ok {
            work.said += &output.out;
            work.said += &output.err;
            if let Some((text, program)) = work.next.pop_front() {
                work.text = text;
                work.job = program.job();
                return None;
            }
        }
        let work = self.work.take()?;
        Some(match output.result() {
            Ok(_) => Ended::Well {
                what: work.what,
                said: work.said,
            },
            Err(error) => Ended::Badly {
                what: work.what,
                text: work.text,
                error,
            },
        })
    }

    /// Stops the current command and leaves out the rest. Returns what it was doing.
    pub fn stop(&mut self) -> Option<String> {
        self.work.take().map(|w| w.what)
    }
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::Instant;

    use super::*;

    fn steps(scripts: &[&str]) -> Vec<(String, Program)> {
        let step = |s: &&str| {
            let program = Program::new("sh").unwrap().args(["-c", s]);
            (typed("sh", ["-c", s]), program)
        };
        scripts.iter().map(step).collect()
    }

    fn wait(runner: &mut Runner) -> Ended {
        let begin = Instant::now();
        loop {
            if let Some(ended) = runner.poll() {
                return ended;
            }
            assert!(begin.elapsed() < Duration::from_secs(20));
            sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn runs_commands_until_one_fails() {
        let mut runner = Runner::default();
        assert!(runner.start("Trying", steps(&["echo a", "echo b"])));
        assert!(!runner.start("Too early", steps(&["echo c"])));
        assert_eq!(runner.what(), Some("Trying"));
        let well = Ended::Well {
            what: "Trying".into(),
            said: "a\nb\n".into(),
        };
        assert_eq!(wait(&mut runner), well);
        assert!(runner.start("Failing", steps(&["echo no >&2; exit 1", "echo never"])));
        let badly = Ended::Badly {
            what: "Failing".into(),
            text: "sh -c 'echo no >&2; exit 1'".into(),
            error: "no".into(),
        };
        assert_eq!(wait(&mut runner), badly);
        assert_eq!(runner.log()[..2], ["sh -c 'echo a'", "sh -c 'echo b'"]);
        runner.start("Waiting", steps(&["sleep 30"]));
        assert_eq!(runner.stop().as_deref(), Some("Waiting"));
        assert!(runner.what().is_none() && runner.poll().is_none());
    }
}
