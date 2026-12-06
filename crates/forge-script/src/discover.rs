use std::path::{Path, PathBuf};

use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::frontend::{self, Frontend};
use crate::workspace::Discovery;

#[derive(Debug, Clone)]
pub struct PackageSource {
	pub package: String,
	pub file: PathBuf,
	pub frontend: &'static str,
}

const ALWAYS_SKIP: &[&str] = &["forge-out", ".forge", ".git", "target", "node_modules"];

pub fn discover_packages(workspace: &Path, discovery: &Discovery) -> Result<Vec<PackageSource>, ForgeDiagnostic> {
	let frontends = enabled_frontends(discovery)?;
	let mut found = Vec::new();
	let include = if discovery.include.is_empty() {
		vec![PathBuf::from(".")]
	} else {
		discovery.include.clone()
	};
	for root_dir in include {
		walk(workspace.join(root_dir), workspace, discovery, &frontends, &mut found)?;
	}
	found.sort_by(|a, b| a.package.cmp(&b.package));
	Ok(found)
}

fn enabled_frontends(discovery: &Discovery) -> Result<Vec<&'static dyn Frontend>, ForgeDiagnostic> {
	discovery
		.frontends
		.iter()
		.map(|name| {
			frontend::named(name).ok_or_else(|| {
				ForgeDiagnostic::error(
					codes::script::PARSE_ERROR,
					format!("unknown frontend `{name}` in [discovery]"),
				)
				.with_help(format!("available frontends: {}", frontend::supported_names()))
			})
		})
		.collect()
}

fn config_file_in(dir: &Path, frontends: &[&'static dyn Frontend]) -> Option<(PathBuf, &'static str)> {
	frontends.iter().find_map(|frontend| {
		let candidate = dir.join(frontend.file_name());
		candidate.is_file().then(|| (candidate, frontend.name()))
	})
}

fn walk(
	dir: PathBuf,
	workspace: &Path,
	discovery: &Discovery,
	frontends: &[&'static dyn Frontend],
	found: &mut Vec<PackageSource>,
) -> Result<(), ForgeDiagnostic> {
	if let Some((file, frontend)) = config_file_in(&dir, frontends) {
		let package = dir
			.strip_prefix(workspace)
			.map(|p| p.to_string_lossy().into_owned())
			.unwrap_or_default();
		found.push(PackageSource { package, file, frontend });
		return Ok(());
	}

	let entries = std::fs::read_dir(&dir)
		.map_err(|e| ForgeDiagnostic::error(codes::inputs::MISSING_INPUT, format!("cannot read {}: {e}", dir.display())))?;
	for entry in entries.flatten() {
		let path = entry.path();
		if !entry.file_type().is_ok_and(|t| t.is_dir()) {
			continue;
		}
		let name = entry.file_name().to_string_lossy().into_owned();
		if ALWAYS_SKIP.contains(&name.as_str()) || discovery.exclude.iter().any(|x| x == &name) {
			continue;
		}
		walk(path, workspace, discovery, frontends, found)?;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn workspace(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("forge-discover-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("a")).unwrap();
		std::fs::create_dir_all(dir.join("b")).unwrap();
		std::fs::write(dir.join("a/FORGE.toml"), "").unwrap();
		std::fs::write(dir.join("b/FORGE.rhai"), "").unwrap();
		dir
	}

	fn discovery(frontends: &[&str]) -> Discovery {
		Discovery {
			include: vec![".".into()],
			exclude: Vec::new(),
			frontends: frontends.iter().map(|name| name.to_string()).collect(),
		}
	}

	#[test]
	fn packages_record_the_frontend_that_owns_their_file() {
		let dir = workspace("owners");
		let found = discover_packages(&dir, &discovery(&["toml", "rhai"])).unwrap();
		let owners: Vec<_> = found.iter().map(|p| (p.package.as_str(), p.frontend)).collect();
		assert_eq!(owners, vec![("a", "toml"), ("b", "rhai")]);
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn disabled_frontends_are_not_discovered() {
		let dir = workspace("disabled");
		let found = discover_packages(&dir, &discovery(&["toml"])).unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].package, "a");
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn unknown_frontends_are_rejected_with_the_available_names() {
		let dir = workspace("unknown");
		let error = discover_packages(&dir, &discovery(&["lua"])).unwrap_err();
		assert!(error.message.contains("unknown frontend `lua`"));
		assert!(error.help.unwrap().contains("toml, rhai"));
		std::fs::remove_dir_all(dir).unwrap();
	}
}
