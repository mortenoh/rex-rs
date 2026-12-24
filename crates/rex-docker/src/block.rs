use std::time::{Duration, Instant};

use rex_block::process::{Follow, find};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};
use rex_block::serde_json::{Value, json};
use rex_block::{Block, Cx, Error, Event, Job, Key, Method, Mouse, Spec};
use rex_widgets::panels::{Did, Keys, Panel, Panels};
use rex_widgets::{Ended, Rows, Runner, ansi};
use serde::{Deserialize, Serialize};

use crate::docker::{Container, Image, Project, Snapshot, Thing, describe, docker, read};
use crate::keys::{self, CONTAINERS, IMAGES, NETWORKS, STATUS, VOLUMES};
use crate::stats::{FORMAT, Stats};
use crate::work::{Ask, Run};

mod commands;

/// How soon to wake up while something is on its way, and otherwise.
const SOON: Duration = Duration::from_millis(20);
const SELDOM: Duration = Duration::from_millis(250);
/// How often to read everything again, because texts such as `Up 3 minutes` get old.
const AGAIN: Duration = Duration::from_secs(30);
/// How long to wait before the next try if Docker does not answer.
const RETRY: Duration = Duration::from_secs(5);
/// How often the processes of a container are read.
const PROCESSES: Duration = Duration::from_secs(2);
/// How many lines of a log are read at first, and how many are kept.
const TAIL: &str = "1000";
const KEEP: usize = 10_000;

/// The events after which the lists have to be read again. Others, such as those of
/// health checks, are far too frequent.
const EVENTS: [&str; 22] = [
    "start",
    "die",
    "stop",
    "create",
    "destroy",
    "remove",
    "rename",
    "pause",
    "unpause",
    "kill",
    "restart",
    "health_status",
    "pull",
    "delete",
    "tag",
    "untag",
    "load",
    "import",
    "prune",
    "connect",
    "disconnect",
    "mount",
];

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct State {
    /// Leave out the containers that do not run.
    only_running: bool,
    /// Show the time of each line in a log.
    times: bool,
}

/// What a dialog leads to.
#[derive(Clone, Debug)]
enum Act {
    Run(Run),
    Ask(Ask),
    /// A command of the current panel, from the help.
    Key(&'static str),
    Browse(u16),
}

/// What the view shows.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Nothing(String),
    Disk,
    Log(String),
    ProjectLog(String),
    Stats(String),
    Processes(String),
    Layers(String),
    /// The kind of thing as Docker names it, and its name.
    Details(&'static str, String),
}

pub struct DockerBlock {
    state: State,
    /// This block, to open others next to it.
    id: String,
    problem: Option<String>,
    now: Option<Snapshot>,
    ui: Panels<Act>,
    /// Tells when something has changed.
    events: Option<Follow>,
    /// Look again at once.
    due: bool,
    looking: Option<Job<Snapshot>>,
    looked: Instant,
    measuring: Option<Follow>,
    stats: Stats,
    shown: bool,
    target: Target,
    /// What the text in the view belongs to.
    visible: Option<Target>,
    log: Option<Follow>,
    reading: Option<(Target, Job<Vec<Line<'static>>>)>,
    read: Instant,
    /// The view is out of date.
    stale: bool,
    /// The tab of the view that the user chose for containers.
    tab: usize,
    runner: Runner,
}

fn span(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

fn dim(text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), Style::new().dim())
}

/// Replaces rows and keeps the same thing selected.
fn update<T>(
    rows: &mut Rows,
    old: &[T],
    new: &[T],
    name: fn(&T) -> &str,
    row: impl Fn(&T) -> Line<'static>,
) {
    let selected = rows.selected().and_then(|i| old.get(i)).map(name);
    rows.set(new.iter().map(row).collect());
    if let Some(i) = selected.and_then(|s| new.iter().position(|n| name(n) == s)) {
        rows.select(i);
    }
}

impl DockerBlock {
    /// The containers in the list.
    fn containers<'a>(&self, of: &'a Snapshot) -> Vec<&'a Container> {
        let all = of.containers.iter();
        all.filter(|c| !self.state.only_running || c.is_running() || c.is_paused())
            .collect()
    }

    fn container(&self) -> Option<&Container> {
        let i = self.ui.panels[CONTAINERS].page(0).selected()?;
        self.containers(self.now.as_ref()?).get(i).copied()
    }

    fn project(&self) -> Option<Project> {
        let i = self.ui.panels[CONTAINERS].page(1).selected()?;
        self.now.as_ref()?.projects().into_iter().nth(i)
    }

    fn image(&self) -> Option<&Image> {
        let i = self.ui.panels[IMAGES].selected()?;
        self.now.as_ref()?.images.get(i)
    }

    /// The selected volume or network.
    fn thing(&self) -> Option<&Thing> {
        let now = self.now.as_ref()?;
        let all = match self.ui.focus() {
            VOLUMES => &now.volumes,
            NETWORKS => &now.networks,
            _ => return None,
        };
        all.get(self.ui.panel().selected()?)
    }

    /// Starts to listen for changes and to read them, if it is time to.
    fn refresh(&mut self) {
        if !self.shown {
            return;
        }
        if let Some(events) = &self.events {
            self.due |= !events.lines().is_empty();
            if events.is_over() {
                self.events = None;
            }
        }
        let waited = self.looked.elapsed();
        let pause = if self.problem.is_some() { RETRY } else { AGAIN };
        // Many events often come together.
        let due = self.due && waited > SELDOM && self.problem.is_none();
        let first = self.now.is_none() && self.problem.is_none();
        if self.looking.is_none() && (first || due || waited > pause) {
            self.due = false;
            self.looking = Some(Job::new(Snapshot::read));
        }
    }

    /// Takes over what was read. Returns whether anything changed.
    fn refreshed(&mut self) -> bool {
        let Some(result) = self.looking.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.looking = None;
        self.looked = Instant::now();
        let new = match result {
            Ok(new) => new,
            Err(e) => {
                self.events = None;
                self.measuring = None;
                let changed = self.problem.as_ref() != Some(&e);
                (self.problem, self.now) = (Some(e), None);
                self.fill(None);
                self.look();
                return changed;
            }
        };
        self.problem = None;
        if self.events.is_none() {
            let filters = EVENTS.iter().map(|e| format!("--filter=event={e}"));
            let args = ["events".to_owned(), "--format={{.Action}}".to_owned()];
            let program = docker(args.into_iter().chain(filters));
            self.events = program.follow(1000).ok();
        }
        if self.now.as_ref() == Some(&new) {
            return false;
        }
        let gone = |id: &str| !new.containers.iter().any(|c| c.id.starts_with(id));
        self.stats.keep(|id| !gone(id));
        let old = self.now.replace(new);
        self.stale |= !matches!(self.target, Target::Log(_) | Target::ProjectLog(_));
        if self.log.as_ref().is_some_and(Follow::is_over) {
            // The container may run again, or have written more.
            self.stale = true;
        }
        self.fill(old.as_ref());
        self.look();
        true
    }

    /// Shows the lists again.
    fn fill(&mut self, old: Option<&Snapshot>) {
        let nothing = Snapshot::default();
        let old = old.or(self.now.as_ref()).unwrap_or(&nothing);
        let now = self.now.as_ref().unwrap_or(&nothing);
        let (before, after) = (self.containers(old), self.containers(now));
        let wide = after.iter().map(|c| label(c).0.len() + label(c).1.len());
        let wide = wide.max().unwrap_or(0).min(32);
        let stats = &self.stats;
        update(
            self.ui.panels[CONTAINERS].page_mut(0),
            &before,
            &after,
            |c| &c.id,
            |c| container_row(c, stats, wide),
        );
        update(
            self.ui.panels[CONTAINERS].page_mut(1),
            &old.projects(),
            &now.projects(),
            |p| &p.name,
            project_row,
        );
        let list = self.ui.panels[IMAGES].page_mut(0);
        update(list, &old.images, &now.images, |i| &i.id, image_row);
        for (panel, old, now) in [
            (VOLUMES, &old.volumes, &now.volumes),
            (NETWORKS, &old.networks, &now.networks),
        ] {
            let list = self.ui.panels[panel].page_mut(0);
            update(list, old, now, |t| &t.name, thing_row);
        }
        let running = now.containers.iter().filter(|c| c.is_running()).count();
        let row = match &self.now {
            Some(_) => Line::from(vec![
                Span::styled(now.context.clone(), Style::new().bold()),
                span(format!("  {running} running"), Color::Green),
                dim(format!("  {} stopped", now.containers.len() - running)),
            ]),
            None if self.problem.is_some() => span("Docker does not answer", Color::Red).into(),
            None => dim("Asking Docker ...").into(),
        };
        self.ui.panels[STATUS].rows_mut().set(vec![row]);
        self.hint();
    }

    fn keys(&self) -> Keys {
        keys::of(self.ui.focus(), self.ui.panel().tab())
    }

    fn hint(&mut self) {
        self.ui.hint(self.keys());
    }

    /// What the view should show for the current selection.
    fn wanted(&self) -> Target {
        if let Some(problem) = &self.problem {
            return Target::Nothing(format!("{problem}\n\nThe block tries again by itself."));
        }
        let or = |target: Option<Target>, text: &str| match (target, &self.now) {
            (Some(target), _) => target,
            (None, None) => Target::Nothing(String::new()),
            (None, _) => Target::Nothing(text.into()),
        };
        let tab = self.ui.view_tab();
        match (self.ui.focus(), self.ui.panel().tab()) {
            (STATUS, _) => Target::Disk,
            (CONTAINERS, 0) => {
                let target = self.container().map(|c| match tab {
                    0 => Target::Log(c.id.clone()),
                    1 if c.is_running() => Target::Stats(c.id.clone()),
                    2 => Target::Details("container", c.id.clone()),
                    3 if c.is_running() => Target::Processes(c.id.clone()),
                    _ => Target::Nothing("The container does not run.".into()),
                });
                let text = match self.state.only_running {
                    true => "No container is running. Press a to show the stopped ones.",
                    false => "There are no containers.",
                };
                or(target, text)
            }
            (CONTAINERS, _) => or(
                self.project().map(|p| Target::ProjectLog(p.name)),
                "There are no Compose projects.",
            ),
            (IMAGES, _) => {
                let target = self.image().map(|i| match tab {
                    0 => Target::Layers(i.id.clone()),
                    _ => Target::Details("image", i.id.clone()),
                });
                or(target, "There are no images.")
            }
            (panel, _) => {
                let kind = if panel == VOLUMES {
                    "volume"
                } else {
                    "network"
                };
                let target = self.thing().map(|t| Target::Details(kind, t.name.clone()));
                or(target, "There is nothing here.")
            }
        }
    }

    /// Brings the view up to date with the selection.
    fn look(&mut self) {
        let tabs: &[&str] = match (self.ui.focus(), self.ui.panel().tab()) {
            (CONTAINERS, 0) => &["Log", "Use", "Details", "Processes"],
            (IMAGES, _) => &["Layers", "Details"],
            _ => &[],
        };
        if self.ui.view_tabs != tabs {
            self.ui.view_tabs = tabs.iter().map(|t| (*t).to_owned()).collect();
            let is_container = tabs.len() == 4;
            self.ui
                .set_view_tab(if is_container { self.tab } else { 0 });
        } else if tabs.len() == 4 {
            self.tab = self.ui.view_tab();
        }
        let wanted = self.wanted();
        if wanted != self.target {
            self.target = wanted;
            self.stale = true;
            self.log = None;
        }
        self.read();
    }

    /// Starts to read the target, unless something else is still being read.
    fn read(&mut self) {
        if !self.stale || !self.shown {
            return;
        }
        let title = match &self.target {
            Target::ProjectLog(name) => format!("Log of {name}"),
            _ => String::new(),
        };
        let times = if self.state.times {
            Some("--timestamps")
        } else {
            None
        };
        let follow = match &self.target {
            Target::Nothing(text) => {
                let lines = text.lines().map(|l| Line::from(l.to_owned())).collect();
                self.ui.view.show(title, lines);
                self.visible = None;
                self.stale = false;
                return;
            }
            Target::Stats(id) => {
                let lines = self.stats.draw(id, self.ui.view.width());
                self.ui.view.show(title, lines);
                self.visible = None;
                self.stale = false;
                return;
            }
            Target::Log(id) => {
                let args = ["logs", "--follow", "--tail", TAIL].into_iter();
                docker(args.chain(times).chain([id.as_str()]))
            }
            Target::ProjectLog(name) => {
                let args = ["compose", "--ansi", "always", "-p", name, "logs"].into_iter();
                docker(args.chain(["--follow", "--tail", TAIL]).chain(times))
            }
            _ if self.reading.is_some() => return,
            target => {
                let what = target.clone();
                let job = Job::new(move || get(&what));
                self.reading = Some((target.clone(), job));
                self.stale = false;
                return;
            }
        };
        self.stale = false;
        self.visible = None;
        self.ui.view.show(title, Vec::new());
        self.ui.view.follow();
        match follow.follow(KEEP) {
            Ok(follow) => self.log = Some(follow),
            Err(e) => self.ui.complain(e),
        }
    }

    /// Shows what was read. Returns whether anything changed.
    fn has_read(&mut self) -> bool {
        let mut changed = false;
        if let Some(log) = &self.log {
            let lines = log.lines();
            changed = !lines.is_empty();
            let lines = lines.iter().flat_map(|l| match l.as_str() {
                "" => vec![Line::default()],
                l => ansi(l),
            });
            self.ui.view.add(lines, KEEP);
            if log.is_over() && self.ui.view.lines().is_empty() {
                self.ui.view.update(vec!["The log is empty.".into()]);
                changed = true;
            }
        }
        let done = self.reading.as_ref();
        let Some((target, result)) = done.and_then(|(t, j)| Some((t.clone(), j.poll()?))) else {
            return changed;
        };
        self.reading = None;
        self.read = Instant::now();
        if target != self.target {
            // The selection has moved on.
            self.stale = true;
            self.read();
            return changed;
        }
        let lines = result.unwrap_or_else(|e| ansi(&e));
        let title = match &target {
            Target::Disk => "What takes how much space",
            Target::Details("volume", _) => "Volume",
            Target::Details("network", _) => "Network",
            _ => "",
        };
        let same = self.visible.as_ref() == Some(&target);
        if same && self.ui.view.lines() == lines {
            return changed;
        }
        if same {
            self.ui.view.update(lines);
        } else {
            self.ui.view.show(title, lines);
        }
        self.visible = Some(target);
        true
    }

    /// Reads how much of the machine the containers use. Returns whether that changed.
    fn measure(&mut self) -> bool {
        let running = |s: &Snapshot| s.containers.iter().any(Container::is_running);
        if !self.shown || !self.now.as_ref().is_some_and(running) {
            self.measuring = None;
            return false;
        }
        let Some(measuring) = &self.measuring else {
            self.measuring = docker(["stats", "--no-trunc", "--format", FORMAT])
                .follow(1000)
                .ok();
            return false;
        };
        if measuring.is_over() {
            self.measuring = None;
            return false;
        }
        let mut changed = false;
        for line in measuring.lines() {
            changed |= self.stats.add(&line);
        }
        if changed {
            self.fill(None);
            if let Target::Stats(id) = &self.target {
                let lines = self.stats.draw(id, self.ui.view.width());
                self.ui.view.update(lines);
            }
        }
        changed
    }

    fn ask(&mut self, ask: Ask) {
        self.ui.ask(ask.title, ask.text, Act::Run(ask.run));
    }

    fn run(&mut self, run: Run) {
        if self.runner.start(&run.what, [run.program()]) {
            self.ui.busy = Some(format!("{} ...   escape: stop", run.what));
        } else {
            self.ui
                .complain("Another command is still running. Escape stops it.");
        }
    }

    /// Looks after the command that is running. Returns whether anything changed.
    fn work(&mut self) -> bool {
        let Some(ended) = self.runner.poll() else {
            return false;
        };
        self.ui.busy = None;
        self.due = true;
        match ended {
            Ended::Well { what, said } => {
                // This is the most interesting part when space becomes free.
                let freed = said.lines().find(|l| l.starts_with("Total"));
                match freed {
                    Some(freed) => self.ui.say(freed),
                    None => self.ui.say(format!("{what}: done")),
                }
            }
            Ended::Badly { what, text, error } => {
                let mut lines = vec![dim(text).into(), Line::default()];
                lines.extend(ansi(&error));
                self.ui.tell(format!("{what} failed"), lines);
            }
        }
        true
    }

    fn key(&mut self, key: &Key) -> bool {
        let name = Panels::<Act>::name(key);
        if key.is_down()
            && name == "escape"
            && !self.ui.has_dialog()
            && let Some(what) = self.runner.stop()
        {
            self.ui.busy = None;
            self.ui.complain(format!("{what} was stopped"));
            self.due = true;
            return true;
        }
        match self.ui.key(key) {
            Did::None if key.action == "press" => self.command(&name),
            did => self.did(did),
        }
    }

    fn did(&mut self, did: Did<Act>) -> bool {
        match did {
            Did::None => return false,
            Did::Changed | Did::Back => {}
            Did::Moved => {
                self.look();
                self.hint();
            }
            Did::Open => self.ui.enter_view(),
            Did::Do(act, _) => self.act(act),
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        let did = self.ui.mouse(mouse);
        self.did(did)
    }

    fn status(&self) -> Value {
        let now = self.now.clone().unwrap_or_default();
        let container = |c: &Container| {
            let use_ = self.stats.last(&c.id);
            json!({
                "name": c.name,
                "image": c.image,
                "state": c.state,
                "status": c.status,
                "project": c.project,
                "ports": c.open_ports(),
                "cpu": use_.map(|s| s.cpu),
                "memory": use_.map(|s| &s.memory),
            })
        };
        json!({
            "context": now.context,
            "containers": now.containers.iter().map(container).collect::<Vec<_>>(),
            "images": now.images.len(),
            "volumes": now.volumes.len(),
            "networks": now.networks.len(),
            "running": self.runner.what(),
            "error": self.problem,
        })
    }
}

/// Reads what the view shows, except for logs.
fn get(target: &Target) -> Result<Vec<Line<'static>>, String> {
    Ok(match target {
        Target::Disk => {
            let mut lines = ansi(&read(&["system", "df"])?);
            lines.push(Line::default());
            lines.push("Press D to clean up.".into());
            lines
        }
        Target::Processes(id) => ansi(&read(&["top", id])?),
        Target::Layers(id) => {
            let format = "{{.Size}}\t{{.CreatedSince}}\t{{.CreatedBy}}";
            let text = read(&["history", "--no-trunc", "--format", format, id])?;
            let row = |line: &str| {
                let mut parts = line.splitn(3, '\t');
                let mut next = || parts.next().unwrap_or_default().to_owned();
                let (size, age) = (next(), next());
                let by = next().replace("/bin/sh -c #(nop) ", "");
                let by = by.replace("# buildkit", "").replace('\t', " ");
                Line::from(vec![
                    span(format!("{size:>8}"), Color::Yellow),
                    dim(format!("  {:<14}", age.trim_end_matches(" ago"))),
                    Span::raw(by.trim().to_owned()),
                ])
            };
            text.lines().map(row).collect()
        }
        Target::Details(kind, name) => describe(&read(&[kind, "inspect", name])?),
        _ => Vec::new(),
    })
}

/// The project of a container, and its name there.
fn label(c: &Container) -> (String, String) {
    if c.project.is_empty() || c.service.is_empty() {
        return (String::new(), c.name.clone());
    }
    // A service may have several containers, whose names end with a number.
    let name = c.name.strip_prefix(&format!("{}-", c.project));
    let name = name.map(|n| n.strip_suffix("-1").unwrap_or(n));
    (
        format!("{}/", c.project),
        name.unwrap_or(&c.name).to_owned(),
    )
}

fn container_row(c: &Container, stats: &Stats, wide: usize) -> Line<'static> {
    let mark = match (c.state.as_str(), c.failure()) {
        ("running", _) if c.status.contains("unhealthy") => span("● ", Color::Red),
        ("running", _) if c.status.contains("starting") => span("● ", Color::Yellow),
        ("running", _) => span("● ", Color::Green),
        ("paused", _) => span("‖ ", Color::Yellow),
        ("restarting", _) => span("↻ ", Color::Red),
        (_, Some(_)) => span("✗ ", Color::Red),
        _ => dim("○ "),
    };
    let (project, name) = label(c);
    let rest = wide.saturating_sub(project.len() + name.len());
    let mut row = vec![mark, dim(project), Span::raw(name + &" ".repeat(rest))];
    if let Some(use_) = stats.last(&c.id).filter(|_| c.is_running()) {
        let color = match use_.cpu {
            c if c > 80.0 => Color::Red,
            c if c > 30.0 => Color::Yellow,
            _ => Color::Reset,
        };
        let memory = use_.memory.split(" / ").next().unwrap_or_default();
        row.push(span(format!(" {:>6.1}%", use_.cpu), color));
        row.push(dim(format!(" {memory:>9}")));
    } else if !c.is_running() {
        row.push(dim(format!("  {}", c.status)));
    }
    for port in c.open_ports() {
        row.push(span(format!(" :{port}"), Color::Cyan));
    }
    Line::from(row)
}

fn project_row(p: &Project) -> Line<'static> {
    let color = match p.running {
        0 => Color::Reset,
        n if n == p.all => Color::Green,
        _ => Color::Yellow,
    };
    Line::from(vec![
        Span::raw(p.name.clone()),
        span(format!("  {} of {} running", p.running, p.all), color),
    ])
}

fn image_row(i: &Image) -> Line<'static> {
    let name = if i.dangling {
        dim(i.name.clone())
    } else {
        Span::raw(i.name.clone())
    };
    Line::from(vec![
        span(format!("{:>8} ", i.size), Color::Yellow),
        name,
        dim(format!("  {}", i.age)),
    ])
}

fn thing_row(t: &Thing) -> Line<'static> {
    Line::from(vec![
        Span::raw(t.name.clone()),
        dim(format!("  {}", t.driver)),
    ])
}

impl Block for DockerBlock {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        Spec::new(
            "demo.rust.docker",
            "Docker",
            "Shows containers, images, volumes and networks, with logs and resource use.",
        )
        .options(json!({}))
        .mouse()
        .method(Method::new("refresh", "Read everything again now."))
        .method(
            Method::new("status", "Get the containers and how much they use.").returns_anything(),
        )
    }

    fn new(_: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        let mut ui = Panels::new(vec![
            Panel::new(&["Docker"]).small(),
            Panel::new(&["Containers", "Projects"]),
            Panel::new(&["Images"]),
            Panel::new(&["Volumes"]),
            Panel::new(&["Networks"]),
        ]);
        ui.set_focus(CONTAINERS);
        let mut block = Self {
            state: saved.unwrap_or_default(),
            id: cx.id().into(),
            problem: None,
            now: None,
            ui,
            events: None,
            due: false,
            looking: None,
            looked: Instant::now(),
            measuring: None,
            stats: Stats::default(),
            shown: true,
            target: Target::Nothing(String::new()),
            visible: None,
            log: None,
            reading: None,
            read: Instant::now(),
            stale: false,
            tab: 0,
            runner: Runner::default(),
        };
        block.fill(None);
        block.look();
        cx.wake_in(Duration::ZERO);
        Ok(block)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, _: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "refresh" => self.command("R"),
            "status" => return Ok(self.status()),
            _ => return Err(Error::method_not_found(method)),
        };
        cx.wake_in(Duration::ZERO);
        Ok(json!({}))
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) => {
                let did = self.ui.paste(&text);
                self.did(did)
            }
            Event::Shown(shown) => {
                self.shown = shown;
                if shown {
                    (self.due, self.stale) = (true, true);
                } else {
                    // Nobody looks, so nothing has to be followed.
                    (self.log, self.events, self.measuring) = (None, None, None);
                }
                shown
            }
            _ => return,
        };
        if changed {
            cx.redraw();
        }
        cx.wake_in(Duration::ZERO);
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let mut changed = self.work();
        changed |= self.refreshed();
        changed |= self.has_read();
        changed |= self.measure();
        changed |= self.ui.tidy();
        let old = matches!(self.target, Target::Processes(_)) && self.read.elapsed() > PROCESSES;
        self.stale |= old && self.reading.is_none();
        self.refresh();
        self.read();
        if changed && self.shown {
            cx.redraw();
        }
        let soon = self.looking.is_some() || self.reading.is_some();
        // A command may take long, and a log is read as it comes.
        let fresh = self
            .runner
            .age()
            .is_some_and(|a| a < Duration::from_secs(1));
        cx.wake_in(if soon || fresh {
            SOON
        } else if self.log.is_some() || self.runner.what().is_some() {
            SOON * 5
        } else {
            SELDOM
        });
    }

    fn draw(&self, buffer: &mut Buffer) {
        self.ui.draw(buffer);
    }
}
