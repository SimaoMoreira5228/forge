use std::path::{Path, PathBuf};

pub fn glob_match(pattern: &str, path: &str) -> bool {
	let pat: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
	let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
	match_segments(&pat, &segs)
}

fn match_segments(pat: &[&str], segs: &[&str]) -> bool {
	match pat.split_first() {
		None => segs.is_empty(),
		Some((&"**", rest)) => (0..=segs.len()).any(|skip| match_segments(rest, &segs[skip..])),
		Some((segment, rest)) => {
			let Some((head, tail)) = segs.split_first() else {
				return false;
			};
			segment_matches(segment, head) && match_segments(rest, tail)
		}
	}
}

fn segment_matches(pattern: &str, name: &str) -> bool {
	let p: Vec<char> = pattern.chars().collect();
	let n: Vec<char> = name.chars().collect();
	let (mut pi, mut ni) = (0usize, 0usize);
	let (mut star, mut mark) = (None::<usize>, 0usize);
	while ni < n.len() {
		if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
			pi += 1;
			ni += 1;
		} else if pi < p.len() && p[pi] == '*' {
			star = Some(pi);
			pi += 1;
			mark = ni;
		} else if let Some(s) = star {
			pi = s + 1;
			mark += 1;
			ni = mark;
		} else {
			return false;
		}
	}
	while pi < p.len() && p[pi] == '*' {
		pi += 1;
	}
	pi == p.len()
}

pub fn list_files(root: &Path) -> std::io::Result<Vec<String>> {
	let mut out = Vec::new();
	let mut stack = vec![String::new()];
	while let Some(rel) = stack.pop() {
		let abs = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
		let Ok(entries) = std::fs::read_dir(&abs) else {
			continue;
		};
		for entry in entries.flatten() {
			let name = entry.file_name().to_string_lossy().into_owned();
			let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
			if entry.file_type().is_ok_and(|t| t.is_dir()) {
				stack.push(child);
			} else {
				out.push(child);
			}
		}
	}
	out.sort();
	Ok(out)
}

pub fn expand_glob(root: &Path, pattern: &str) -> std::io::Result<Vec<PathBuf>> {
	let segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
	let prefix_len = segments
		.iter()
		.position(|segment| segment.contains('*') || segment.contains('?'))
		.unwrap_or(segments.len());
	if prefix_len == segments.len() {
		let path = root.join(pattern);
		return Ok(path.is_file().then_some(PathBuf::from(pattern)).into_iter().collect());
	}
	let prefix = segments[..prefix_len].join("/");
	let scan_root = root.join(&prefix);
	let suffix = segments[prefix_len..].join("/");
	Ok(list_files(&scan_root)?
		.into_iter()
		.filter(|rel| glob_match(&suffix, rel))
		.map(|rel| {
			if prefix.is_empty() {
				PathBuf::from(rel)
			} else {
				PathBuf::from(format!("{prefix}/{rel}"))
			}
		})
		.collect())
}

pub fn toolchain_glob(root: &Path, pattern: &str) -> Result<Vec<String>, String> {
	if is_rooted(pattern) || pattern.split(['/', '\\']).any(|segment| segment == "..") {
		return Err(format!("toolchain glob must stay inside the toolchain: {pattern}"));
	}
	expand_glob(root, pattern)
		.map(|hits| hits.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
		.map_err(|e| e.to_string())
}

pub fn toolchain_read(root: &Path, path: &str) -> Result<String, String> {
	if is_rooted(path) || path.split(['/', '\\']).any(|segment| segment == "..") {
		return Err(format!("toolchain read must stay inside the toolchain: {path}"));
	}
	std::fs::read_to_string(root.join(path)).map_err(|e| format!("cannot read {}: {e}", root.join(path).display()))
}

fn is_rooted(path: &str) -> bool {
	path.starts_with('/') || path.starts_with('\\') || Path::new(path).is_absolute()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn toolchain_paths_stay_inside_their_root() {
		let tmp = std::env::temp_dir().join(format!("forge-toolchain-glob-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&tmp);
		std::fs::create_dir_all(tmp.join("src/runtime")).unwrap();
		std::fs::write(tmp.join("src/runtime/a.go"), "package runtime\n").unwrap();
		assert_eq!(
			toolchain_glob(&tmp, "src/runtime/*.go").unwrap(),
			vec!["src/runtime/a.go".to_string()]
		);
		assert!(toolchain_glob(&tmp, "/abs/*.go").is_err());
		assert!(toolchain_glob(&tmp, "src/../escape").is_err());
		assert!(toolchain_read(&tmp, "src/runtime/a.go").unwrap().contains("package runtime"));
		assert!(toolchain_read(&tmp, "/abs").is_err());
		assert!(toolchain_read(&tmp, "../escape").is_err());
		let _ = std::fs::remove_dir_all(&tmp);
	}

	#[test]
	fn single_star_stays_in_segment() {
		assert!(glob_match("lib/*.cpp", "lib/math.cpp"));
		assert!(!glob_match("lib/*.cpp", "lib/a/b.cpp"));
		assert!(glob_match("src/*.c", "src/main.c"));
	}

	#[test]
	fn double_star_spans_directories() {
		assert!(glob_match("src/**/*.c", "src/main.c"));
		assert!(glob_match("src/**/*.c", "src/deep/nested/x.c"));
		assert!(!glob_match("src/**/*.c", "other/main.c"));
		assert!(glob_match("**/*.md", "README.md"));
	}

	#[test]
	fn question_mark_and_exact() {
		assert!(glob_match("?.c", "a.c"));
		assert!(!glob_match("?.c", "ab.c"));
		assert!(glob_match("FORGE.toml", "FORGE.toml"));
	}

	#[test]
	fn segment_wildcard_basics() {
		assert!(segment_matches("*", "anything"));
		assert!(segment_matches("a*", "abc"));
		assert!(segment_matches("*c", "abc"));
		assert!(segment_matches("a*c", "abc"));
		assert!(!segment_matches("a*b", "acbbx"));
		assert!(segment_matches("a*?", "axb"));
	}

	#[test]
	fn expand_walks_tree_sorted() {
		let tmp = std::env::temp_dir().join(format!("forge-glob-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&tmp);
		std::fs::create_dir_all(tmp.join("lib/deep")).unwrap();
		std::fs::write(tmp.join("lib/b.cpp"), "").unwrap();
		std::fs::write(tmp.join("lib/deep/a.cpp"), "").unwrap();
		std::fs::write(tmp.join("lib/skip.txt"), "").unwrap();

		let hits = expand_glob(&tmp, "lib/**/*.cpp").unwrap();
		assert_eq!(hits, vec![PathBuf::from("lib/b.cpp"), PathBuf::from("lib/deep/a.cpp")]);
		let _ = std::fs::remove_dir_all(&tmp);
	}
}
