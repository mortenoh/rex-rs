//! Builds the queries for a view of the data.

use serde::{Deserialize, Serialize};

/// Longer values are cut off in the table. The record view shows more.
const CELL: usize = 200;
const LONG: usize = 20_000;

pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

pub fn name(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Where the rows come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    File(String),
    Table {
        file: String,
        schema: String,
        table: String,
    },
    Query(String),
}

/// What to show of the data.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    /// Show only rows where some column contains this text.
    pub search: String,
    /// An SQL condition.
    pub condition: String,
    /// The column to sort by, and whether to sort in descending order.
    pub sort: Option<(String, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Integer,
    Number,
    /// A date or a time without a time zone.
    Date,
    /// A time with a time zone.
    Moment,
    Other,
}

impl Type {
    pub fn parse(name: &str) -> Self {
        let plain = name.split('(').next().unwrap_or(name);
        if name.ends_with(']') {
            return Self::Other;
        }
        match plain {
            "TINYINT" | "SMALLINT" | "INTEGER" | "BIGINT" | "HUGEINT" | "UTINYINT"
            | "USMALLINT" | "UINTEGER" | "UBIGINT" | "UHUGEINT" => Self::Integer,
            "FLOAT" | "DOUBLE" | "DECIMAL" => Self::Number,
            "DATE" | "TIMESTAMP" | "TIMESTAMP_S" | "TIMESTAMP_MS" | "TIMESTAMP_NS" => Self::Date,
            "TIMESTAMP WITH TIME ZONE" => Self::Moment,
            _ => Self::Other,
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Self::Integer | Self::Number)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// The type as DuckDB writes it.
    pub written: String,
    pub kind: Type,
}

fn attach(file: &str) -> String {
    format!("ATTACH {} AS file (READ_ONLY); ", quote(file))
}

/// Lists the tables and views of a database file.
pub fn tables(file: &str) -> String {
    format!(
        "{}SELECT schema_name AS schema, table_name AS name FROM duckdb_tables() \
         WHERE database_name = 'file' UNION ALL \
         SELECT schema_name, view_name FROM duckdb_views() \
         WHERE database_name = 'file' AND NOT internal ORDER BY ALL",
        attach(file)
    )
}

impl Source {
    /// Statements to run first, and the part after `FROM`. A line break before the
    /// closing parenthesis ends a comment in the user's SQL.
    fn parts(&self) -> (String, String) {
        match self {
            Self::File(file) => (String::new(), quote(file)),
            Self::Table {
                file,
                schema,
                table,
            } => (
                attach(file),
                format!("file.{}.{}", name(schema), name(table)),
            ),
            Self::Query(sql) => {
                let sql = sql.trim().trim_end_matches(';');
                (String::new(), format!("({sql}\n)"))
            }
        }
    }

    pub fn describe(&self) -> String {
        let (first, from) = self.parts();
        format!("{first}DESCRIBE FROM {from}")
    }

    fn select(&self, what: &str, filter: &Filter, fields: &[Field], rest: &str) -> String {
        let (first, from) = self.parts();
        let mut all = Vec::new();
        if !filter.condition.trim().is_empty() {
            all.push(format!("({}\n)", filter.condition));
        }
        let search = filter.search.trim().to_lowercase();
        if !search.is_empty() {
            let has = |f: &Field| {
                let text = format!("lower(CAST({} AS VARCHAR))", name(&f.name));
                format!("contains({text}, {})", quote(&search))
            };
            // NULL OR true is true, so empty cells do no harm.
            let any: Vec<_> = fields.iter().map(has).collect();
            all.push(format!("({})", any.join(" OR ")));
        }
        let filter = if all.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", all.join(" AND "))
        };
        format!("{first}SELECT {what} FROM {from}{filter}{rest}")
    }

    pub fn count(&self, filter: &Filter, fields: &[Field]) -> String {
        self.select("count(*) AS n", filter, fields, "")
    }

    /// Rows as text, with columns named by position because names can repeat.
    fn rows(
        &self,
        filter: &Filter,
        fields: &[Field],
        from: usize,
        n: usize,
        most: usize,
    ) -> String {
        let cells = fields.iter().enumerate().map(|(i, f)| {
            let cell = name(&f.name);
            format!("left(CAST({cell} AS VARCHAR), {most}) AS \"{i}\"")
        });
        let cells = cells.collect::<Vec<_>>().join(", ");
        let sort = filter
            .sort
            .as_ref()
            .map_or(String::new(), |(column, down)| {
                let way = if *down { "DESC" } else { "ASC" };
                format!(" ORDER BY {} {way} NULLS LAST", name(column))
            });
        let rest = format!("{sort} LIMIT {n} OFFSET {from}");
        self.select(&cells, filter, fields, &rest)
    }

    pub fn page(&self, filter: &Filter, fields: &[Field], from: usize, n: usize) -> String {
        self.rows(filter, fields, from, n, CELL)
    }

    pub fn record(&self, filter: &Filter, fields: &[Field], row: usize) -> String {
        self.rows(filter, fields, row, 1, LONG)
    }

    /// Counts for a chart of one column. Numbers and times return `lo`, `hi`, the bin
    /// width `step`, and a row for every bin that has values. Other types return the
    /// most common values. `total` and `empty` are the same in every row.
    pub fn distribution(
        &self,
        filter: &Filter,
        fields: &[Field],
        column: usize,
        bins: usize,
    ) -> String {
        let field = &fields[column];
        let cell = name(&field.name);
        let (first, _) = self.parts();
        let value = match field.kind {
            Type::Integer | Type::Number => format!("CAST({cell} AS DOUBLE)"),
            Type::Date | Type::Moment => format!("epoch({cell})"),
            Type::Other => format!("left(CAST({cell} AS VARCHAR), {CELL})"),
        };
        let inner = self.select(&format!("{value} AS v"), filter, fields, "");
        let inner = inner.strip_prefix(&first).unwrap_or(&inner);
        let all =
            "(SELECT count(*) FROM d) AS total, (SELECT count(*) FROM d WHERE v IS NULL) AS empty";
        if field.kind == Type::Other {
            return format!(
                "{first}WITH d AS MATERIALIZED ({inner}) \
                 SELECT v, count(*) AS n, {all} FROM d WHERE v IS NOT NULL \
                 GROUP BY v ORDER BY n DESC, v LIMIT {bins}"
            );
        }
        // Every bar has to count equally many integers, or some would look too high.
        let step = if field.kind == Type::Integer {
            format!("ceil((hi - lo + 1) / {bins})")
        } else {
            format!("CASE WHEN hi = lo THEN 1 ELSE (hi - lo) / {bins} END")
        };
        format!(
            "{first}WITH d AS MATERIALIZED ({inner}), \
             f AS (SELECT v FROM d WHERE isfinite(v)), \
             r AS (SELECT min(v) AS lo, max(v) AS hi, avg(v) AS mean FROM f), \
             s AS (SELECT *, {step} AS step FROM r) \
             SELECT least(floor((v - lo) / step), {bins} - 1) AS bin, count(*) AS n, \
             any_value(lo) AS lo, any_value(hi) AS hi, any_value(mean) AS mean, \
             any_value(step) AS step, {all} \
             FROM f, s GROUP BY bin ORDER BY bin"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_everything_that_comes_from_the_user() {
        let source = Source::File("it's.csv".into());
        let field = Field {
            name: "a\"b".into(),
            written: "VARCHAR".into(),
            kind: Type::Other,
        };
        let filter = Filter {
            search: "O'Neil".into(),
            sort: Some(("a\"b".into(), true)),
            ..Filter::default()
        };
        let sql = source.page(&filter, &[field], 10, 5);
        for part in [
            "FROM 'it''s.csv'",
            "'o''neil'",
            "ORDER BY \"a\"\"b\" DESC NULLS LAST LIMIT 5 OFFSET 10",
        ] {
            assert!(sql.contains(part), "{sql}");
        }
    }

    #[test]
    fn reads_types() {
        for (name, kind) in [
            ("BIGINT", Type::Integer),
            ("DECIMAL(18,3)", Type::Number),
            ("INTEGER[]", Type::Other),
            ("STRUCT(a INTEGER)", Type::Other),
            ("TIMESTAMP WITH TIME ZONE", Type::Moment),
            ("DATE", Type::Date),
        ] {
            assert_eq!(Type::parse(name), kind, "{name}");
        }
    }
}
