use std::fs;
use std::path::Path;

use scout_index::{build_full, BuildOptions, Index};

use super::*;
use grep_regex::RegexMatcherBuilder;

fn write(root: &Path, rel: &str, data: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

fn run(index: &Index, root: &Path, q: &str, opts: &SearchOptions) -> Vec<String> {
    let mut out = Vec::new();
    search(index, root, q, opts, &mut |h| {
        out.push(format!(
            "{}:{}:{}:{}",
            h.path,
            h.line,
            h.col,
            String::from_utf8_lossy(&h.text)
        ));
        true
    })
    .unwrap();
    out.sort();
    out
}

/// Brute-force oracle: every line of every indexed file the regex hits.
fn oracle(
    root: &Path,
    files: &[&str],
    re: &str,
    path_re: Option<&str>,
    sensitive: Option<bool>,
) -> Vec<String> {
    let ins = match sensitive {
        Some(s) => !s,
        None => !has_upper(re),
    };
    let m = RegexMatcherBuilder::new()
        .case_insensitive(ins)
        .multi_line(true)
        .line_terminator(Some(b'\n'))
        .build(re)
        .unwrap();
    let pm = path_re.map(|p| {
        RegexMatcherBuilder::new()
            .case_insensitive(true)
            .build(p)
            .unwrap()
    });
    let mut out = Vec::new();
    for f in files {
        if let Some(pm) = &pm {
            if !pm.is_match(f.as_bytes()).unwrap() {
                continue;
            }
        }
        let data = fs::read(root.join(f)).unwrap();
        for (i, line) in data.split(|&b| b == b'\n').enumerate() {
            if let Ok(Some(mt)) = m.find(line) {
                out.push(format!(
                    "{}:{}:{}:{}",
                    f,
                    i + 1,
                    mt.start() + 1,
                    String::from_utf8_lossy(line)
                ));
            }
        }
    }
    out.sort();
    out
}

const FILES: [(&str, &str); 6] = [
    (
        "src/main.rs",
        "fn main() {\n    println!(\"Hello, World\");\n    let colour = 1;\n}\n",
    ),
    (
        "src/lib.rs",
        "pub fn parse_config(path: &str) -> Config {\n    todo!()\n}\n// color handling\n",
    ),
    (
        "src/util_test.go",
        "func TestParseConfig(t *testing.T) {\n\tparseConfig(\"x\")\n}\n",
    ),
    (
        "README.md",
        "# Hello\nParse_Config docs. HELLO again.\nfoo.bar baz\n",
    ),
    (
        "a/b/deep.py",
        "def hello_world():\n    return 'hello' + \"world\"\n",
    ),
    (".github/ci.yml", "on: push\njobs: build\n"),
];

fn fixture() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    tempfile::TempDir,
    Index,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (p, d) in FILES {
        write(&root, p, d);
    }
    let idx = tempfile::tempdir().unwrap();
    build_full(
        &root,
        idx.path(),
        &BuildOptions {
            threads: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let index = Index::open(idx.path()).unwrap();
    (dir, root, idx, index)
}

#[test]
fn matches_brute_force() {
    let (_d, root, _i, index) = fixture();
    let names: Vec<&str> = FILES.iter().map(|f| f.0).collect();
    // Raw regex mode (no query syntax, contents only), smart case: the
    // trigram plan must never drop a real match.
    let raw = SearchOptions {
        threads: 2,
        filters: false,
        paths: false,
        case: Case::Smart,
        ..Default::default()
    };
    let queries = [
        "hello",
        "Hello",
        "parse_?config",
        "colou?r",
        r"fn \w+\(",
        "hello.*world",
        "a.b",
        r"\w+",
        "push|build",
        "(?i)HELLO",
        "jobs: build",
        "nothing_matches_this",
        "[Hh]ello, [Ww]orld",
        "^def ",
        r"\bfoo\b",
    ];
    for q in queries {
        assert_eq!(
            run(&index, &root, q, &raw),
            oracle(&root, &names, q, None, None),
            "query {:?}",
            q
        );
    }
    // Filters, contents only, Google's default case (insensitive).
    let opts = SearchOptions {
        threads: 2,
        paths: false,
        ..Default::default()
    };
    let filtered = [
        ("hello file:\\.py$", "hello", Some("\\.py$"), None),
        ("config lang:go", "config", Some("\\.go$"), None),
        ("Config case:yes", "Config", None, Some(true)),
        ("HELLO", "hello", None, Some(false)),
        ("\"jobs: build\"", "jobs: build", None, None),
    ];
    for (q, re, p, sens) in filtered {
        assert_eq!(
            run(&index, &root, q, &opts),
            oracle(&root, &names, re, p, sens.or(Some(false))),
            "query {:?}",
            q
        );
    }
    let mut got = run(&index, &root, "hello -file:README", &opts);
    got.retain(|l| l.starts_with("README"));
    assert!(got.is_empty());

    // Literal and word modes.
    let fixed = SearchOptions {
        fixed: true,
        ..raw.clone()
    };
    assert_eq!(
        run(&index, &root, "foo.bar", &fixed),
        vec!["README.md:3:1:foo.bar baz".to_string()]
    );
    let word = SearchOptions {
        word: true,
        ..raw.clone()
    };
    assert_eq!(
        run(&index, &root, "hello", &word).len(),
        oracle(&root, &names, r"\bhello\b", None, None).len()
    );
}

fn hits(index: &Index, root: &Path, q: &str, opts: &SearchOptions) -> Vec<String> {
    let mut out = Vec::new();
    search(index, root, q, opts, &mut |h| {
        out.push(if h.is_file() {
            format!("file {}", h.path)
        } else {
            format!("{}:{}", h.path, h.line)
        });
        true
    })
    .unwrap();
    out
}

#[test]
fn google_semantics() {
    let (_d, root, _i, index) = fixture();
    let opts = SearchOptions {
        threads: 2,
        ..Default::default()
    };
    // A plain term matches paths too: file hits come first.
    let h = hits(&index, &root, "main", &opts);
    assert_eq!(h[0], "file src/main.rs");
    assert!(h.contains(&"src/main.rs:1".to_string()));
    assert!(
        h.iter().position(|x| x.starts_with("file")).unwrap()
            < h.iter().position(|x| !x.starts_with("file")).unwrap()
    );
    // file:-only queries list paths.
    assert_eq!(
        hits(&index, &root, "file:util_test", &opts),
        vec!["file src/util_test.go"]
    );
    assert_eq!(
        hits(&index, &root, "lang:py", &opts),
        vec!["file a/b/deep.py"]
    );
    let mut all_src = hits(&index, &root, "f:^src/ -file:_test", &opts);
    all_src.sort();
    assert_eq!(all_src, vec!["file src/lib.rs", "file src/main.rs"]);
    // content: excludes file names.
    assert!(hits(&index, &root, "content:main", &opts)
        .iter()
        .all(|x| !x.starts_with("file")));
    // Implicit AND per file: both terms in the same file, lines for each.
    let mut h = hits(&index, &root, "content:hello content:world", &opts);
    h.sort();
    assert_eq!(h, vec!["a/b/deep.py:1", "a/b/deep.py:2", "src/main.rs:2"]);
    // OR and grouping.
    let mut h = hits(&index, &root, "(colour OR color) lang:rust", &opts);
    h.sort();
    assert_eq!(h, vec!["src/lib.rs:4", "src/main.rs:3"]);
    // Exclusion of contents.
    assert_eq!(
        hits(&index, &root, "content:hello -world", &opts),
        vec!["README.md:1", "README.md:2"]
    );
    // A term that matches only the path still lets the file in, with no lines.
    assert_eq!(
        hits(&index, &root, "deep content:return", &opts),
        vec!["a/b/deep.py:2"]
    );
    assert_eq!(hits(&index, &root, "deep", &opts), vec!["file a/b/deep.py"]);
    // Case: insensitive by default, case:yes for exact.
    assert_eq!(
        hits(&index, &root, "content:HELLO case:yes", &opts),
        vec!["README.md:2"]
    );
    // comment: and usage:.
    assert_eq!(
        hits(&index, &root, "comment:color", &opts),
        vec!["src/lib.rs:4"]
    );
    assert_eq!(
        hits(&index, &root, "usage:hello lang:py", &opts),
        vec!["a/b/deep.py:1"]
    );
    // pcre:yes matches across lines.
    assert_eq!(
        hits(&index, &root, r"pcre:yes \{\s+println", &opts),
        vec!["src/main.rs:1"]
    );
    assert!(hits(&index, &root, r"\{\s+println", &opts).is_empty());
    // paths off (rg style): no file hits.
    let rg = SearchOptions {
        paths: false,
        ..opts.clone()
    };
    assert!(hits(&index, &root, "main", &rg)
        .iter()
        .all(|x| !x.starts_with("file")));
}

#[test]
fn ranking_prefers_near_and_penalizes_tests() {
    let mut v = vec![
        (0, "vendor/x/a.rs".to_string()),
        (0, "src/foo_test.go".to_string()),
        (0, "lib/b.rs".to_string()),
        (0, "src/deep/c.rs".to_string()),
    ];
    rank(&mut v, Some("src/deep/here.rs"), &HashSet::new());
    let order: Vec<&str> = v.iter().map(|x| x.1.as_str()).collect();
    assert_eq!(
        order,
        vec![
            "src/deep/c.rs",
            "lib/b.rs",
            "src/foo_test.go",
            "vendor/x/a.rs"
        ]
    );
}

#[test]
fn big_files_are_indexed_and_capped_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // 3 MB with 500 matching lines, and one long minified-style line.
    let mut big = String::new();
    for i in 0..60_000 {
        if i % 120 == 0 {
            big.push_str("needle here\n");
        } else {
            big.push_str("filler filler filler filler filler filler\n");
        }
    }
    big.push_str(&"x".repeat(200_000));
    big.push_str(" needle\n");
    write(&root, "a/big.txt", &big);
    write(&root, "b/small.txt", "needle\n");
    write(&root, "c/blob.bin", "needle\0\n");
    let idx = tempfile::tempdir().unwrap();
    build_full(&root, idx.path(), &BuildOptions::default()).unwrap();
    let index = Index::open(idx.path()).unwrap();
    let opts = SearchOptions {
        paths: false,
        ..Default::default()
    };
    let mut per: BTreeMap<String, usize> = BTreeMap::new();
    let stats = search(&index, &root, "needle", &opts, &mut |h| {
        *per.entry(h.path.clone()).or_default() += 1;
        true
    })
    .unwrap();
    // The big file is searchable, gives at most 100 lines, and the small
    // file still shows; binaries stay out.
    assert_eq!(per.get("a/big.txt"), Some(&100));
    assert_eq!(per.get("b/small.txt"), Some(&1));
    assert_eq!(per.len(), 2);
    assert_eq!(stats.capped_files, 1);
    assert!(!stats.truncated);
    // No cap: every line of the big file.
    let all = SearchOptions {
        max_per_file: 0,
        ..opts
    };
    let mut n = 0;
    search(&index, &root, "content:needle file:big", &all, &mut |_| {
        n += 1;
        true
    })
    .unwrap();
    assert_eq!(n, 501);
}

#[test]
fn definition_files_come_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, "a/caller.go", "package a\nfunc run() { Launch() }\n");
    write(&root, "b/more.go", "package b\nfunc again() { Launch() }\n");
    write(&root, "z/rocket.go", "package z\n\nfunc Launch() {}\n");
    let idx = tempfile::tempdir().unwrap();
    let build = BuildOptions {
        symbols: true,
        inline_symbols: true,
        ..Default::default()
    };
    build_full(&root, idx.path(), &build).unwrap();
    let index = Index::open(idx.path()).unwrap();
    let opts = SearchOptions {
        threads: 2,
        ..Default::default()
    };
    // Typed as written, lower case, or as a whole word: the file that
    // defines Launch leads, the rest keep path order.
    for q in ["Launch", "launch", "content:launch"] {
        assert_eq!(
            hits(&index, &root, q, &opts),
            vec!["z/rocket.go:3", "a/caller.go:2", "b/more.go:2"],
            "{q}"
        );
    }
    // A name nobody defines: path order.
    assert_eq!(
        hits(&index, &root, "package", &opts),
        vec!["a/caller.go:1", "b/more.go:1", "z/rocket.go:1"]
    );
}

#[test]
fn one_box_lists_definitions_files_and_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(
        &root,
        "launch/pad.go",
        "package launch\nfunc Countdown() {}\n",
    );
    write(
        &root,
        "a/caller.go",
        "package a\nfunc run() { launch.Countdown() }\n",
    );
    write(
        &root,
        "z/rocket.go",
        "package z\n\nfunc Launch() {}\nfunc relaunch() { Launch() }\n",
    );
    let idx = tempfile::tempdir().unwrap();
    let build = BuildOptions {
        symbols: true,
        inline_symbols: true,
        ..Default::default()
    };
    build_full(&root, idx.path(), &build).unwrap();
    let index = Index::open(idx.path()).unwrap();
    let boxed = SearchOptions {
        threads: 2,
        boxed: true,
        ..Default::default()
    };
    let mut got = Vec::new();
    search(&index, &root, "launch", &boxed, &mut |h| {
        got.push(match h.kind {
            Some("file") | Some("dir") => format!("{} {}", h.kind.unwrap(), h.path),
            Some(k) => format!("{} {}:{}", k, h.path, h.line),
            None => format!("{}:{}", h.path, h.line),
        });
        true
    })
    .unwrap();
    // Definitions of names starting with it (any case), the file and
    // folder named like it, then lines, without the definition line again.
    assert_eq!(
        got,
        vec![
            "function z/rocket.go:3",
            "file launch/pad.go",
            "dir launch",
            // Lines from the file that defines it first (ranking).
            "z/rocket.go:4",
            "a/caller.go:2",
            "launch/pad.go:1",
        ]
    );
    // Not boxed: no definitions or folders.
    let plain = SearchOptions {
        boxed: false,
        ..boxed.clone()
    };
    let h = hits(&index, &root, "launch", &plain);
    assert_eq!(h[0], "file launch/pad.go");
    assert!(h.contains(&"z/rocket.go:3".to_string()));
    // More than one term: no definition lookup.
    let mut kinds = Vec::new();
    search(&index, &root, "launch package", &boxed, &mut |h| {
        kinds.push(h.kind);
        true
    })
    .unwrap();
    assert!(
        !kinds.is_empty()
            && kinds
                .iter()
                .all(|k| matches!(k, None | Some("file") | Some("dir")))
    );
}

#[test]
fn respects_match_cap() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for i in 0..50 {
        write(&root, &format!("f{}.txt", i), "needle\nneedle\n");
    }
    let idx = tempfile::tempdir().unwrap();
    build_full(&root, idx.path(), &BuildOptions::default()).unwrap();
    let index = Index::open(idx.path()).unwrap();
    let opts = SearchOptions {
        max_matches: 7,
        paths: false,
        ..Default::default()
    };
    let mut n = 0;
    let stats = search(&index, &root, "needle", &opts, &mut |_| {
        n += 1;
        true
    })
    .unwrap();
    assert_eq!(n, 7);
    assert!(stats.truncated);
}
