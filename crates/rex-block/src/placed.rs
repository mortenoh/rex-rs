//! Which blocks are in a window. A pane that a person closes leaves its window,
//! and Rex keeps the block and its open terminal for some minutes, for "Undo
//! Close". The block hears nothing of that, so this asks, each time that Rex
//! tells its clients of a new layout. Seen on 1.1.0-preview.2.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::os::unix::process::parent_id;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::log;

const SETTLED: Duration = Duration::from_secs(1);
const AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Running {
    events: Option<Child>,
    over: bool,
}

/// Ends the program that listens when it goes away.
pub struct Watch(Arc<Mutex<Running>>);

impl Drop for Watch {
    fn drop(&mut self) {
        let Ok(mut running) = self.0.lock() else {
            return;
        };
        running.over = true;
        if let Some(mut child) = running.events.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Calls `tell` with the blocks that are in a window, now and after each
/// change, until that returns false.
pub fn watch(tell: impl Fn(HashSet<String>) -> bool + Send + 'static) -> Option<Watch> {
    let rex = server()?;
    let running = Arc::new(Mutex::new(Running::default()));
    let watch = Watch(running.clone());
    thread::spawn(move || {
        let look = || match placed(&rex) {
            Some(blocks) => tell(blocks),
            None => true,
        };
        while listen(&rex, &running, &look) {
            thread::sleep(AGAIN);
        }
    });
    Some(watch)
}

/// The server is the parent of its plugins, and also the program `rex`.
fn server() -> Option<PathBuf> {
    let parent = parent_id().to_string();
    let linux = std::fs::read_link(format!("/proc/{parent}/exe")).ok();
    linux.or_else(|| {
        let out = Command::new("/bin/ps")
            .args(["-o", "comm=", "-p", &parent])
            .output()
            .ok()?;
        let path = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
        path.is_absolute().then_some(path)
    })
}

fn rex(rex: &PathBuf, args: &[&str]) -> Command {
    let mut command = Command::new(rex);
    command
        .args(["--autostart=false", "--color=never"])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// False when it is time to end.
fn listen(program: &PathBuf, running: &Mutex<Running>, look: &impl Fn() -> bool) -> bool {
    let (say, hear) = channel();
    {
        let Ok(mut running) = running.lock() else {
            return false;
        };
        if running.over {
            return false;
        }
        let child = rex(program, &["events", "--all", "--json"])
            .stdout(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(e) => {
                log::line(&format!("cannot listen to events: {e}"));
                return false;
            }
        };
        let Some(out) = child.stdout.take() else {
            return false;
        };
        running.events = Some(child);
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if moves(&line) && say.send(()).is_err() {
                    return;
                }
            }
        });
    }
    // Something may have moved before the program began to listen.
    let mut settled = false;
    loop {
        if !look() {
            return false;
        }
        let heard = if settled {
            hear.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            hear.recv_timeout(SETTLED)
        };
        match heard {
            Ok(()) => while hear.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => settled = true,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let Ok(mut running) = running.lock() else {
        return false;
    };
    if let Some(mut child) = running.events.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    !running.over
}

/// Not each event: looking makes some of its own, as a client that comes and
/// goes.
fn moves(line: &str) -> bool {
    line.contains(r#""session_view_changed""#)
        || (line.starts_with(r#"{"type":"session_"#)
            && !line.starts_with(r#"{"type":"session_event""#))
}

fn placed(program: &PathBuf) -> Option<HashSet<String>> {
    let out = rex(program, &["block", "list", "-A", "--short=false"])
        .output()
        .ok()?;
    if !out.status.success() {
        log::line("cannot list the blocks");
        return None;
    }
    Some(in_windows(&String::from_utf8_lossy(&out.stdout)))
}

/// `--json` works only for one session, and a block can move to another.
fn in_windows(table: &str) -> HashSet<String> {
    table
        .lines()
        .filter(|line| line.split_whitespace().any(|word| word == "placed"))
        .filter_map(|line| line.split_whitespace().find(|w| w.starts_with("block:")))
        .map(Into::into)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_becomes_blocks() {
        let table = "\
WINDOW  ID       FLAVOR           LABEL  PLACEMENT  STATE    OWNER
1       block:1  a.shell          shell  placed     running  client:1
        block:2  demo.rust.nes    nes    detached   running  -
2       block:3  demo.rust.nes           placed     running  -
";
        let wanted = ["block:1", "block:3"].map(String::from);
        assert_eq!(in_windows(table), HashSet::from(wanted));
    }

    #[test]
    fn only_a_new_layout_counts() {
        assert!(moves(
            r#"{"type":"session_event","payload":{"event":{"type":"session_view_changed"}}}"#
        ));
        assert!(moves(r#"{"type":"session_destroyed","payload":{}}"#));
        assert!(!moves(
            r#"{"type":"session_event","payload":{"event":{"type":"client_connected"}}}"#
        ));
        assert!(!moves(r#"{"type":"client_left","payload":{}}"#));
    }
}
