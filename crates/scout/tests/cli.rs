//! End-to-end tests of the scout binary: build, search, daemon freshness.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    cache: PathBuf,
}

impl Env {
    fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        Env {
            _tmp: tmp,
            root,
            cache,
        }
    }

    fn scout(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_scout"));
        c.current_dir(&self.root)
            .env("SCOUT_CACHE_DIR", &self.cache)
            .stdin(Stdio::null());
        c
    }

    fn write(&self, rel: &str, data: &str) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let ok = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(&self.root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {:?}", args);
    }

    fn search(&self, q: &str) -> Vec<String> {
        let out = self
            .scout()
            .args(["search", "--vimgrep", q])
            .output()
            .unwrap();
        let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|s| s.to_string())
            .collect();
        v.sort();
        v
    }

    fn wait_for(&self, q: &str, want: usize) -> Vec<String> {
        let t = Instant::now();
        loop {
            let r = self.search(q);
            if r.len() == want || t.elapsed() > Duration::from_secs(10) {
                return r;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn serve(&self) -> Daemon {
        let child = self
            .scout()
            .args(["serve", "--foreground", "--idle-secs", "60"])
            .stderr(fs::File::create(self.root.parent().unwrap().join("daemon.log")).unwrap())
            .spawn()
            .unwrap();
        let d = Daemon(child, self.scout());
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            let out = self.scout().args(["status", "--json"]).output().unwrap();
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            if !v["daemon"].is_null() && v["indexed"] == true {
                return d;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("daemon did not start");
    }

    fn notify(&self, rel: &str) {
        let ok = self
            .scout()
            .args(["notify", rel])
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }
}

struct Daemon(Child, Command);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.1.args(["stop"]).status();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
    }
}

fn index_files(dir: &Path) -> usize {
    let m: serde_json::Value = serde_json::from_slice(&fs::read(dir).unwrap()).unwrap();
    m["segments"].as_array().unwrap().len()
}

#[test]
fn build_search_and_exit_codes() {
    let e = Env::new();
    e.write("src/a.rs", "fn alpha_handler() {}\n");
    e.write(".hidden/b.txt", "alpha_handler in a hidden dir\n");
    e.write(".gitignore", "out/\n");
    e.write("out/gen.rs", "fn alpha_handler() {}\n");
    let st = e
        .scout()
        .args(["search", "--no-auto-index", "alpha"])
        .output()
        .unwrap();
    assert_eq!(st.status.code(), Some(2), "no index yet");
    assert!(e
        .scout()
        .args(["build", "--quiet"])
        .status()
        .unwrap()
        .success());
    assert_eq!(
        e.search("alpha_handler"),
        vec![
            ".hidden/b.txt:1:1:alpha_handler in a hidden dir",
            "src/a.rs:1:4:fn alpha_handler() {}"
        ]
    );
    let none = e.scout().args(["search", "zzz_nothing"]).output().unwrap();
    assert_eq!(none.status.code(), Some(1));
    let why = e
        .scout()
        .args(["status", "--why", "out/gen.rs"])
        .output()
        .unwrap();
    let why = String::from_utf8_lossy(&why.stdout);
    assert!(
        why.contains("skipped") && why.contains(".gitignore"),
        "{}",
        why
    );
    let json = e
        .scout()
        .args(["search", "--json", "handler"])
        .output()
        .unwrap();
    let first: serde_json::Value = serde_json::from_str(
        String::from_utf8_lossy(&json.stdout)
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(first["ranges"].as_array().unwrap().len() == 1);
}

#[test]
fn daemon_keeps_index_fresh() {
    let e = Env::new();
    e.git(&["init", "-q"]);
    e.write("src/a.rs", "fn one() {}\n");
    e.write("src/b.rs", "fn two() {}\n");
    e.git(&["add", "."]);
    e.git(&["commit", "-qm", "init"]);
    assert!(e
        .scout()
        .args(["build", "--quiet"])
        .status()
        .unwrap()
        .success());
    let _d = e.serve();

    // A save notice makes new text searchable within a second.
    e.write("src/a.rs", "fn one() { fresh_marker_xyz(); }\n");
    let t = Instant::now();
    e.notify("src/a.rs");
    let r = e.wait_for("fresh_marker_xyz", 1);
    assert_eq!(r, vec!["src/a.rs:1:12:fn one() { fresh_marker_xyz(); }"]);
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "took {:?}",
        t.elapsed()
    );
    // The delta carries symbols: the new call and the old definition.
    assert_eq!(
        e.search("calls:fresh_marker_xyz"),
        vec!["src/a.rs:1:12:fn one() { fresh_marker_xyz(); }"]
    );
    assert_eq!(
        e.search("sym:one"),
        vec!["src/a.rs:1:4:fn one() { fresh_marker_xyz(); }"]
    );

    // New untracked file, then a deletion.
    e.write("notes/todo.md", "fresh_marker_xyz too\n");
    e.notify("notes/todo.md");
    assert_eq!(e.wait_for("fresh_marker_xyz", 2).len(), 2);
    fs::remove_file(e.root.join("notes/todo.md")).unwrap();
    e.notify("notes/todo.md");
    assert_eq!(e.wait_for("fresh_marker_xyz", 1).len(), 1);

    // Git activity without any notice: a commit on a new branch.
    e.git(&["checkout", "-qb", "feature"]);
    e.write("src/c.rs", "fn branch_only_fn() {}\n");
    e.git(&["add", "."]);
    e.git(&["commit", "-qm", "c"]);
    let log = e.root.parent().unwrap().join("daemon.log");
    assert_eq!(
        e.wait_for("branch_only_fn", 1).len(),
        1,
        "git poll should pick up the commit:\n{}",
        fs::read_to_string(&log).unwrap_or_default()
    );
    e.git(&["checkout", "-q", "main"]);
    assert_eq!(
        e.wait_for("branch_only_fn", 0).len(),
        0,
        "checkout back removes it"
    );

    // Many small updates get compacted.
    for i in 0..12 {
        e.write("src/b.rs", &format!("fn two() {{ rev_{}(); }}\n", i));
        e.notify("src/b.rs");
        e.wait_for(&format!("rev_{}\\(", i), 1);
    }
    let segs = index_files(
        &fs::read_dir(&e.cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("manifest.json"),
    );
    assert!(segs <= 9, "{} segments after 12 updates", segs);
    assert_eq!(e.search("rev_11").len(), 1);
    assert_eq!(e.search("rev_10").len(), 0);
}

#[test]
fn scoutignore_change_reindexes() {
    let e = Env::new();
    e.write(".gitignore", "gen/\n");
    e.write("gen/api.h", "int generated_api_fn(void);\n");
    assert!(e
        .scout()
        .args(["build", "--quiet"])
        .status()
        .unwrap()
        .success());
    assert!(e.search("generated_api_fn").is_empty());
    let _d = e.serve();
    e.write(".scoutignore", "!gen/\n");
    e.notify(".scoutignore");
    assert_eq!(e.wait_for("generated_api_fn", 1).len(), 1);
}

#[test]
fn symbols_and_output_formats() {
    let e = Env::new();
    e.write(
        "src/widget.cc",
        "namespace ui {\nclass Widget {\n public:\n  void Draw();\n};\nvoid Widget::Draw() {\n  Paint(1);\n}\nvoid Paint(int n) {}\n}\n",
    );
    e.write(
        "app/main.py",
        "from ui import paint\n\ndef main():\n    Paint(2)\n    run()\n\ndef run():\n    pass\n",
    );
    e.write(
        "app/BUILD",
        "py_binary(\n    name = \"app\",\n    srcs = [\"main.py\"],\n)\n",
    );
    let b = e.scout().args(["build", "--quiet"]).output().unwrap();
    assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));

    let lines = |args: &[&str]| -> Vec<String> {
        let o = e.scout().args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|s| s.to_string())
            .collect()
    };
    // Definitions: exact name first; the header-style declaration comes too.
    let defs = lines(&["sym", "Draw", "--vimgrep"]);
    assert_eq!(defs.len(), 2, "{defs:?}");
    assert!(
        defs.iter().any(|l| l.starts_with("src/widget.cc:6:")),
        "{defs:?}"
    );
    assert_eq!(
        lines(&["sym:Paint kind:function", "--vimgrep"]),
        vec!["src/widget.cc:9:6:void Paint(int n) {}"]
    );
    assert_eq!(
        lines(&["sym", "app", "lang:bazel", "--vimgrep"]),
        vec!["app/BUILD:2:13:    name = \"app\","]
    );

    // Callers, with the enclosing function in JSON.
    let calls = lines(&["calls", "Paint", "--json"]);
    assert_eq!(calls.len(), 3, "{calls:?}");
    let v: Vec<serde_json::Value> = calls
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut ins: Vec<(String, String)> = v[..2]
        .iter()
        .map(|h| {
            (
                h["path"].as_str().unwrap().to_string(),
                h["in"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    ins.sort();
    assert_eq!(
        ins,
        vec![
            ("app/main.py".into(), "main".into()),
            ("src/widget.cc".into(), "Draw".into())
        ]
    );
    assert_eq!(v[0]["kind"], "call");
    assert_eq!(v[0]["symbol"], "Paint");
    assert_eq!(v[2]["type"], "summary");
    assert_eq!(v[2]["matches"], 2);

    // refs: is whole word and case sensitive: `paint` on the import line is not a match.
    let refs = lines(&["refs", "Paint", "--vimgrep"]);
    assert_eq!(refs.len(), 3, "{refs:?}");

    // Context lines and `scout QUERY` shorthand.
    let ctx = lines(&["\"def run\"", "-C", "1", "--color", "never"]);
    assert_eq!(
        ctx,
        vec![
            "app/main.py-6-",
            "app/main.py:7:1:def run():",
            "app/main.py-8-    pass"
        ]
    );
    let ctx = lines(&["sym:run", "-A", "1", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&ctx[0]).unwrap();
    assert_eq!(v["after"], serde_json::json!(["    pass"]));

    // Google Code Search behavior: a plain term matches file names, listed
    // first; file:-only queries list files; --vimgrep stays contents only.
    let v: Vec<serde_json::Value> = lines(&["widget", "--json"])
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        (v[0]["kind"].as_str(), v[0]["path"].as_str()),
        (Some("file"), Some("src/widget.cc"))
    );
    assert!(v
        .iter()
        .skip_while(|h| h["kind"] == "file")
        .all(|h| h["kind"] != "file"));
    assert_eq!(
        lines(&["file:widget", "--color", "never"]),
        vec!["src/widget.cc  [file]"]
    );
    assert!(lines(&["widget", "--vimgrep"])
        .iter()
        .all(|l| !l.ends_with("[file]") && l.contains(':')));
    // AND per file, OR, exclusion.
    let both = lines(&["Paint run", "--vimgrep"]);
    assert!(
        both.iter().all(|l| l.starts_with("app/main.py")),
        "{both:?}"
    );
    assert!(lines(&["Paint -run", "--vimgrep"])
        .iter()
        .all(|l| !l.starts_with("app/main.py")));
    assert!(!lines(&["(nothing_here OR Paint) lang:py", "--vimgrep"]).is_empty());
    // scout files: fuzzy and regex.
    assert_eq!(lines(&["files", "wdgt"]), vec!["src/widget.cc"]);
    assert_eq!(lines(&["files", r"\.py$"]), vec!["app/main.py"]);
    let v: serde_json::Value =
        serde_json::from_str(&lines(&["files", "--json", "main"])[0]).unwrap();
    assert_eq!(v["path"], "app/main.py");

    // Exit codes: 1 for no hits, 2 for a bad query.
    assert_eq!(
        e.scout().args(["calls", "Nope"]).status().unwrap().code(),
        Some(1)
    );
    assert_eq!(
        e.scout()
            .args(["sym:x kind:bogus"])
            .status()
            .unwrap()
            .code(),
        Some(2)
    );
}

impl Env {
    fn status(&self) -> serde_json::Value {
        let out = self.scout().args(["status", "--json"]).output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// Waits for a background-built index, then stops its daemon.
    fn wait_indexed_and_stop(&self) {
        let t = Instant::now();
        while self.status()["indexed"] != true {
            assert!(
                t.elapsed() < Duration::from_secs(20),
                "background build never finished"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.scout().arg("stop").status();
    }
}

fn json_lines(out: &[u8]) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn search_without_index_scans_and_builds() {
    let e = Env::new();
    e.write(
        "src/a.rs",
        "fn beta_handler() {}\nfn main() { beta_handler(); }\n",
    );
    e.write(".hidden/b.txt", "beta_handler in a hidden dir\n");
    e.write(".gitignore", "out/\n");
    e.write("out/gen.rs", "fn beta_handler() {}\n");
    e.write(
        "min.js",
        &format!("var beta_handler=1;{}\n", "x".repeat(2000)),
    );
    fs::write(e.root.join("blob.bin"), b"beta_handler\0\0\0").unwrap();

    // Text output: same hits the index would give, plus a note on stderr.
    let out = e
        .scout()
        .args(["search", "--vimgrep", "beta_handler"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(String::from)
        .collect();
    lines.sort();
    assert_eq!(
        lines,
        vec![
            ".hidden/b.txt:1:1:beta_handler in a hidden dir".to_string(),
            // Long-line (minified) files are text too; the line is cut.
            format!("min.js:1:5:var beta_handler=1;{}", "x".repeat(2000 - 19)),
            "src/a.rs:1:4:fn beta_handler() {}".to_string(),
            "src/a.rs:2:13:fn main() { beta_handler(); }".to_string(),
        ]
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("building one in the background"));

    // Filters and exit codes work the same way.
    let none = e
        .scout()
        .args(["search", "zzz_nothing_here"])
        .output()
        .unwrap();
    assert_eq!(none.status.code(), Some(1));
    let json = e
        .scout()
        .args(["search", "--json", "beta_handler file:src/"])
        .output()
        .unwrap();
    let v = json_lines(&json.stdout);
    assert_eq!(v.len(), 3, "two hits and a summary");
    assert!(v[..2].iter().all(|h| h["path"] == "src/a.rs"));
    let summary = v.last().unwrap();
    assert_eq!(summary["type"], "summary");
    // The first search may already have finished the (tiny) build.
    assert!(
        summary["index_status"] == "building" || summary["index_status"] == "ready",
        "{}",
        summary
    );

    // Once the background build lands, searches use the index.
    e.wait_indexed_and_stop();
    let json = e
        .scout()
        .args(["search", "--json", "beta_handler"])
        .output()
        .unwrap();
    let v = json_lines(&json.stdout);
    assert_eq!(v.last().unwrap()["index_status"], "ready");
    assert_eq!(v.len(), 5, "four hits (min.js too) and a summary");
}

#[test]
fn symbol_query_without_index_says_building() {
    let e = Env::new();
    e.write("src/a.rs", "fn gamma() {}\n");
    let out = e.scout().args(["sym", "gamma"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("still building"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    e.wait_indexed_and_stop();
}

#[test]
fn mcp_round_trip() {
    use std::io::{BufRead, BufReader, Write};
    let e = Env::new();
    e.write(
        "src/lib.rs",
        "pub fn delta_fn() {}\nfn caller() { delta_fn(); }\n",
    );
    let mut child = e
        .scout()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut call = |msg: serde_json::Value| -> serde_json::Value {
        writeln!(stdin, "{}", msg).unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let init = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "scout");
    let tools = call(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "search",
            "find_symbol",
            "find_callers",
            "find_files",
            "find_dirs",
            "related_files",
            "index_status",
            "reindex"
        ]
    );

    // No index yet: search answers from a scan and says the index is building.
    let r = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "search", "arguments": {"query": "delta_fn"}}}),
    );
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        text.contains("src/lib.rs") && text.contains("1: pub fn delta_fn() {}"),
        "{}",
        text
    );
    assert!(text.contains("index_status: building"), "{}", text);

    // File names: a plain term lists matching files first; find_files is fuzzy.
    let r = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {"name": "search", "arguments": {"query": "lib"}}}),
    );
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.starts_with("src/lib.rs  (file name)"), "{}", text);
    let r = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": {"name": "find_files", "arguments": {"query": "slb"}}}),
    );
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.starts_with("src/lib.rs\n"), "{}", text);
    let r = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 60, "method": "tools/call",
        "params": {"name": "related_files", "arguments": {"path": "src/lib.rs"}}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("No related files"), "{}", text);
    let r = call(
        serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "find_dirs", "arguments": {"query": "sr"}}}),
    );
    let text = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(text, "src\n\n1 folder.", "{}", text);

    // After the build, symbols work.
    let t = Instant::now();
    let text = loop {
        let r = call(
            serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "find_callers", "arguments": {"name": "delta_fn"}}}),
        );
        let text = r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if text.contains("(in caller)") || t.elapsed() > Duration::from_secs(20) {
            break text;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        text.contains("2: fn caller() { delta_fn(); }  (in caller)"),
        "{}",
        text
    );
    drop(stdin);
    let _ = child.wait();
    e.wait_indexed_and_stop();
}

#[test]
fn dirs_finds_deep_folders_by_loose_words() {
    let e = Env::new();
    e.write("a/b/c/d/e/f/g/h/nvakbva/main.c", "int main;\n");
    e.write("a/b/c/d/e/f/g/h/nvakbva/sub/util.c", "int util;\n");
    e.write("a/b/c/d/e/f/g/h/other/x.c", "int x;\n");
    e.write("top.c", "int top;\n");
    assert!(e
        .scout()
        .args(["build", "--quiet"])
        .status()
        .unwrap()
        .success());
    let out = e.scout().args(["dirs", "a", "h", "bva"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        ["a/b/c/d/e/f/g/h/nvakbva", "a/b/c/d/e/f/g/h/nvakbva/sub"]
    );
    // `folders` is the same command; --json says type dir.
    let out = e
        .scout()
        .args(["folders", "--json", "-m", "1", "nvak"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["type"], "dir");
    assert_eq!(v["path"], "a/b/c/d/e/f/g/h/nvakbva");
    // No query: every folder, sorted; none matching exits 1.
    let out = e.scout().arg("dirs").output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 11);
    let out = e.scout().args(["dirs", "zzzq"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn index_from_older_rules_rebuilds_itself() {
    let e = Env::new();
    e.write("src/a.rs", "fn rules_marker_fn() {}\n");
    assert!(e
        .scout()
        .args(["build", "--quiet", "--no-symbols"])
        .status()
        .unwrap()
        .success());
    let manifest = PathBuf::from(e.status()["index_dir"].as_str().unwrap()).join("manifest.json");
    let read =
        || -> serde_json::Value { serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap() };
    assert_eq!(read()["rules"], 1);

    // Pretend an older scout built it: no `rules` field.
    let mut m = read();
    m.as_object_mut().unwrap().remove("rules");
    fs::write(&manifest, serde_json::to_vec(&m).unwrap()).unwrap();
    let old_seg = m["segments"][0]["name"].clone();
    assert_eq!(e.status()["outdated"], true);

    // A search still answers from the old index and starts the rebuild.
    assert_eq!(
        e.search("rules_marker_fn"),
        vec!["src/a.rs:1:4:fn rules_marker_fn() {}"]
    );
    let t = Instant::now();
    while e.status()["outdated"] != false {
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "the daemon never rebuilt the outdated index"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = e.scout().arg("stop").status();
    let m = read();
    assert_eq!(m["rules"], 1);
    assert_ne!(m["segments"][0]["name"], old_seg, "a fresh base segment");
    assert_eq!(
        e.search("rules_marker_fn"),
        vec!["src/a.rs:1:4:fn rules_marker_fn() {}"]
    );
}
