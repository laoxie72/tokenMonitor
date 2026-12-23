use chrono::DateTime;
use serde_json::Value;
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub total: u64,
    pub input: u64,
    pub output: u64,
    pub cached: u64,
    pub ttft: Option<u64>,
    pub context: Option<f64>,
    window: Option<u64>,
    last: Option<u64>,
    pub timestamp: Option<i64>,
    rates: Option<(f64, f64)>,
}
impl Stats {
    pub fn rates(&self, now: i64) -> Option<(f64, f64)> {
        if (0..30000).contains(&(now - self.timestamp?)) {
            self.rates
        } else {
            None
        }
    }
    pub fn cache(&self) -> Option<f64> {
        (self.input > 0).then(|| self.cached as f64 / self.input as f64)
    }
    fn ingest(&mut self, event: &Value) {
        let p = &event["payload"];
        if event["type"] == "compacted"
            || (event["type"] == "event_msg" && p["type"] == "context_compacted")
        {
            self.context = None;
            self.last = None;
            return;
        }
        let (total, last, info) = match event["type"].as_str() {
            Some("event_msg") if p["type"] == "task_complete" => {
                self.ttft = p["time_to_first_token_ms"].as_u64();
                return;
            }
            Some("event_msg") if p["type"] == "token_count" => {
                let i = &p["info"];
                (&i["total_token_usage"], &i["last_token_usage"], i)
            }
            Some("token_usage_record") => (&p["thread_token_usage"], &p["usage"], p),
            _ => return,
        };
        let (Some(n), Some(input), Some(output), Some(cached)) = (
            total["total_tokens"].as_u64(),
            total["input_tokens"].as_u64(),
            total["output_tokens"].as_u64(),
            total["cached_input_tokens"].as_u64(),
        ) else {
            return;
        };
        if n < self.total || cached > input {
            return;
        }
        let Some(time) = event["timestamp"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis())
        else {
            return;
        };
        if let Some(w) = info["model_context_window"].as_u64().filter(|n| *n > 0) {
            self.window = Some(w)
        }
        if self.timestamp.is_none() || self.total != n {
            self.rates = self.timestamp.filter(|&prev| prev < time).map(|prev| {
                let seconds = (time - prev) as f64 / 1000.;
                (
                    (n - self.total) as f64 / seconds,
                    output.saturating_sub(self.output) as f64 / seconds,
                )
            });
            self.timestamp = Some(time);
            self.total = n;
            self.input = input;
            self.output = output;
            self.cached = cached;
            self.last = last["total_tokens"].as_u64();
        }
        self.context = self.last.zip(self.window).map(|(a, b)| a as f64 / b as f64);
    }
}

#[derive(Default)]
struct Reader {
    path: PathBuf,
    offset: u64,
    created: Option<SystemTime>,
    stats: Stats,
}
impl Reader {
    fn poll(&mut self, path: &Path) -> io::Result<Stats> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        let created = meta.created().ok();
        if self.path != path || self.offset > meta.len() || created != self.created {
            *self = Self {
                path: path.into(),
                created,
                ..Self::default()
            };
        }
        if meta.len() > self.offset {
            let mut file = BufReader::new(file);
            file.seek(SeekFrom::Start(self.offset))?;
            let mut buf = Vec::new();
            loop {
                buf.clear();
                let n = file.read_until(b'\n', &mut buf)?;
                if buf.last() != Some(&b'\n') {
                    break;
                }
                self.offset += n as u64;
                if let Ok(s) = std::str::from_utf8(&buf)
                    && [
                        "token_count",
                        "token_usage_record",
                        "task_complete",
                        "compacted",
                    ]
                    .iter()
                    .any(|k| s.contains(k))
                    && let Ok(e) = serde_json::from_slice(&buf)
                {
                    self.stats.ingest(&e);
                }
            }
        }
        Ok(self.stats.clone())
    }
}

#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub cwd: String,
    path: PathBuf,
    pub modified: SystemTime,
}
fn header(path: &Path) -> io::Result<Option<(String, String)>> {
    let mut line = String::new();
    BufReader::new(File::open(path)?).read_line(&mut line)?;
    let e: Value = serde_json::from_str(&line)?;
    let p = &e["payload"];
    if !p["source"]["subagent"].is_null() {
        return Ok(None);
    }
    Ok(p["id"]
        .as_str()
        .map(|id| (id.to_owned(), p["cwd"].as_str().unwrap_or("").to_owned())))
}
#[derive(Default)]
pub struct Monitor {
    sessions: Vec<Session>,
    cache: HashMap<PathBuf, Option<(String, String)>>,
    reader: Reader,
}
#[derive(Clone, Default)]
pub struct View {
    pub stats: Option<Stats>,
    pub active: Option<Session>,
    pub choices: Vec<Session>,
    pub pinned: String,
    pub route: crate::route::Route,
}
pub fn root() -> PathBuf {
    env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default()).join(".codex")
        })
        .join("sessions")
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
impl Monitor {
    fn scan(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                self.scan(&path);
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !kind.is_file() || !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.len() == 0 {
                continue;
            }
            if !self.cache.contains_key(&path) {
                let Ok(item) = header(&path) else { continue };
                self.cache.insert(path.clone(), item);
            }
            let Some((id, cwd)) = self.cache[&path].clone() else {
                continue;
            };
            self.sessions.push(Session {
                id,
                cwd,
                path,
                modified: meta.modified().unwrap_or(UNIX_EPOCH),
            });
        }
    }
    #[cfg(test)]
    pub fn poll(&mut self, dir: &Path, pinned: &str, rescan: bool) -> View {
        self.select(dir, pinned, rescan, crate::route::Route::Unavailable)
    }
    pub fn select(
        &mut self,
        dir: &Path,
        pinned: &str,
        rescan: bool,
        route: crate::route::Route,
    ) -> View {
        let selected = if !pinned.is_empty() {
            Some(pinned)
        } else if let crate::route::Route::Local(id) = &route {
            Some(id.as_str())
        } else {
            None
        };
        if rescan || self.sessions.is_empty() {
            self.sessions.clear();
            self.scan(dir);
            self.sessions.sort_by_key(|s| std::cmp::Reverse(s.modified));
        }
        let active = self
            .sessions
            .iter()
            .find(|s| Some(s.id.as_str()) == selected)
            .cloned();
        let stats = active
            .as_ref()
            .and_then(|s| self.reader.poll(&s.path).ok())
            .filter(|s| s.timestamp.is_some());
        View {
            stats,
            active,
            choices: self.sessions.iter().take(30).cloned().collect(),
            pinned: pinned.into(),
            route,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn formats_rates_and_ttft() {
        let mut s = Stats::default();
        let usage = |n: u64| json!({"input_tokens":n*8/10,"output_tokens":n/5,"cached_input_tokens":n/2,"total_tokens":n});
        s.ingest(&json!({"type":"event_msg","timestamp":"2026-12-23T00:00:00Z","payload":{"type":"token_count","info":{"total_token_usage":usage(100),"model_context_window":400}}}));
        let event = json!({"type":"token_usage_record","timestamp":"2026-12-23T00:00:10Z","payload":{"thread_token_usage":usage(400),"usage":usage(200)}});
        s.ingest(&event);
        s.ingest(&event);
        let t = s.timestamp.unwrap();
        assert_eq!(s.rates(t), Some((30., 6.)));
        assert_eq!(s.rates(t + 30000), None);
        assert_eq!(s.context, Some(0.5));
        assert_eq!(s.cache(), Some(0.625));
        s.ingest(&json!({"type":"event_msg","payload":{"type":"task_complete","time_to_first_token_ms":421}}));
        assert_eq!(s.ttft, Some(421));
        s.ingest(&json!({"type":"compacted"}));
        assert_eq!(s.context, None);
    }
    #[test]
    fn selection_and_partial_writes() {
        use std::io::Write;
        let dir = env::temp_dir().join(format!("tm-{}-{}", std::process::id(), now()));
        fs::create_dir(&dir).unwrap();
        for id in ["a", "b", "child"] {
            let src = if id == "child" {
                json!({"subagent":{}})
            } else {
                json!("vscode")
            };
            fs::write(
                dir.join(format!("rollout-{id}.jsonl")),
                format!("{}\n", json!({"payload":{"source":src,"id":id}})),
            )
            .unwrap();
        }
        let mut m = Monitor::default();
        assert_eq!(m.poll(&dir, "", true).choices.len(), 2);
        let mut f = File::options()
            .append(true)
            .open(dir.join("rollout-a.jsonl"))
            .unwrap();
        write!(f,"{}",json!({"type":"token_usage_record","timestamp":"2026-12-23T00:00:10Z","payload":{"thread_token_usage":{"input_tokens":90,"output_tokens":10,"cached_input_tokens":0,"total_tokens":100}}})).unwrap();
        assert!(m.poll(&dir, "a", false).stats.is_none());
        writeln!(f).unwrap();
        drop(f);
        assert_eq!(m.poll(&dir, "a", false).stats.unwrap().total, 100);
        assert!(m.poll(&dir, "b", false).stats.is_none());
        use crate::route::Route;
        // Change the selected tab without touching either log.
        let select = |m: &mut Monitor, id: &str| m.select(&dir, "", false, Route::Local(id.into()));
        assert_eq!(select(&mut m, "a").stats.unwrap().total, 100);
        assert!(select(&mut m, "b").stats.is_none());
        assert_eq!(select(&mut m, "a").active.unwrap().id, "a");
        assert!(m.select(&dir, "", false, Route::Other).active.is_none());
        assert!(
            m.select(&dir, "", false, Route::Unavailable)
                .active
                .is_none()
        );
        assert_eq!(
            m.select(&dir, "b", false, Route::Local("a".into()))
                .active
                .unwrap()
                .id,
            "b"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
