pub fn is_absolute(path: &str) -> bool {
	if path.starts_with('/') || path.starts_with('\\') {
		return true;
	}

	let bytes = path.as_bytes();
	bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\')
}

pub fn normalize(path: &str) -> String {
	let path = path.replace('\\', "/");
	let (prefix, rest) = if let Some(rest) = path.strip_prefix("//") {
		("//", rest)
	} else if let Some((drive, rest)) = drive_prefix(&path) {
		(drive, rest)
	} else if let Some(rest) = path.strip_prefix('/') {
		("/", rest)
	} else {
		("", path.as_str())
	};

	let absolute = !prefix.is_empty();
	let mut parts: Vec<&str> = Vec::new();

	for part in rest.split('/') {
		match part {
			"" | "." => {}
			".." => {
				if matches!(parts.last(), Some(last) if *last != "..") {
					parts.pop();
				} else if !absolute {
					parts.push("..");
				}
			}
			other => parts.push(other),
		}
	}

	let joined = parts.join("/");
	match (prefix, joined.is_empty()) {
		("", true) => ".".to_string(),
		("", false) => joined,
		(prefix, true) => prefix.to_string(),
		("C:", _) => format!("{prefix}/{joined}"),
		(prefix, _) => format!("{prefix}{joined}"),
	}
}

fn drive_prefix(path: &str) -> Option<(&str, &str)> {
	let bytes = path.as_bytes();
	if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
		return None;
	}
	Some((&path[..2], &path[2..]))
}

pub fn join(base: &str, relative: &str) -> String {
	if is_absolute(relative) {
		return normalize(relative);
	}
	normalize(&format!("{base}/{relative}"))
}

pub fn strip_root(path: &str, root: &str) -> String {
	let normalized = normalize(path);
	let root = normalize(root);
	if normalized == root {
		return ".".to_string();
	}
	match normalized.strip_prefix(&format!("{root}/")) {
		Some(relative) => relative.to_string(),
		None => normalized,
	}
}

pub fn parent(path: &str) -> String {
	let normalized = normalize(path);
	match normalized.rfind('/') {
		Some(0) => "/".to_string(),
		Some(index) => normalized[..index].to_string(),
		None => ".".to_string(),
	}
}

pub fn file_name(path: &str) -> &str {
	path.rsplit('/').next().unwrap_or(path)
}

pub fn extension(path: &str) -> &str {
	let name = file_name(path);
	match name.find('.') {
		Some(index) => &name[index..],
		None => "",
	}
}

pub fn last_extension(path: &str) -> &str {
	let name = file_name(path);
	match name.rfind('.') {
		Some(index) if index > 0 => &name[index..],
		_ => "",
	}
}

pub fn stem(path: &str) -> &str {
	let name = file_name(path);
	match name.find('.') {
		Some(index) if index > 0 => &name[..index],
		_ => name,
	}
}

pub fn relative_to(path: &str, base: &str) -> String {
	let target = normalize(path);
	let origin = normalize(base);
	let target_parts: Vec<&str> = target.split('/').filter(|part| *part != ".").collect();
	let origin_parts: Vec<&str> = origin.split('/').filter(|part| *part != ".").collect();
	let shared = target_parts
		.iter()
		.zip(origin_parts.iter())
		.take_while(|(a, b)| a == b)
		.count();
	let mut result: Vec<&str> = vec![".."; origin_parts.len() - shared];
	result.extend(&target_parts[shared..]);
	if result.is_empty() {
		return ".".to_string();
	}
	result.join("/")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn normalize_collapses_dots_and_parent_segments() {
		assert_eq!(normalize("./src//base/../io"), "src/io");
		assert_eq!(normalize(""), ".");
		assert_eq!(normalize("../x/../.."), "../..");
		assert_eq!(normalize("/usr/./lib/../include"), "/usr/include");
	}

	#[test]
	fn join_keeps_absolute_paths_and_resolves_relative_ones() {
		assert_eq!(join("src", "base/x.cpp"), "src/base/x.cpp");
		assert_eq!(join("src", "/abs/x.cpp"), "/abs/x.cpp");
		assert_eq!(join(".", "a"), "a");
		assert_eq!(join("src/io", "../base"), "src/base");
	}

	#[test]
	fn strip_root_makes_paths_inside_the_root_relative() {
		assert_eq!(strip_root("/w/src/a.c", "/w"), "src/a.c");
		assert_eq!(strip_root("/w", "/w"), ".");
		assert_eq!(strip_root("/usr/include", "/w"), "/usr/include");
		assert_eq!(strip_root("/work/src", "/w"), "/work/src");
	}

	#[test]
	fn name_parts_follow_cmake_conventions() {
		assert_eq!(file_name("a/b/c.tar.gz"), "c.tar.gz");
		assert_eq!(extension("a/c.tar.gz"), ".tar.gz");
		assert_eq!(last_extension("a/c.tar.gz"), ".gz");
		assert_eq!(stem("a/c.tar.gz"), "c");
		assert_eq!(parent("a/b/c"), "a/b");
		assert_eq!(parent("c"), ".");
	}

	#[test]
	fn windows_paths_keep_their_drive_and_normalize_separators() {
		assert!(is_absolute("C:/src/a.c"));
		assert!(is_absolute("C:\\src\\a.c"));
		assert_eq!(normalize("C:\\src\\a.c"), "C:/src/a.c");
		assert_eq!(normalize("C:\\src\\..\\a.c"), "C:/a.c");
		assert_eq!(strip_root("C:/work/src/a.c", "C:/work"), "src/a.c");
		assert_eq!(join("C:/work/src", "a.c"), "C:/work/src/a.c");
	}

	#[test]
	fn relative_paths_climb_out_of_the_base_when_needed() {
		assert_eq!(relative_to("src/a/b.cpp", "src"), "a/b.cpp");
		assert_eq!(relative_to("src/a", "src/b/c"), "../../a");
		assert_eq!(relative_to("src", "src"), ".");
	}
}
