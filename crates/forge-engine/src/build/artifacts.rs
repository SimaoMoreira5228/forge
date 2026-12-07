use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::store::hasher;

const OPEN: &str = "{artifact:";

pub struct Substituted {
	pub text: String,
	pub used: Vec<String>,
}

pub fn substitute(text: &str, artifacts: &BTreeMap<String, String>) -> Result<Substituted, String> {
	let mut output = String::with_capacity(text.len());
	let mut used = Vec::new();
	let mut rest = text;
	while let Some(start) = rest.find(OPEN) {
		output.push_str(&rest[..start]);
		let after = &rest[start + OPEN.len()..];
		let Some(end) = after.find('}') else {
			return Err(format!("unterminated `{OPEN}` reference"));
		};

		let name = &after[..end];
		let path = artifacts
			.get(name)
			.ok_or_else(|| format!("`{name}` is not a dependency that produces an archive"))?;
		output.push_str(path);
		if !used.iter().any(|existing| existing == name) {
			used.push(name.to_string());
		}
		rest = &after[end + 1..];
	}
	output.push_str(rest);
	Ok(Substituted { text: output, used })
}

pub(crate) fn lib_path(profile: &str, package: &str, filename: &str) -> PathBuf {
	PathBuf::from(if package.is_empty() {
		format!("forge-out/lib/{profile}/{filename}")
	} else {
		format!("forge-out/lib/{profile}/{package}/{filename}")
	})
}

pub(crate) fn artifact_path(source: &Path, profile: &str, namespace: &str, category: &str) -> Result<String, String> {
	let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("src");
	if source.to_string_lossy().contains('\\') {
		return Err(format!(
			"artifact_path requires a workspace-relative source path, got {source:?}"
		));
	}
	for fragment in [profile, namespace, category, stem] {
		if fragment.is_empty() || matches!(fragment, "." | "..") || fragment.contains(['/', '\\', ':', '\0']) {
			return Err(format!("artifact_path requires single path components, got {fragment:?}"));
		}
	}
	let suffix = hasher::hex(blake3::hash(source.to_string_lossy().as_bytes()).as_bytes())[..8].to_string();
	Ok(format!("forge-out/{category}/{profile}/{namespace}_{stem}_{suffix}"))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn artifacts() -> BTreeMap<String, String> {
		BTreeMap::from([("io".to_string(), "forge-out/lib/debug/libio.a".to_string())])
	}

	#[test]
	fn references_are_replaced_with_archive_paths() {
		let result = substitute("a {artifact:io} b {artifact:io}", &artifacts()).unwrap();
		assert_eq!(result.text, "a forge-out/lib/debug/libio.a b forge-out/lib/debug/libio.a");
		assert_eq!(result.used, vec!["io"]);
	}

	#[test]
	fn unknown_and_unterminated_references_are_errors() {
		assert!(substitute("{artifact:nope}", &artifacts()).is_err());
		assert!(substitute("{artifact:io", &artifacts()).is_err());
	}
}
