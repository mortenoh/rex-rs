//! Uses the block the way a person and a script do, with real files and DuckDB, on a
//! simulated Rex server.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use rex_block::serde_json::{Value, json};
use rex_block::testing::{Pane, Rex};

struct Test {
    rex: Rex,
    dir: PathBuf,
}

impl Test {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("rex-data-{}-{count}", process::id()));
        fs::create_dir_all(dir.join("more")).unwrap();
        fs::write(
            dir.join("cities.csv"),
            "name,people,founded,note\n\
             Oslo,709000,1048-01-01,capital\n\
             Bergen,289000,1070-01-01,\n\
             Trondheim,212000,0997-01-01,\"it's, well, north\"\n",
        )
        .unwrap();
        fs::write(dir.join("readme.txt"), "not data").unwrap();
        fs::write(dir.join("more/broken.parquet"), "not parquet").unwrap();
        let test = Self {
            rex: Rex::start(crate::plugin()),
            dir,
        };
        test.duckdb(
            "COPY (SELECT i AS id, 'name ' || i AS name, i % 3 = 0 AS third, \
             CASE WHEN i % 4 > 0 THEN i / 2 END AS half \
             FROM range(100000) t(i)) TO 'many.parquet'",
        );
        test.duckdb(
            "ATTACH 'shop.duckdb' AS s; CREATE TABLE s.orders AS SELECT 7 AS amount; \
             CREATE SCHEMA s.old; CREATE TABLE s.old.items AS SELECT 'chair' AS item",
        );
        test
    }

    fn duckdb(&self, sql: &str) {
        let status = Command::new("duckdb")
            .args(["-init", "/dev/null", "-c", sql])
            .current_dir(&self.dir)
            .status();
        let status = status.expect("these tests need the duckdb program");
        assert!(status.success());
    }

    fn open(&self, path: &str) -> Pane {
        let options = json!({"path": self.dir.join(path)});
        self.rex.open("demo.rust.data", options)
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn row(pane: &Pane, row: usize) -> String {
    let text = pane.text();
    let words = text.lines().nth(row).unwrap_or_default().split_whitespace();
    words.collect::<Vec<_>>().join(" ")
}

fn keys(pane: &Pane, keys: &str) {
    for key in keys.chars() {
        pane.key(&key.to_string());
    }
}

fn status(pane: &Pane) -> Value {
    pane.call("status", json!({})).unwrap()
}

#[test]
fn a_file_is_chosen_searched_and_sorted() {
    let test = Test::new();
    let pane = test.open("");
    pane.wait_for("4 of 4 files");
    keys(&pane, "cit");
    pane.wait_for("1 of 4 files");
    pane.key("enter");
    pane.wait_for("cities.csv   3 rows, 4 columns   name: VARCHAR");
    assert_eq!(row(&pane, 2), "name people founded note");
    // The rows can arrive after their number.
    pane.wait(|p| row(p, 3) == "1 Oslo 709000 1048-01-01 capital");
    assert_eq!(row(&pane, 4), "2 Bergen 289000 1070-01-01 -");

    // Search looks in every column, with text that has to be quoted.
    keys(&pane, "/IT'S");
    pane.wait_for("cities.csv   1 rows");
    pane.wait(|p| row(p, 3).starts_with("1 Trondheim"));
    pane.key("escape");
    pane.wait_for("cities.csv   3 rows");

    // Ascending, descending, and the original order again.
    pane.key("arrow_right");
    pane.key("s");
    pane.wait(|p| row(p, 2).contains("people ↑") && row(p, 3).contains("Trondheim"));
    pane.key("s");
    pane.wait(|p| row(p, 2).contains("people ↓") && row(p, 3).contains("Oslo"));
    pane.key("s");
    pane.wait(|p| row(p, 2).contains("people founded"));

    keys(&pane, "wpeople < 300000 -- a comment");
    pane.key("enter");
    pane.wait_for("cities.csv   2 rows");
    pane.wait(|p| row(p, 3).contains("Bergen"));
    keys(&pane, "w");
    for _ in 0..40 {
        pane.key("backspace");
    }
    keys(&pane, "nope");
    pane.key("enter");
    pane.wait(|p| p.text().contains("Error") && p.text().contains("nope"));
    // Escape first clears the filter and then returns to the files.
    pane.key("escape");
    pane.wait_for("cities.csv   3 rows");
    pane.wait(|p| !p.text().contains("Error"));
    pane.key("escape");
    pane.wait_for("4 of 4 files");
}

#[test]
fn a_large_file_is_loaded_where_it_is_looked_at() {
    let test = Test::new();
    let pane = test.open("many.parquet");
    pane.wait_for("many.parquet   100,000 rows");
    pane.key("end");
    pane.wait_for("name 99999");
    assert_eq!(row(&pane, 22), "100000 99999 name 99999 true 49999.5");
    pane.key("home");
    pane.wait_for("name 7 ");
    pane.scroll(20, 5, 10);
    pane.wait(|p| row(p, 3).starts_with("61 60 name 60"));
    // Clicking a heading sorts, and a second click on a row shows all of it.
    pane.click(9, 2);
    pane.click(9, 2);
    pane.wait(|p| row(p, 3) == "1 99999 name 99999 true 49999.5");
    pane.click(9, 4);
    pane.click(9, 4);
    pane.wait(|p| row(p, 2) == "id 99998" && row(p, 5) == "half 49999.0");
    pane.key("arrow_down");
    pane.wait(|p| row(p, 2) == "id 99997");
    // The view survives a restart.
    test.rex.restart();
    pane.wait(|p| row(p, 3).starts_with("1 99999"));
}

#[test]
fn columns_have_charts() {
    let test = Test::new();
    let pane = test.open("many.parquet");
    pane.wait_for("name 7 ");
    pane.key("c");
    pane.wait_for("id   0 to 99,999, mean 50,000   none missing");
    pane.wait(|p| p.picture().is_some());
    pane.point(40, 10);
    pane.wait_for("rows 1,250");
    pane.key("arrow_right");
    pane.wait_for("most common values, 99,981 rows have others");
    pane.key("arrow_right");
    pane.wait_for("third   all values   none missing");
    assert_eq!(row(&pane, 4), "false 66,666");
    pane.key("arrow_right");
    pane.wait_for("half   0.5 to 50,000");
    assert!(pane.text().contains("25% missing"));
    pane.key("escape");
    pane.wait(|p| p.picture().is_none() && p.text().contains("name 7 "));

    pane.call("open", json!({"path": test.dir.join("cities.csv")}))
        .unwrap();
    pane.wait_for("Bergen");
    pane.call("chart", json!({"column": "founded"})).unwrap();
    pane.wait_for("founded   0997-01-01 to 1070-01-01");
}

#[test]
fn a_database_has_tables() {
    let test = Test::new();
    let pane = test.open("shop.duckdb");
    pane.wait_for("2 tables");
    keys(&pane, "items");
    pane.key("enter");
    pane.wait_for("old.items   1 rows");
    pane.wait_for("chair");
    pane.key("escape");
    pane.wait_for("2 tables");
    pane.key("escape");
    pane.wait_for("4 of 4 files");
    let open = |table| json!({"path": test.dir.join("shop.duckdb"), "table": table});
    pane.call("open", open("orders")).unwrap();
    pane.wait_for("orders   1 rows, 1 columns   amount: INTEGER");
    pane.call("open", open("missing")).unwrap();
    pane.wait_for("There is no table \"missing\"");
}

#[test]
fn a_script_shows_a_query_and_reads_the_result() {
    let test = Test::new();
    let pane = test.open("cities.csv");
    pane.wait_for("Bergen");
    let sql = "SELECT i, i AS i FROM range(5) t(i); ";
    pane.call("query", json!({"sql": sql})).unwrap();
    pane.wait_for("Query   5 rows");
    let filter = json!({"sort": "i", "descending": true, "condition": "i > 1"});
    pane.call("filter", filter).unwrap();
    pane.wait(|p| status(p)["busy"] == false);
    let now = status(&pane);
    assert_eq!(now["count"], 3);
    assert_eq!(now["visible_rows"][0][0], "4");
    assert!(pane.call("filter", json!({"sort": "none"})).is_err());

    pane.call("query", json!({"sql": "SELECT broken"})).unwrap();
    pane.wait(|p| status(p)["busy"] == false);
    let error = status(&pane)["error"].as_str().unwrap().to_owned();
    assert!(error.contains("broken"), "{error}");
}

#[test]
fn problems_are_explained() {
    let test = Test::new();
    let pane = test.open("nowhere");
    pane.wait(|p| status(p)["error"].to_string().contains("No such file"));
    let pane = test.open("more/broken.parquet");
    pane.wait_for("broken.parquet");
    pane.wait_for("Error");
    pane.key("escape");
    pane.wait_for("1 of 1 files");
}
