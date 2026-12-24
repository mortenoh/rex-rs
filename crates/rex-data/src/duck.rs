//! Runs queries with the `duckdb` program, each in its own process and thread. This way
//! a slow query never blocks the pane, and stopping it only takes ending the process.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::{env, thread};

use rex_block::Job;
use rex_block::serde_json::{self, Map, Value};

pub type Rows = Vec<Map<String, Value>>;

/// Rex may have been started without the search path of a login shell, so also look in
/// the usual places.
fn program() -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .chain([home.join(".duckdb/cli/latest"), home.join(".local/bin")])
        .map(|dir| dir.join("duckdb"))
        .find(|p| p.is_file())
}

/// Starts a query. If `sql` has several statements, only the last one may return rows.
pub fn query(sql: String) -> Job<Rows> {
    let child = Arc::new(Mutex::new(None));
    let slot = child.clone();
    Job::new(move || run(&sql, &slot)).on_drop(move || stop(&child))
}

fn stop(child: &Mutex<Option<Child>>) {
    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(child) = child.as_mut() {
        // Fails if the process has already ended.
        let _ = child.kill();
    }
}

fn run(sql: &str, slot: &Mutex<Option<Child>>) -> Result<Rows, String> {
    let program = program().ok_or("DuckDB is not installed. See duckdb.org/install")?;
    let mut child = Command::new(program)
        // Settings of the user's own could change the output format.
        .args(["-init", "/dev/null", "-json", "-c", sql])
        .env("DUCKDB_AGENT_MODE", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start DuckDB: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);

    let errors = thread::spawn(move || text(stderr));
    let output = text(stdout);
    let errors = errors.join().unwrap_or_default();
    let mut child = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let status = child.as_mut().map(Child::wait);
    if !matches!(status, Some(Ok(s)) if s.success()) {
        return Err(short(&errors));
    }
    if output.trim().is_empty() {
        return Ok(Rows::new());
    }
    serde_json::from_str(&output).map_err(|e| format!("unexpected output from DuckDB: {e}"))
}

fn text(pipe: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        // What was read before an error is still useful.
        let _ = pipe.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The first line has the reason. The rest quotes SQL that the user did not write.
fn short(errors: &str) -> String {
    let line = errors.lines().find(|l| !l.trim().is_empty());
    line.unwrap_or("DuckDB failed without a message")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn wait<T: Send + 'static>(job: &Job<T>) -> Result<T, String> {
        loop {
            if let Some(result) = job.poll() {
                return result;
            }
            assert!(job.age() < Duration::from_secs(20), "no answer");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn returns_rows_or_the_reason() {
        let rows = wait(&query("SELECT 1 AS a, NULL AS b".into())).unwrap();
        assert_eq!(rows[0]["a"], 1);
        assert_eq!(rows[0]["b"], Value::Null);
        assert!(
            wait(&query("SELECT 1 WHERE false".into()))
                .unwrap()
                .is_empty()
        );
        let error = wait(&query("SELECT nope".into())).unwrap_err();
        assert!(error.contains("nope") && !error.contains('\n'), "{error}");
    }

    #[test]
    fn a_query_can_be_stopped() {
        let sql = "SELECT count(*) FROM range(1000000000000) a, range(1000) b";
        let child = Arc::new(Mutex::new(None));
        let slot = child.clone();
        let worker = thread::spawn(move || run(sql, &slot));
        let begin = Instant::now();
        while child.lock().unwrap().is_none() {
            assert!(begin.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(5));
        }
        stop(&child);
        assert!(worker.join().unwrap().is_err());
    }
}
