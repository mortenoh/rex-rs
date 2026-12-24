//! Reads what Docker knows.

use std::collections::BTreeMap;
use std::thread;

use rex_block::process::Program;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};
use rex_block::serde_json::{self, Value};

/// The fields of [`Container`]. Compose writes the last ones.
const CONTAINERS: &str = "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Ports}}\t\
    {{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.service\"}}\t\
    {{.Label \"com.docker.compose.project.config_files\"}}";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// Such as `running`, `exited` or `paused`.
    pub state: String,
    /// Such as `Up 3 minutes (healthy)`.
    pub status: String,
    pub ports: String,
    /// The Compose project and service that it belongs to, if there is one.
    pub project: String,
    pub service: String,
    /// The files that describe the project.
    pub files: String,
}

impl Container {
    pub fn is_running(&self) -> bool {
        matches!(self.state.as_str(), "running" | "restarting")
    }

    pub fn is_paused(&self) -> bool {
        self.state == "paused"
    }

    /// The code that it ended with, if it was not successful.
    pub fn failure(&self) -> Option<u32> {
        let code = self.status.strip_prefix("Exited (")?.split(')').next()?;
        code.parse().ok().filter(|c| *c != 0)
    }

    /// The ports on this machine that lead to it.
    pub fn open_ports(&self) -> Vec<u16> {
        let port = |part: &str| part.split_once("->")?.0.rsplit(':').next()?.parse().ok();
        let mut ports: Vec<u16> = self.ports.split(", ").filter_map(port).collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    pub id: String,
    pub name: String,
    pub size: String,
    pub age: String,
    /// It has no name any more, because a newer one took it.
    pub dangling: bool,
}

/// A volume or a network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thing {
    pub name: String,
    pub driver: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub running: usize,
    pub all: usize,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub context: String,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub volumes: Vec<Thing>,
    pub networks: Vec<Thing>,
}

pub fn docker(args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> Program {
    match Program::new("docker") {
        Ok(program) => program.args(args),
        // Leads to a message that the user can understand.
        Err(_) => Program::new("sh")
            .expect("every system has a shell")
            .args(["-c", "echo Docker is not installed >&2; exit 1"]),
    }
}

pub fn read(args: &[&str]) -> Result<String, String> {
    docker(args).run()?.result()
}

/// Splits rows whose fields are separated by tabs.
fn rows<const N: usize>(text: &str) -> impl Iterator<Item = [String; N]> {
    text.lines().filter_map(|line| {
        let fields: Vec<_> = line.split('\t').map(String::from).collect();
        fields.try_into().ok()
    })
}

impl Snapshot {
    pub fn read() -> Result<Self, String> {
        thread::scope(|s| {
            let list = |args: &'static [&'static str]| s.spawn(move || read(args));
            let context = list(&["context", "show"]);
            let images = list(&[
                "images",
                "--format",
                "{{.ID}}\t{{.Repository}}\t{{.Tag}}\t{{.Size}}\t{{.CreatedSince}}",
            ]);
            let volumes = list(&["volume", "ls", "--format", "{{.Name}}\t{{.Driver}}"]);
            let networks = list(&["network", "ls", "--format", "{{.Name}}\t{{.Driver}}"]);
            // If this one fails, so do the others, and one message is enough.
            let containers = read(&["ps", "--all", "--no-trunc", "--format", CONTAINERS])?;
            let get = |job: thread::ScopedJoinHandle<'_, Result<String, String>>| {
                job.join().unwrap_or_else(|_| Err("no answer".into()))
            };
            Ok(Self {
                context: get(context)?.trim().to_owned(),
                containers: parse_containers(&containers),
                images: parse_images(&get(images)?),
                volumes: parse_things(&get(volumes)?),
                networks: parse_things(&get(networks)?),
            })
        })
    }

    /// The Compose projects that have containers.
    pub fn projects(&self) -> Vec<Project> {
        let mut all: BTreeMap<&str, Project> = BTreeMap::new();
        for c in self.containers.iter().filter(|c| !c.project.is_empty()) {
            let project = all.entry(&c.project).or_insert_with(|| Project {
                name: c.project.clone(),
                running: 0,
                all: 0,
                files: Vec::new(),
            });
            project.all += 1;
            project.running += usize::from(c.is_running());
            let files = c.files.split(',').filter(|f| !f.is_empty());
            for file in files.map(String::from) {
                if !project.files.contains(&file) {
                    project.files.push(file);
                }
            }
        }
        all.into_values().collect()
    }
}

fn parse_containers(text: &str) -> Vec<Container> {
    let mut all: Vec<_> = rows(text)
        .map(
            |[
                id,
                name,
                image,
                state,
                status,
                ports,
                project,
                service,
                files,
            ]| Container {
                id,
                name,
                image,
                state,
                status,
                ports,
                project,
                service,
                files,
            },
        )
        .collect();
    // Containers of a project stay together, and those that run come first.
    all.sort_by_key(|c| (c.project.is_empty(), c.project.clone(), !c.is_running()));
    all
}

fn parse_things(text: &str) -> Vec<Thing> {
    let thing = |[name, driver]: [String; 2]| Thing { name, driver };
    rows(text).map(thing).collect()
}

fn parse_images(text: &str) -> Vec<Image> {
    let image = |[id, repository, tag, size, age]: [String; 5]| {
        let dangling = repository == "<none>" || tag == "<none>";
        Image {
            name: match (repository.as_str(), tag.as_str()) {
                ("<none>", _) => "(no name)".into(),
                (_, "<none>") => repository,
                _ => format!("{repository}:{tag}"),
            },
            id,
            size,
            age: age.trim_end_matches(" ago").into(),
            dangling,
        }
    };
    rows(text).map(image).collect()
}

/// The most important facts from `docker inspect`, and then all of it.
pub fn describe(text: &str) -> Vec<Line<'static>> {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let it = &value[0];
    let mut lines = Vec::new();
    let title = |text: &str| Line::from(Span::styled(text.to_owned(), Style::new().bold()));
    let mut fact = |name: &str, value: &Value| {
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Array(all) => {
                let words: Vec<_> = all.iter().filter_map(Value::as_str).collect();
                words.join(" ")
            }
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if !text.is_empty() {
            lines.push(pair(name, &text));
        }
    };
    let config = &it["Config"];
    let host = &it["HostConfig"];
    fact("Image", &config["Image"]);
    fact("Entrypoint", &config["Entrypoint"]);
    fact("Command", &config["Cmd"]);
    fact("Folder", &config["WorkingDir"]);
    fact("User", &config["User"]);
    for (name, time) in [
        ("Created", &it["Created"]),
        ("Started", &it["State"]["StartedAt"]),
    ] {
        // Docker counts nanoseconds, and nobody else does.
        let time = time.as_str().and_then(|t| t.get(..19));
        fact(name, &time.map(|t| t.replace('T', " ") + " UTC").into());
    }
    fact("Restart", &host["RestartPolicy"]["Name"]);
    fact("Architecture", &it["Architecture"]);
    fact("Driver", &it["Driver"]);
    fact("Mountpoint", &it["Mountpoint"]);

    let list = |lines: &mut Vec<Line<'static>>, name: &str, rows: Vec<Line<'static>>| {
        if !rows.is_empty() {
            lines.push(Line::default());
            lines.push(title(name));
            lines.extend(rows);
        }
    };
    let array = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let object = |v: &Value| v.as_object().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mounts = array(&it["Mounts"]);
    let mounts = mounts.iter().map(|m| {
        let from = [&m["Name"], &m["Source"]].map(text);
        let from = from.into_iter().find(|t| !t.is_empty());
        pair(&text(&m["Destination"]), &from.unwrap_or_default())
    });
    list(&mut lines, "Mounts", mounts.collect());
    let networks = object(&it["NetworkSettings"]["Networks"]);
    let networks = networks
        .iter()
        .map(|(name, n)| pair(name, &text(&n["IPAddress"])));
    list(&mut lines, "Networks", networks.collect());
    let members = object(&it["Containers"]);
    let members = members
        .values()
        .map(|c| pair(&text(&c["Name"]), &text(&c["IPv4Address"])));
    list(&mut lines, "Containers", members.collect());
    let env = array(&config["Env"]);
    let env = env.iter().filter_map(Value::as_str).map(|e| {
        let (name, value) = e.split_once('=').unwrap_or((e, ""));
        pair(name, value)
    });
    list(&mut lines, "Environment", env.collect());
    let labels = [&config["Labels"], &it["Labels"]].map(object);
    let labels = labels.iter().flatten().map(|(k, v)| pair(k, &text(v)));
    list(&mut lines, "Labels", labels.collect());

    let all = serde_json::to_string_pretty(it).unwrap_or_default();
    list(
        &mut lines,
        "All details",
        all.lines().map(json_line).collect(),
    );
    lines
}

fn pair(name: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{name}: "), Style::new().fg(Color::Cyan)),
        Span::raw(value.to_owned()),
    ])
}

/// Colors the name in a line of JSON.
fn json_line(line: &str) -> Line<'static> {
    let start = line.len() - line.trim_start().len();
    match line[start..].starts_with('"').then(|| line.find("\": ")) {
        Some(Some(end)) => Line::from(vec![
            Span::styled(line[..=end].to_owned(), Style::new().fg(Color::Cyan)),
            Span::raw(line[end + 1..].to_owned()),
        ]),
        _ => Line::from(line.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_containers_and_groups_them() {
        let text = "1\talone\tnginx\texited\tExited (137) 2 days ago\t\t\t\t\n\
            2\tshop-db-1\tpostgres\texited\tExited (0) 1 hour ago\t\tshop\tdb\t/x/a.yml,/x/b.yml\n\
            3\tshop-web-1\tweb\trunning\tUp 3 minutes\t\
            0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 443/tcp\tshop\tweb\t/x/a.yml\n";
        let snapshot = Snapshot {
            containers: parse_containers(text),
            ..Snapshot::default()
        };
        let names: Vec<_> = snapshot.containers.iter().map(|c| &c.name[..]).collect();
        assert_eq!(names, ["shop-web-1", "shop-db-1", "alone"]);
        let [web, db, alone] = &snapshot.containers[..] else {
            panic!()
        };
        assert!(web.is_running() && web.open_ports() == [8080]);
        assert_eq!((db.failure(), alone.failure()), (None, Some(137)));
        let project = Project {
            name: "shop".into(),
            running: 1,
            all: 2,
            files: vec!["/x/a.yml".into(), "/x/b.yml".into()],
        };
        assert_eq!(snapshot.projects(), [project]);
    }

    #[test]
    fn names_images() {
        let text = "a\tnginx\tlatest\t50MB\t2 weeks ago\nb\t<none>\t<none>\t1GB\t3 days ago\n";
        let images = parse_images(text);
        assert_eq!(images[0].name, "nginx:latest");
        assert_eq!(images[0].age, "2 weeks");
        assert!(images[1].dangling && !images[0].dangling);
    }

    #[test]
    fn describes_anything() {
        let text = r#"[{"Name":"/x","Created":"2026-12-24T15:13:36.35815Z","Config":{"Image":"nginx","Cmd":["a","b"],"Env":["A=1=2"]},
            "Mounts":[{"Source":"/from","Destination":"/to"}]}]"#;
        let lines: Vec<_> = describe(text).iter().map(ToString::to_string).collect();
        for line in [
            "Image: nginx",
            "Created: 2026-12-24 15:13:36 UTC",
            "Command: a b",
            "A: 1=2",
            "/to: /from",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}");
        }
        describe("");
        describe("[]");
    }
}
