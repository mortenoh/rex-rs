use std::cell::Cell as Shared;
use std::path::PathBuf;
use std::time::Duration;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::Span;
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Key, Method, Mouse, Picture, Room, Spec};
use rex_draw::{Theme, scale};
use rex_widgets::{Action, Cell, Column, Field as Input, List, Table};
use serde::{Deserialize, Serialize};

use crate::duck::{self, Job, Rows};
use crate::files;
use crate::histogram::{self, Drawing};
use crate::sql::{self, Field, Filter, Source, Type};

/// The number of rows to load at a time, some of them above the visible ones.
const PAGE: usize = 300;
const BEFORE: usize = 100;
/// How often to look for results while queries run.
const POLL: Duration = Duration::from_millis(15);
/// Queries that take longer than this are mentioned in the title.
const SLOW: Duration = Duration::from_millis(400);
/// The rows above the table or list: the title, and the search or filter.
const ABOVE: u16 = 2;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    path: Option<String>,
    sql: Option<String>,
    theme: Theme,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
    table: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    sql: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Change {
    search: Option<String>,
    condition: Option<String>,
    sort: Option<String>,
    descending: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chart {
    column: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The folder or file to choose from.
    root: String,
    theme: Theme,
    source: Option<Source>,
    filter: Filter,
}

/// Which input line has the focus.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Typing {
    Search,
    Condition,
}

/// What covers the table.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    Record,
    Chart,
}

/// Rows that have been loaded.
#[derive(Default)]
struct Page {
    from: usize,
    rows: Vec<Vec<Option<String>>>,
}

pub struct Viewer {
    state: State,
    /// Files, or the tables of a database.
    list: List,
    /// The database whose tables are in the list, and the schema and name of each.
    database: Option<(String, Vec<(String, String)>)>,
    fields: Vec<Field>,
    table: Table,
    /// The number of matching rows, once counted.
    count: Option<usize>,
    page: Page,
    record: Vec<Option<String>>,
    /// The number of lines scrolled down in the record.
    down: usize,
    drawing: Option<Drawing>,
    over: Option<Over>,
    typing: Option<Typing>,
    input: Input,
    error: Option<String>,

    find: Option<Job<Vec<String>>>,
    tables: Option<Job<Rows>>,
    /// A table to open as soon as the tables of the database are known.
    wanted: Option<String>,
    describe: Option<Job<Rows>>,
    counting: Option<Job<Rows>>,
    /// The page being loaded, and its first row.
    loading: Option<(usize, Job<Rows>)>,
    reading: Option<Job<Rows>>,
    charting: Option<Job<Rows>>,

    size: Shared<Rect>,
}

/// Takes a finished result out of its job.
fn finished<T: Send + 'static>(job: &mut Option<Job<T>>) -> Option<Result<T, String>> {
    let result = job.as_ref()?.poll()?;
    *job = None;
    Some(result)
}

/// The cells of a row whose columns are named by position.
fn cells(row: &serde_json::Map<String, Value>, count: usize) -> Vec<Option<String>> {
    let cell = |i: usize| match row.get(&i.to_string()) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    (0..count).map(cell).collect()
}

fn text(row: &serde_json::Map<String, Value>, name: &str) -> String {
    row.get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

impl Viewer {
    /// Shows the files to choose from, or opens the root itself if it is a file.
    fn browse(&mut self) {
        self.close();
        self.database = None;
        self.list = List::default();
        let root = files::expand(&self.state.root);
        self.find = Some(Job::new(move || files::find(&root)));
    }

    fn close(&mut self) {
        self.state.source = None;
        self.state.filter = Filter::default();
        self.fields.clear();
        self.forget();
        self.table = Table::default();
        self.describe = None;
        (self.over, self.typing, self.error) = (None, None, None);
        (self.tables, self.wanted) = (None, None);
    }

    /// Drops the loaded rows after the filter or source has changed.
    fn forget(&mut self) {
        (self.count, self.page) = (None, Page::default());
        (self.counting, self.loading) = (None, None);
        (self.reading, self.charting) = (None, None);
        self.drawing = None;
        self.record.clear();
    }

    fn open_path(&mut self, path: &str, table: Option<String>) {
        self.close();
        if files::is_database(path) {
            self.list = List::default();
            self.database = Some((path.to_owned(), Vec::new()));
            self.tables = Some(duck::query(sql::tables(path)));
            self.wanted = table;
        } else {
            self.open(Source::File(path.to_owned()));
        }
    }

    fn open(&mut self, source: Source) {
        self.describe = Some(duck::query(source.describe()));
        self.state.source = Some(source);
    }

    fn open_selected(&mut self) {
        let Some(i) = self.list.selected() else {
            return;
        };
        if let Some((file, tables)) = &self.database {
            let (schema, table) = tables[i].clone();
            let file = file.clone();
            self.close();
            self.open(Source::Table {
                file,
                schema,
                table,
            });
        } else {
            let path = files::expand(&self.state.root).join(self.list.name(i));
            self.open_path(&path.to_string_lossy(), None);
        }
    }

    /// Goes back to the list that the data was chosen from.
    fn back(&mut self) {
        match self.state.source.take() {
            Some(Source::Table { file, .. }) => self.open_path(&file, None),
            _ => self.browse(),
        }
    }

    /// Loads the data again after the filter has changed. The old rows stay until the new
    /// ones arrive, so that the table does not flash while typing a search.
    fn refresh(&mut self) {
        self.error = None;
        let old = std::mem::take(&mut self.page);
        self.forget();
        self.page = old;
        self.table.select(0, self.table.selected().1);
        self.mark_sorted();
        let Some(source) = &self.state.source else {
            return;
        };
        if self.fields.is_empty() {
            return;
        }
        let count = source.count(&self.state.filter, &self.fields);
        self.counting = Some(duck::query(count));
        self.load(0);
        if self.over == Some(Over::Chart) {
            self.chart();
        }
    }

    fn mark_sorted(&mut self) {
        for column in &mut self.table.columns {
            column.mark = match &self.state.filter.sort {
                Some((name, down)) if *name == column.name => [" ↑", " ↓"][usize::from(*down)],
                _ => "",
            };
        }
    }

    fn load(&mut self, from: usize) {
        if let Some(source) = &self.state.source {
            let sql = source.page(&self.state.filter, &self.fields, from, PAGE);
            self.loading = Some((from, duck::query(sql)));
        }
    }

    /// Loads the visible rows unless they are already here or on their way.
    fn fill(&mut self) {
        let visible = self.table.visible();
        let covers = |from: usize, len: usize| from <= visible.start && visible.end <= from + len;
        let coming = self.loading.as_ref().map(|l| l.0);
        if visible.is_empty()
            || covers(self.page.from, self.page.rows.len())
            || coming.is_some_and(|from| covers(from, PAGE))
        {
            return;
        }
        self.load(visible.start.saturating_sub(BEFORE));
    }

    fn read_record(&mut self) {
        self.record.clear();
        self.down = 0;
        if let Some(source) = &self.state.source {
            let row = self.table.selected().0;
            let sql = source.record(&self.state.filter, &self.fields, row);
            self.reading = Some(duck::query(sql));
        }
        self.over = Some(Over::Record);
    }

    fn chart(&mut self) {
        self.drawing = None;
        let column = self.table.selected().1;
        if let (Some(source), Some(field)) = (&self.state.source, self.fields.get(column)) {
            let bins = match field.kind {
                // As many values as there are rows for.
                Type::Other => usize::from(self.body().height).saturating_sub(2).max(5),
                Type::Integer => histogram::INTEGER_BINS,
                _ => histogram::BINS,
            };
            let sql = source.distribution(&self.state.filter, &self.fields, column, bins);
            self.charting = Some(duck::query(sql));
        }
        self.over = Some(Over::Chart);
    }

    fn sort(&mut self, column: usize) {
        let Some(name) = self.fields.get(column).map(|f| f.name.clone()) else {
            return;
        };
        let sort = &mut self.state.filter.sort;
        *sort = match sort.take() {
            Some((old, false)) if old == name => Some((name, true)),
            Some((old, true)) if old == name => None,
            _ => Some((name, false)),
        };
        self.refresh();
    }

    /// Takes the results of finished queries. Returns whether anything changed.
    fn collect(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = finished(&mut self.find) {
            changed = true;
            match result {
                Ok(names) if names.is_empty() => {
                    self.error = Some(format!("No data files in {}", self.state.root));
                }
                Ok(names) => self.list.set_names(names),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(result) = finished(&mut self.tables) {
            changed = true;
            self.got_tables(result);
        }
        if let Some(result) = finished(&mut self.describe) {
            changed = true;
            self.got_fields(result);
        }
        if let Some(result) = finished(&mut self.counting) {
            changed = true;
            match result {
                Ok(rows) => {
                    let n = rows.first().and_then(|r| r["n"].as_u64()).unwrap_or(0);
                    self.count = Some(n as usize);
                    self.table.set_count(n as usize);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some((from, job)) = &self.loading
            && let Some(result) = job.poll()
        {
            changed = true;
            let from = *from;
            self.loading = None;
            match result {
                Ok(rows) => {
                    let rows: Vec<_> = rows.iter().map(|r| cells(r, self.fields.len())).collect();
                    if self.count.is_none() {
                        // Show the first rows without waiting for the count.
                        self.table.set_count(from + rows.len());
                    }
                    self.page = Page { from, rows };
                }
                Err(e) => {
                    self.page = Page::default();
                    self.table.set_count(0);
                    self.error = Some(e);
                }
            }
        }
        if let Some(result) = finished(&mut self.reading) {
            changed = true;
            match result {
                Ok(rows) => {
                    let row = rows.first().map(|r| cells(r, self.fields.len()));
                    self.record = row.unwrap_or_default();
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(result) = finished(&mut self.charting) {
            changed = true;
            match (result, self.fields.get(self.table.selected().1)) {
                (Ok(rows), Some(field)) => {
                    self.drawing = Some(histogram::draw(field, &rows, self.state.theme));
                }
                (Err(e), _) => self.error = Some(e),
                _ => {}
            }
        }
        changed
    }

    fn got_tables(&mut self, result: Result<Rows, String>) {
        let rows = match result {
            Ok(rows) => rows,
            Err(e) => return self.error = Some(e),
        };
        let Some((_, tables)) = &mut self.database else {
            return;
        };
        *tables = rows
            .iter()
            .map(|r| (text(r, "schema"), text(r, "name")))
            .collect();
        let name = |t: &(String, String)| match t.0.as_str() {
            "main" => t.1.clone(),
            schema => format!("{schema}.{}", t.1),
        };
        let names: Vec<_> = tables.iter().map(name).collect();
        if names.is_empty() {
            self.error = Some("This database has no tables".into());
        }
        let wanted = self.wanted.take();
        let at = wanted.as_ref().map(|w| names.iter().position(|n| n == w));
        self.list.set_names(names);
        match (at, wanted) {
            (Some(Some(at)), _) => {
                self.list.select(at);
                self.open_selected();
            }
            (Some(None), Some(wanted)) => {
                self.error = Some(format!("There is no table {wanted:?}"));
            }
            _ => {}
        }
    }

    fn got_fields(&mut self, result: Result<Rows, String>) {
        let rows = match result {
            Ok(rows) => rows,
            Err(e) => return self.error = Some(e),
        };
        let field = |r: &serde_json::Map<String, Value>| {
            let written = text(r, "column_type");
            Field {
                name: text(r, "column_name"),
                kind: Type::parse(&written),
                written,
            }
        };
        self.fields = rows.iter().map(field).collect();
        let column = |f: &Field| Column {
            name: f.name.clone(),
            right: f.kind.is_number(),
            mark: "",
        };
        self.table = Table::new(self.fields.iter().map(column).collect());
        self.refresh();
    }

    fn is_busy(&self) -> bool {
        self.age().is_some()
    }

    /// How long the oldest running query has taken so far.
    fn age(&self) -> Option<Duration> {
        let queries = [
            &self.tables,
            &self.describe,
            &self.counting,
            &self.reading,
            &self.charting,
        ];
        let ages = queries.into_iter().flatten().map(Job::age);
        let ages = ages.chain(self.loading.as_ref().map(|l| l.1.age()));
        ages.chain(self.find.as_ref().map(Job::age)).max()
    }

    fn after(&mut self, cx: &mut Cx<'_>) {
        if self.state.source.is_some() && self.over.is_none() {
            self.fill();
        }
        if self.is_busy() {
            cx.wake_in(POLL);
        }
    }

    fn key(&mut self, key: &Key) -> bool {
        if !key.is_down() {
            return false;
        }
        if self.state.source.is_none() {
            let action = self.list.key(key);
            if action == Action::None && key.name() == "escape" {
                // From the tables back to the files, or look for new files.
                self.browse();
                return true;
            }
            return self.act_on_list(action);
        }
        if self.typing.is_some() {
            return self.key_in_input(key);
        }
        match self.over {
            Some(Over::Record) => return self.key_in_record(key),
            Some(Over::Chart) => return self.key_in_chart(key),
            None => {}
        }
        match key.name().as_str() {
            "/" => self.start_typing(Typing::Search),
            "w" => self.start_typing(Typing::Condition),
            "s" => self.sort(self.table.selected().1),
            "c" => self.chart(),
            "backspace" => self.back(),
            "escape" if self.state.filter != Filter::default() => {
                self.state.filter = Filter::default();
                self.refresh();
            }
            "escape" => self.back(),
            _ => match self.table.key(key) {
                Action::None => return false,
                Action::Open => self.read_record(),
                _ => {}
            },
        }
        true
    }

    fn act_on_list(&mut self, action: Action) -> bool {
        match action {
            Action::None => return false,
            Action::Open => self.open_selected(),
            _ => {}
        }
        true
    }

    fn start_typing(&mut self, typing: Typing) {
        self.input.text = match typing {
            Typing::Search => self.state.filter.search.clone(),
            Typing::Condition => self.state.filter.condition.clone(),
        };
        self.typing = Some(typing);
    }

    fn key_in_input(&mut self, key: &Key) -> bool {
        match key.name().as_str() {
            "enter" => {
                if self.typing == Some(Typing::Condition) {
                    self.state.filter.condition = self.input.text.clone();
                    self.refresh();
                }
                self.typing = None;
            }
            "escape" => {
                if self.typing == Some(Typing::Search) && !self.input.text.is_empty() {
                    self.state.filter.search.clear();
                    self.refresh();
                }
                self.typing = None;
            }
            _ => {
                if !self.input.key(key) {
                    return false;
                }
                self.typed();
            }
        }
        true
    }

    /// A search is shown while typing. A condition only makes sense when it is complete.
    fn typed(&mut self) {
        if self.typing == Some(Typing::Search) {
            self.state.filter.search = self.input.text.clone();
            self.refresh();
        }
    }

    fn key_in_record(&mut self, key: &Key) -> bool {
        match key.name().as_str() {
            "escape" | "enter" | "backspace" => self.over = None,
            "page_down" => self.down += 10,
            "page_up" => self.down = self.down.saturating_sub(10),
            "arrow_up" | "arrow_down" => {
                if self.table.key(key) == Action::None {
                    return false;
                }
                self.read_record();
            }
            _ => return false,
        }
        true
    }

    fn key_in_chart(&mut self, key: &Key) -> bool {
        match key.name().as_str() {
            "escape" | "enter" | "backspace" | "c" => self.over = None,
            "arrow_left" | "arrow_right" => {
                if self.table.key(key) == Action::None {
                    return false;
                }
                self.chart();
            }
            _ => return false,
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        if self.state.source.is_none() {
            let action = self.list.mouse(mouse);
            return self.act_on_list(action);
        }
        match self.over {
            Some(Over::Record) => match mouse.what {
                Click::WheelDown => self.down += 3,
                Click::WheelUp => self.down = self.down.saturating_sub(3),
                _ => return false,
            },
            Some(Over::Chart) => {
                let area = self.body();
                let Some(Drawing::Chart(chart)) = &mut self.drawing else {
                    return false;
                };
                if !matches!(mouse.what, Click::Move | Click::Left) {
                    return false;
                }
                let at = chart.x_at(area, mouse.column);
                let cursor = at.and_then(|x| chart.nearest(x));
                return std::mem::replace(&mut chart.cursor, cursor) != cursor;
            }
            None => match self.table.mouse(mouse) {
                Action::None => return false,
                Action::Open => self.read_record(),
                Action::Heading(column) => self.sort(column),
                Action::Changed => {}
            },
        }
        true
    }

    /// The area between the title and the hints.
    fn body(&self) -> Rect {
        let area = self.size.get();
        let height = area.height.saturating_sub(ABOVE + 1);
        Rect::new(area.x, area.y + ABOVE, area.width, height).intersection(area)
    }

    fn title(&self) -> String {
        let mut title = match (&self.state.source, &self.database) {
            (Some(Source::File(file)), _) => {
                let root = files::expand(&self.state.root);
                let path = PathBuf::from(file);
                let short = path.strip_prefix(&root).ok();
                let short = short.filter(|p| !p.as_os_str().is_empty());
                let name = path.file_name().unwrap_or_default();
                short
                    .map_or(name.to_string_lossy(), |p| p.to_string_lossy())
                    .into_owned()
            }
            (Some(Source::Table { schema, table, .. }), _) if schema == "main" => table.clone(),
            (Some(Source::Table { schema, table, .. }), _) => format!("{schema}.{table}"),
            (Some(Source::Query(_)), _) => "Query".into(),
            (None, Some((file, _))) => {
                format!("{} tables   {}", self.list.len(), files::shorten(file))
            }
            (None, None) => format!(
                "{} of {} files   {}",
                self.list.found().len(),
                self.list.len(),
                files::shorten(&self.state.root)
            ),
        };
        if self.state.source.is_some() && !self.fields.is_empty() {
            let count = match self.count {
                Some(n) => scale::number(n as f64),
                None => "...".into(),
            };
            let place = self.fields.get(self.table.selected().1);
            title += &format!("   {count} rows, {} columns", self.fields.len());
            if let Some(field) = place {
                let mut written = field.written.clone();
                if written.chars().count() > 30 {
                    written = written.chars().take(29).chain(['…']).collect();
                }
                title += &format!("   {}: {written}", field.name);
            }
        }
        if self.age().is_some_and(|age| age > SLOW) {
            title += "   working...";
        }
        title
    }

    /// The line under the title: what is being typed, or the filter in use.
    fn draw_filter(&self, buffer: &mut Buffer, area: Rect) {
        let put = |buffer: &mut Buffer, text: &str, style: Style| {
            // Keep the end visible, which is where the text is being typed.
            let room = usize::from(area.width.saturating_sub(2));
            let skip = text.chars().count().saturating_sub(room);
            let text: String = text.chars().skip(skip).collect();
            buffer.set_stringn(area.x + 1, area.y, text, room, style);
        };
        let (cyan, dim) = (Style::new().fg(Color::Cyan), Style::new().dim());
        if self.state.source.is_none() {
            match self.list.search() {
                "" => put(buffer, "Search: _ type part of a name", cyan),
                text => put(buffer, &format!("Search: {text}_"), cyan.bold()),
            }
            return;
        }
        let filter = &self.state.filter;
        match self.typing {
            Some(Typing::Search) => put(
                buffer,
                &format!("Search in all columns: {}_", self.input.text),
                cyan.bold(),
            ),
            Some(Typing::Condition) => {
                let text = match self.input.text.as_str() {
                    "" => "Where: _ an SQL condition, such as price > 100".to_owned(),
                    text => format!("Where: {text}_"),
                };
                put(buffer, &text, cyan.bold());
            }
            None => {
                let mut parts = Vec::new();
                if !filter.search.is_empty() {
                    parts.push(format!("Search: {}", filter.search));
                }
                if !filter.condition.is_empty() {
                    parts.push(format!("Where: {}", filter.condition));
                }
                if parts.is_empty()
                    && let Some(Source::Query(sql)) = &self.state.source
                {
                    parts.push(sql.split_whitespace().collect::<Vec<_>>().join(" "));
                }
                put(buffer, &parts.join("   "), dim);
            }
        }
    }

    /// Every column of the selected row on lines of its own.
    fn draw_record(&self, buffer: &mut Buffer, area: Rect) {
        let names = self.fields.iter().map(|f| Span::raw(&f.name).width());
        let names = names
            .max()
            .unwrap_or(0)
            .min(30)
            .min(area.width as usize / 3);
        let room = usize::from(area.width).saturating_sub(names + 4).max(1);
        let mut lines: Vec<(&str, String, bool)> = Vec::new();
        for (field, value) in self.fields.iter().zip(&self.record) {
            let mut name = field.name.as_str();
            let Some(value) = value else {
                lines.push((name, "-".into(), true));
                continue;
            };
            for line in value.split('\n') {
                let chars: Vec<char> = line.chars().filter(|c| !c.is_control()).collect();
                for part in chars
                    .chunks(room)
                    .chain(chars.is_empty().then_some(&[][..]))
                {
                    lines.push((name, part.iter().collect(), false));
                    name = "";
                }
            }
        }
        let rows = usize::from(area.height);
        let skip = self.down.min(lines.len().saturating_sub(rows));
        for ((name, value, dim), y) in lines.iter().skip(skip).zip(area.y..area.bottom()) {
            buffer.set_stringn(area.x + 1, y, name, names, Style::new().dim());
            let style = if *dim {
                Style::new().dim()
            } else {
                Style::new()
            };
            let x = area.x + 3 + names as u16;
            buffer.set_stringn(x, y, value, room, style);
        }
    }

    fn hints(&self) -> &'static str {
        match (&self.state.source, self.typing, self.over) {
            (None, ..) if self.database.is_some() => {
                "type to search   enter or second click: open   esc: back to files"
            }
            (None, ..) => "type to search   enter or second click: open   esc: clear or refresh",
            (_, Some(Typing::Search), _) => "enter: keep   esc: clear",
            (_, Some(Typing::Condition), _) => "enter: apply   esc: cancel",
            (_, _, Some(Over::Record)) => "up/down: other rows   scroll: read on   esc: back",
            (_, _, Some(Over::Chart)) => "left/right: other columns   mouse: values   esc: back",
            _ => "/: search   w: where   s: sort   c: chart   enter: whole row   esc: back",
        }
    }

    fn status(&self) -> Value {
        let (row, column) = self.table.selected();
        let from = self.table.visible().start;
        let shown = self.page.rows.iter().enumerate();
        let shown = shown.filter(|(i, _)| self.table.visible().contains(&(self.page.from + i)));
        let shown: Vec<_> = shown.map(|r| r.1).collect();
        let columns = self.fields.iter();
        let columns = columns.map(|f| json!({"name": f.name, "type": f.written}));
        json!({
            "source": self.state.source,
            "filter": self.state.filter,
            "columns": columns.collect::<Vec<_>>(),
            "count": self.count,
            "selected": {"row": row, "column": column},
            "first_visible_row": from,
            "visible_rows": shown,
            "busy": self.is_busy(),
            "error": self.error,
        })
    }

    fn column(&self, name: &str) -> Result<usize, Error> {
        let at = self.fields.iter().position(|f| f.name == name);
        at.ok_or_else(|| Error::not_found(format!("no column {name:?}")))
    }
}

impl Block for Viewer {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = |text: &str| json!({"type": "string", "description": text});
        let maybe = |text: &str| json!({"type": ["string", "null"], "description": text});
        Spec::new(
            "demo.rust.data",
            "Data",
            "A viewer for Parquet, CSV, JSON and DuckDB files.",
        )
        .options(json!({
            "path": string("A folder to choose files from, a single file, a URL, or a pattern such as sales/*.parquet. Defaults to ~/data."),
            "sql": string("Show the result of this DuckDB query instead."),
            "theme": {"type": "string", "enum": ["dark", "light"], "description": "The colors of charts. Defaults to dark."},
        }))
        .mouse_movement()
        .method(Method::new("open", "Open a file.").args(json!({
            "path": string("A file, a URL, or a pattern such as sales/*.parquet."),
            "table": maybe("The table to open in a database file."),
        })))
        .method(
            Method::new("query", "Show the result of a DuckDB query.")
                .args(json!({"sql": string("A SELECT statement.")})),
        )
        .method(
            Method::new("filter", "Change which rows are shown, and in which order.").args(json!({
                "search": maybe("Show rows where any column contains this text."),
                "condition": maybe("Show rows that match this SQL condition."),
                "sort": maybe("The column to sort by. Empty for the original order."),
                "descending": {"type": ["boolean", "null"]},
            })),
        )
        .method(
            Method::new("chart", "Show a chart of the values in a column.")
                .args(json!({"column": maybe("Defaults to the selected column.")})),
        )
        .method(
            Method::new("status", "Get what is shown, including the visible rows.")
                .returns_anything(),
        )
    }

    fn new(options: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        let restored = saved.is_some();
        let mut state = saved.unwrap_or_default();
        if !restored {
            state.theme = options.theme;
            state.root = options.path.unwrap_or_else(|| "~/data".into());
        }
        let mut viewer = Self {
            state,
            list: List::default(),
            database: None,
            fields: Vec::new(),
            table: Table::default(),
            count: None,
            page: Page::default(),
            record: Vec::new(),
            down: 0,
            drawing: None,
            over: None,
            typing: None,
            input: Input::default(),
            error: None,
            find: None,
            tables: None,
            wanted: None,
            describe: None,
            counting: None,
            loading: None,
            reading: None,
            charting: None,
            size: Rect::ZERO.into(),
        };
        let root = viewer.state.root.clone();
        let is_pattern = root.contains("://") || root.contains('*');
        let single = is_pattern || files::expand(&root).is_file();
        if let Some(source) = viewer.state.source.clone() {
            // Keeps the saved filter.
            viewer.open(source);
        } else if let Some(sql) = options.sql.filter(|_| !restored) {
            viewer.open(Source::Query(sql));
        } else if single {
            let path = files::expand(&root);
            // The list then shows the other files in the same folder.
            if !is_pattern && let Some(dir) = path.parent() {
                viewer.state.root = dir.to_string_lossy().into_owned();
            }
            viewer.open_path(&path.to_string_lossy(), None);
        } else {
            viewer.browse();
        }
        cx.wake_in(POLL);
        Ok(viewer)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        let result = match method {
            "open" => {
                let Open { path, table } =
                    serde_json::from_value(args).map_err(Error::bad_request)?;
                self.open_path(&files::expand(&path).to_string_lossy(), table);
                json!({})
            }
            "query" => {
                let Query { sql } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.close();
                self.open(Source::Query(sql));
                json!({})
            }
            "filter" => {
                let new: Change = serde_json::from_value(args).map_err(Error::bad_request)?;
                let mut filter = self.state.filter.clone();
                if let Some(sort) = new.sort {
                    filter.sort = if sort.is_empty() {
                        None
                    } else {
                        self.column(&sort)?;
                        Some((sort, false))
                    };
                }
                if let (Some(down), Some(sort)) = (new.descending, &mut filter.sort) {
                    sort.1 = down;
                }
                filter.search = new.search.unwrap_or(filter.search);
                filter.condition = new.condition.unwrap_or(filter.condition);
                self.state.filter = filter;
                self.refresh();
                json!({})
            }
            "chart" => {
                let Chart { column } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let row = self.table.selected().0;
                if let Some(name) = column {
                    let column = self.column(&name)?;
                    self.table.select(row, column);
                }
                self.chart();
                json!({})
            }
            "status" => return Ok(self.status()),
            _ => return Err(Error::method_not_found(method)),
        };
        cx.redraw();
        self.after(cx);
        Ok(result)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) if self.state.source.is_none() => {
                self.list.paste(&text);
                true
            }
            Event::Paste(text) if self.typing.is_some() => {
                self.input.paste(&text);
                self.typed();
                true
            }
            _ => false,
        };
        if changed {
            cx.redraw();
            self.after(cx);
        }
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let slow = self.age().is_some_and(|a| a > SLOW && a < SLOW + POLL * 3);
        if self.collect() || slow {
            cx.redraw();
        }
        self.after(cx);
    }

    fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        self.size.set(area);
        if area.height < ABOVE + 2 || area.width < 4 {
            return;
        }
        let row = |y: u16| Rect::new(area.x, y, area.width, 1);
        let room = usize::from(area.width - 2);
        buffer.set_stringn(area.x + 1, area.y, self.title(), room, Style::new().bold());
        self.draw_filter(buffer, row(area.y + 1));
        let body = self.body();
        match (&self.state.source, self.over) {
            (None, _) => self.list.draw(buffer, body),
            (_, Some(Over::Record)) => self.draw_record(buffer, body),
            (_, Some(Over::Chart)) => match &self.drawing {
                Some(Drawing::Chart(chart)) => chart.draw(buffer, body),
                Some(Drawing::Ranking(ranking)) => ranking.draw(buffer, body),
                None => {}
            },
            _ => self.table.draw(buffer, body, |row, column| {
                let row = row.checked_sub(self.page.from);
                match row.and_then(|r| self.page.rows.get(r)) {
                    None => Cell::Loading,
                    Some(cells) => match cells.get(column) {
                        Some(Some(text)) => Cell::Text(text),
                        _ => Cell::Null,
                    },
                }
            }),
        }
        let foot = area.bottom() - 1;
        let (text, style) = match &self.error {
            Some(error) => (error.as_str(), Style::new().fg(Color::Red)),
            None => (self.hints(), Style::new().dim()),
        };
        buffer.set_stringn(area.x + 1, foot, text, room, style);
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        if self.state.source.is_none() || self.over != Some(Over::Chart) {
            return None;
        }
        match self.drawing.as_ref()? {
            Drawing::Chart(chart) => chart.picture(self.body(), room),
            Drawing::Ranking(ranking) => ranking.picture(self.body(), room),
        }
    }
}
