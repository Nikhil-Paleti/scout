//! Files that go with a file, as Code Search shows them: its header,
//! source and test, and the Bazel target that builds it.

use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Related {
    /// Relative to the root.
    pub path: String,
    /// 1-based; for a BUILD file, the line of the target's rule.
    pub line: u64,
    /// `header`, `source`, `test` or `build`.
    pub kind: &'static str,
    /// For `build`: the name of the target that lists the file.
    pub target: Option<String>,
}

const HEADER_EXTS: &[&str] = &["h", "hh", "hpp", "hxx", "cuh", "inl"];
const SKIP_EXTS: &[&str] = &["o", "a", "so", "pyc", "class", "d", "orig", "swp"];
const BUILD_FILES: &[&str] = &["BUILD.bazel", "BUILD"];

/// The part of a file name before its first dot: `foo.pb.h` is `foo`.
fn stem(base: &str) -> &str {
    let s = base.split('.').next().unwrap_or(base);
    if s.is_empty() {
        base
    } else {
        s
    }
}

fn ext(base: &str) -> &str {
    base.rsplit_once('.').map(|x| x.1).unwrap_or("")
}

/// `foo_test`, `test_foo`, `FooTest` and `foo` all name `foo`. Returns the
/// name and whether it was a test's.
fn subject(stem: &str) -> (&str, bool) {
    if let Some(s) = stem.strip_prefix("test_").filter(|s| !s.is_empty()) {
        return (s, true);
    }
    for suf in [
        "_unittest",
        "_test",
        "_tests",
        "Test",
        "Tests",
        "_spec",
        "Spec",
    ] {
        if let Some(s) = stem.strip_suffix(suf).filter(|s| !s.is_empty()) {
            return (s, true);
        }
    }
    (stem, false)
}

fn is_test_name(base: &str) -> bool {
    subject(stem(base)).1 || base.contains(".test.") || base.contains(".spec.")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{}/{}", dir, name)
    }
}

fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map(|x| x.0).unwrap_or("")
}

/// Related files of `rel` (relative to `root`): same-named files beside it
/// and in a `test`/`tests` folder next to it (or the folder above, for a
/// test), then the BUILD target in the nearest package that lists it.
pub fn related(root: &Path, rel: &str) -> Vec<Related> {
    let rel = rel.trim_start_matches("./");
    let base = rel.rsplit('/').next().unwrap_or(rel);
    if BUILD_FILES.contains(&base) {
        return Vec::new();
    }
    let dir = parent(rel);
    let (want, _) = subject(stem(base));
    let mut dirs = vec![dir.to_string(), join(dir, "test"), join(dir, "tests")];
    let last = dir.rsplit('/').next().unwrap_or(dir);
    if matches!(last, "test" | "tests" | "__tests__") {
        dirs.push(parent(dir).to_string());
    }
    let mut found: Vec<Related> = Vec::new();
    for d in &dirs {
        let Ok(rd) = fs::read_dir(root.join(d)) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for name in names {
            let path = join(d, &name);
            if path == rel
                || name.starts_with('.')
                || BUILD_FILES.contains(&name.as_str())
                || SKIP_EXTS.contains(&ext(&name))
                || subject(stem(&name)).0 != want
                || found.iter().any(|f| f.path == path)
            {
                continue;
            }
            let kind = if is_test_name(&name) {
                "test"
            } else if HEADER_EXTS.contains(&ext(&name)) {
                "header"
            } else {
                "source"
            };
            found.push(Related {
                path,
                line: 1,
                kind,
                target: None,
            });
        }
    }
    let order = |k: &str| match k {
        "header" => 0,
        "source" => 1,
        _ => 2,
    };
    found.sort_by(|a, b| order(a.kind).cmp(&order(b.kind)).then(a.path.cmp(&b.path)));
    if let Some(b) = build_target(root, rel) {
        found.push(b);
    }
    found
}

/// The nearest BUILD file above `rel`, and the target in it whose
/// attributes name the file (`"foo.cc"` or `"sub/foo.cc"` from the package).
fn build_target(root: &Path, rel: &str) -> Option<Related> {
    let mut dir = parent(rel);
    loop {
        for b in BUILD_FILES {
            let path = join(dir, b);
            let Ok(data) = fs::read_to_string(root.join(&path)) else {
                continue;
            };
            let in_pkg = if dir.is_empty() {
                rel
            } else {
                &rel[dir.len() + 1..]
            };
            let (line, target) = find_target(&data, in_pkg).unwrap_or((1, None));
            return Some(Related {
                path,
                line,
                kind: "build",
                target,
            });
        }
        if dir.is_empty() {
            return None;
        }
        dir = parent(dir);
    }
}

/// Finds `"name"` or `":name"` in a BUILD file and the rule around it:
/// the line where the rule starts and its `name = "..."`.
fn find_target(data: &str, name: &str) -> Option<(u64, Option<String>)> {
    let lines: Vec<&str> = data.lines().collect();
    let quoted = [format!("\"{}\"", name), format!("\":{}\"", name)];
    let at = lines
        .iter()
        .position(|l| quoted.iter().any(|q| l.contains(q.as_str())))?;
    // A rule starts at column 0 with `kind(`.
    let start = (0..=at).rev().find(|&i| {
        let l = lines[i];
        l.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && l.split('(').next().is_some_and(|k| {
                l.contains('(')
                    && k.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            })
    })?;
    let name = lines[start..]
        .iter()
        .take_while(|l| !l.starts_with(')'))
        .find_map(|l| {
            let t = l.trim_start();
            let rest = t.strip_prefix("name")?.trim_start().strip_prefix('=')?;
            let rest = rest.trim_start().strip_prefix('"')?;
            Some(rest.split('"').next()?.to_string())
        });
    Some((start as u64 + 1, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, data: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    fn show(v: &[Related]) -> Vec<String> {
        v.iter()
            .map(|r| match &r.target {
                Some(t) => format!("{} {}:{} :{}", r.kind, r.path, r.line, t),
                None => format!("{} {}:{}", r.kind, r.path, r.line),
            })
            .collect()
    }

    #[test]
    fn cc_header_test_and_target() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(r, "kernels/widget.h", "");
        put(r, "kernels/widget.cc", "");
        put(r, "kernels/widget_test.cc", "");
        put(r, "kernels/widgets.cc", "");
        put(r, "kernels/widget.o", "");
        put(
            r,
            "kernels/BUILD",
            "load(\"//x:defs.bzl\", \"x\")\n\ncc_library(\n    name = \"widget\",\n    srcs = [\"widget.cc\"],\n    hdrs = [\"widget.h\"],\n)\n\ncc_test(\n    name = \"widget_test\",\n    srcs = [\"widget_test.cc\"],\n    deps = [\":widget\"],\n)\n",
        );
        assert_eq!(
            show(&related(r, "kernels/widget.cc")),
            vec![
                "header kernels/widget.h:1",
                "test kernels/widget_test.cc:1",
                "build kernels/BUILD:3 :widget"
            ]
        );
        assert_eq!(
            show(&related(r, "kernels/widget_test.cc")),
            vec![
                "header kernels/widget.h:1",
                "source kernels/widget.cc:1",
                "build kernels/BUILD:9 :widget_test"
            ]
        );
        assert!(related(r, "kernels/BUILD").is_empty());
    }

    #[test]
    fn python_tests_folder_and_parent_package() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(r, "train/trainer.py", "");
        put(r, "train/tests/test_trainer.py", "");
        put(
            r,
            "BUILD.bazel",
            "py_library(\n    name = \"all\",\n    srcs = glob([\"**/*.py\"]),\n)\n",
        );
        assert_eq!(
            show(&related(r, "train/trainer.py")),
            vec!["test train/tests/test_trainer.py:1", "build BUILD.bazel:1"]
        );
        assert_eq!(
            show(&related(r, "train/tests/test_trainer.py")),
            vec!["source train/trainer.py:1", "build BUILD.bazel:1"]
        );
    }

    #[test]
    fn subpath_in_package_and_no_build() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        put(
            r,
            "pkg/BUILD",
            "go_library(\n    name = \"lib\",\n    srcs = [\"sub/a.go\"],\n)\n",
        );
        put(r, "pkg/sub/a.go", "");
        assert_eq!(
            show(&related(r, "pkg/sub/a.go")),
            vec!["build pkg/BUILD:1 :lib"]
        );
        put(r, "web/app.ts", "");
        put(r, "web/app.test.ts", "");
        assert_eq!(
            show(&related(r, "web/app.ts")),
            vec!["test web/app.test.ts:1"]
        );
    }
}
