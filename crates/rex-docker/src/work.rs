//! The Docker commands behind each action.

use rex_block::process::Program;
use rex_widgets::typed;

use crate::docker::{Container, Image, Project, Thing, docker};

/// A Docker command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// What the user reads meanwhile, such as `Stopping`.
    pub what: String,
    pub args: Vec<String>,
}

/// A question that has to be answered before a command runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub title: String,
    pub text: String,
    pub run: Run,
}

impl Run {
    fn new<const N: usize>(what: &str, name: &str, args: [&str; N]) -> Self {
        Self {
            what: format!("{what} {name}").trim_end().to_owned(),
            args: args.map(String::from).into(),
        }
    }

    fn ask(self, title: &str, text: String) -> Ask {
        Ask {
            title: title.into(),
            text,
            run: self,
        }
    }

    pub fn program(&self) -> (String, Program) {
        let args = self.args.iter().map(String::as_str);
        (typed("docker", args), docker(&self.args))
    }
}

pub fn start_or_stop(c: &Container) -> Run {
    if c.is_running() || c.is_paused() {
        Run::new("Stopping", &c.name, ["stop", &c.name])
    } else {
        Run::new("Starting", &c.name, ["start", &c.name])
    }
}

pub fn restart(c: &Container) -> Run {
    Run::new("Restarting", &c.name, ["restart", &c.name])
}

pub fn pause(c: &Container) -> Run {
    if c.is_paused() {
        Run::new("Continuing", &c.name, ["unpause", &c.name])
    } else {
        Run::new("Pausing", &c.name, ["pause", &c.name])
    }
}

pub fn kill(c: &Container) -> Ask {
    let text = format!("End {} at once? It cannot save anything.", c.name);
    Run::new("Killing", &c.name, ["kill", &c.name]).ask("Kill container", text)
}

/// Removes a container, and with `volumes` also those that have no name.
pub fn remove(c: &Container, volumes: bool) -> Ask {
    let mut run = Run::new("Removing", &c.name, ["rm"]);
    let is = if c.is_running() || c.is_paused() {
        run.args.push("--force".into());
        "It is running. "
    } else {
        ""
    };
    let mut text = format!("{is}Remove the container {}", c.name);
    if volumes {
        run.args.push("--volumes".into());
        text += " and its volumes without a name";
    }
    run.args.push(c.name.clone());
    text += "? What it has written outside of volumes will be lost.";
    run.ask("Remove container", text)
}

/// A Compose command for a project, also if its files are gone.
fn compose(what: &str, project: &Project, with_files: bool, args: &[&str]) -> Run {
    let mut run = Run::new(what, &project.name, ["compose", "-p", &project.name]);
    if with_files {
        for file in &project.files {
            run.args.extend(["-f".into(), file.clone()]);
        }
    }
    run.args.extend(args.iter().map(|a| (*a).to_owned()));
    run
}

pub fn start_or_stop_project(p: &Project) -> Run {
    if p.running > 0 {
        compose("Stopping", p, false, &["stop"])
    } else {
        compose("Starting", p, false, &["start"])
    }
}

pub fn restart_project(p: &Project) -> Run {
    compose("Restarting", p, false, &["restart"])
}

pub fn up(p: &Project) -> Run {
    compose("Bringing up", p, true, &["up", "--detach"])
}

pub fn down(p: &Project, volumes: bool) -> Ask {
    let mut args = vec!["down"];
    let mut text = format!(
        "Stop and remove the {} containers of {} and its networks",
        p.all, p.name
    );
    if volumes {
        args.push("--volumes");
        text += ", and delete its volumes with all data? This cannot be undone.";
    } else {
        text += "? Its volumes stay.";
    }
    // Compose only knows which volumes belong to a project from its files.
    compose("Taking down", p, volumes, &args).ask("Take down", text)
}

pub fn remove_image(image: &Image, used: usize) -> Ask {
    // An image can have several names, and only one of them is meant.
    let name = if image.dangling {
        &image.id
    } else {
        &image.name
    };
    let text = if used > 0 {
        format!(
            "{used} containers were made from {}. Docker keeps an image that is in use. Try to \
             remove it?",
            image.name
        )
    } else {
        format!("Remove the image {} ({})?", image.name, image.size)
    };
    Run::new("Removing", &image.name, ["rmi", name]).ask("Remove image", text)
}

pub fn pull(image: &Image) -> Run {
    Run::new("Pulling", &image.name, ["pull", "--quiet", &image.name])
}

pub fn remove_volume(volume: &Thing) -> Ask {
    let text = format!(
        "Delete the volume {} with all of its data? This cannot be undone.",
        volume.name
    );
    let run = Run::new("Removing", &volume.name, ["volume", "rm", &volume.name]);
    run.ask("Delete volume", text)
}

pub fn remove_network(network: &Thing) -> Ask {
    let run = Run::new("Removing", &network.name, ["network", "rm", &network.name]);
    run.ask(
        "Remove network",
        format!("Remove the network {}?", network.name),
    )
}

/// What can be cleaned up: a key, a text for the menu, and the question.
pub fn clean_ups() -> [(&'static str, &'static str, Ask); 6] {
    let ask = |args: &[&str], text: &str| Ask {
        title: "Clean up".into(),
        text: text.into(),
        run: Run {
            what: "Cleaning up".into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        },
    };
    [
        (
            "c",
            "Stopped containers",
            ask(
                &["container", "prune", "--force"],
                "Remove all stopped containers? What they have written outside of volumes will \
                 be lost.",
            ),
        ),
        (
            "i",
            "Images without a name",
            ask(
                &["image", "prune", "--force"],
                "Remove all images that have no name and no container?",
            ),
        ),
        (
            "a",
            "All images without a container",
            ask(
                &["image", "prune", "--all", "--force"],
                "Remove all images that no container uses? They have to be pulled or built again \
                 when you need them.",
            ),
        ),
        (
            "b",
            "The build cache",
            ask(
                &["builder", "prune", "--force"],
                "Empty the build cache? The next builds will take longer.",
            ),
        ),
        (
            "n",
            "Networks without a container",
            ask(
                &["network", "prune", "--force"],
                "Remove all networks that no container uses?",
            ),
        ),
        (
            "v",
            "Volumes without a name and without a container",
            ask(
                &["volume", "prune", "--force"],
                "Delete all volumes that have no name and no container, with their data? This \
                 cannot be undone.",
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_running_container_is_forced() {
        let mut c = Container {
            name: "web".into(),
            state: "exited".into(),
            ..Container::default()
        };
        assert_eq!(remove(&c, false).run.args, ["rm", "web"]);
        assert_eq!(start_or_stop(&c).args, ["start", "web"]);
        c.state = "running".into();
        assert_eq!(
            remove(&c, true).run.args,
            ["rm", "--force", "--volumes", "web"]
        );
        assert_eq!(start_or_stop(&c).args, ["stop", "web"]);
        assert_eq!(start_or_stop(&c).what, "Stopping web");
    }

    #[test]
    fn a_project_needs_its_files_only_for_some_commands() {
        let p = Project {
            name: "shop".into(),
            running: 1,
            all: 2,
            files: vec!["/a b.yml".into()],
        };
        let text = |run: Run| run.program().0;
        assert_eq!(
            text(start_or_stop_project(&p)),
            "docker compose -p shop stop"
        );
        assert_eq!(
            text(up(&p)),
            "docker compose -p shop -f '/a b.yml' up --detach"
        );
        assert_eq!(text(down(&p, false).run), "docker compose -p shop down");
        assert!(down(&p, true).text.contains("cannot be undone"));
    }
}
