//! What the keys do in each panel.

use rex_block::process::{Program, copy, split};
use rex_widgets::panels::Item;

use super::{Act, DockerBlock, find};
use crate::docker::Container;
use crate::keys::{self, CONTAINERS, IMAGES, NETWORKS, STATUS, VOLUMES};
use crate::work;

/// The best shell that a container has.
const SHELL: &str = "command -v bash >/dev/null && exec bash; exec sh";

impl DockerBlock {
    pub(super) fn act(&mut self, act: Act) {
        match act {
            Act::Run(run) => self.run(run),
            Act::Ask(ask) => self.ask(ask),
            Act::Key(name) => {
                self.command(name);
            }
            Act::Browse(port) => self.browse(port),
        }
    }

    /// Does what a key stands for. Returns whether it is one.
    pub(super) fn command(&mut self, name: &str) -> bool {
        match name {
            "?" => {
                let keys = [self.keys(), keys::COMMON];
                self.ui.help(&keys, Act::Key);
            }
            "i" => self.ui.tell_moves(),
            "@" => {
                let log = self.runner.log().iter().map(|l| l.clone().into());
                let mut lines: Vec<_> = log.collect();
                if lines.is_empty() {
                    lines.push("Nothing yet. Commands that only read are not listed.".into());
                }
                self.ui.tell("Docker commands", lines);
            }
            "R" => {
                // Also asks at once if Docker did not answer before.
                self.problem = None;
                (self.now, self.due, self.stale) = (None, true, true);
                self.fill(None);
            }
            // In the help, Enter stands for opening the row.
            "enter" => self.ui.enter_view(),
            _ if self.now.is_none() => return false,
            "D" => {
                let items = work::clean_ups();
                let items = items.map(|(key, text, ask)| Item::new(key, text, Act::Ask(ask)));
                self.ui.menu("Clean up", items.into());
            }
            "t" if self.ui.focus() == CONTAINERS => {
                self.state.times = !self.state.times;
                (self.stale, self.log) = (true, None);
            }
            _ => {
                return match (self.ui.focus(), self.ui.panel().tab()) {
                    (STATUS, _) => false,
                    (CONTAINERS, 0) => self.container_command(name),
                    (CONTAINERS, _) => self.project_command(name),
                    (IMAGES, _) => self.image_command(name),
                    _ => self.thing_command(name),
                };
            }
        }
        true
    }

    fn container_command(&mut self, name: &str) -> bool {
        if name == "a" {
            self.state.only_running = !self.state.only_running;
            self.ui.panels[CONTAINERS].page_mut(0).set(Vec::new());
            self.fill(None);
            self.look();
            return true;
        }
        let Some(this) = self.container().cloned() else {
            return false;
        };
        match name {
            "s" => self.run(work::start_or_stop(&this)),
            "r" => self.run(work::restart(&this)),
            "u" if this.is_running() || this.is_paused() => self.run(work::pause(&this)),
            "x" if this.is_running() || this.is_paused() => self.ask(work::kill(&this)),
            "u" | "x" | "e" | "o" if !this.is_running() => {
                self.ui.complain(format!("{} is not running", this.name));
            }
            "d" => {
                let items = vec![
                    Item::new("c", "The container", Act::Ask(work::remove(&this, false))),
                    Item::new(
                        "v",
                        "The container and its volumes without a name",
                        Act::Ask(work::remove(&this, true)),
                    ),
                ];
                self.ui.menu(format!("Remove {}", this.name), items);
            }
            "e" => self.open_shell(&[
                "exec",
                "--interactive",
                "--tty",
                &this.id,
                "sh",
                "-c",
                SHELL,
            ]),
            "o" => self.choose_port(&this),
            "y" => self.copy(&this.id),
            _ => return false,
        }
        true
    }

    fn choose_port(&mut self, this: &Container) {
        match this.open_ports()[..] {
            [] => self
                .ui
                .complain("It has no port that is open on this machine"),
            [port] => self.browse(port),
            ref ports => {
                let item = |(i, port): (usize, &u16)| {
                    Item::new(&(i + 1).to_string(), port.to_string(), Act::Browse(*port))
                };
                let items = ports.iter().take(9).enumerate().map(item).collect();
                self.ui.menu("Open a port in the browser", items);
            }
        }
    }

    fn browse(&mut self, port: u16) {
        let program = Program::new("open").or_else(|_| Program::new("xdg-open"));
        let url = format!("http://localhost:{port}");
        let result = program.and_then(|p| p.args([&url]).run()?.result());
        match result {
            Ok(_) => self.ui.say(format!("Opened {url}")),
            Err(e) => self.ui.complain(e),
        }
    }

    /// Runs Docker in a terminal next to this block.
    fn open_shell(&mut self, args: &[&str]) {
        // The shell there may have another search path.
        let docker = find("docker").unwrap_or_else(|| "docker".into());
        let docker = docker.to_string_lossy();
        let command = [&[docker.as_ref()], args].concat();
        if let Err(e) = split(&self.id, None, &command) {
            self.ui.complain(e);
        }
    }

    fn copy(&mut self, text: &str) {
        match copy(text) {
            Ok(()) => self.ui.say(format!("Copied {text}")),
            Err(e) => self.ui.complain(e),
        }
    }

    fn project_command(&mut self, name: &str) -> bool {
        let Some(this) = self.project() else {
            return false;
        };
        match name {
            "s" => self.run(work::start_or_stop_project(&this)),
            "r" => self.run(work::restart_project(&this)),
            "u" => self.run(work::up(&this)),
            "d" => {
                let items = vec![
                    Item::new(
                        "c",
                        "Containers and networks",
                        Act::Ask(work::down(&this, false)),
                    ),
                    Item::new("v", "Volumes, too", Act::Ask(work::down(&this, true))),
                ];
                self.ui.menu(format!("Take {} down", this.name), items);
            }
            "y" => self.copy(&this.name),
            _ => return false,
        }
        true
    }

    fn image_command(&mut self, name: &str) -> bool {
        let Some(this) = self.image().cloned() else {
            return false;
        };
        match name {
            "d" => {
                let containers = self.now.iter().flat_map(|n| &n.containers);
                let used = containers.filter(|c| c.image == this.name || c.image == this.id);
                let ask = work::remove_image(&this, used.count());
                self.ask(ask);
            }
            "p" if this.dangling => self.ui.complain("It has no name to pull"),
            "p" => self.run(work::pull(&this)),
            "e" => {
                let run = [
                    "run",
                    "--rm",
                    "--interactive",
                    "--tty",
                    "--entrypoint",
                    "sh",
                ];
                self.open_shell(&[&run[..], &[&this.id, "-c", SHELL]].concat());
            }
            "y" => self.copy(&this.id),
            _ => return false,
        }
        true
    }

    fn thing_command(&mut self, name: &str) -> bool {
        let Some(this) = self.thing().cloned() else {
            return false;
        };
        match (name, self.ui.focus()) {
            ("d", VOLUMES) => self.ask(work::remove_volume(&this)),
            ("d", NETWORKS) => self.ask(work::remove_network(&this)),
            ("y", _) => self.copy(&this.name),
            _ => return false,
        }
        true
    }
}
