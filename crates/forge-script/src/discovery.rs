use std::path::{Path, PathBuf};

use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::frontend::{self, Frontend};
use crate::workspace::Discovery;

#[derive(Debug, Clone)]
pub struct PackageSource {
	pub package: String,
	pub file: PathBuf,
	pub frontend: &'static str,
	pub subrepo: Option<String>,
	pub root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SubrepoRoot {
	pub name: String,
	pub root: PathBuf,
	pub frontends: Vec<String>,
	pub discover: bool,
}

const ALWAYS_SKIP: &[&str] = &["forge-out", ".forge", ".git", "target", "node_modules"];

pub fn discover_packages(
	workspace: &Path,
	discovery: &Discovery,
	subrepos: &[SubrepoRoot],
) -> Result<Vec<PackageSource>, ForgeDiagnostic> {
	let mut found = Vec::new();
	let include = if discovery.include.is_empty() {
		vec![PathBuf::from(".")]
	} else {
		discovery.include.clone()
	};

	let frontends = enabled_frontends(&discovery.frontends)?;
	for root_dir in include {
		walk(workspace.join(root_dir), discovery, &frontends, None, workspace, &mut found)?;
	}

	for subrepo in subrepos.iter().filter(|subrepo| subrepo.discover) {
		let frontends = match &subrepo.frontends {
			names if names.is_empty() => enabled_frontends(&discovery.frontends)?,
			names => enabled_frontends(names)?,
		};
		if !subrepo.root.is_dir() {
			return Err(ForgeDiagnostic::error(
				codes::inputs::MISSING_INPUT,
				format!("subrepo `{}` root {} does not exist", subrepo.name, subrepo.root.display()),
			));
		}
		walk(
			subrepo.root.clone(),
			discovery,
			&frontends,
			Some(subrepo.name.clone()),
			&subrepo.root,
			&mut found,
		)?;
	}

	found.sort_by(|a, b| {
		(a.subrepo.as_deref().unwrap_or(""), &a.package).cmp(&(b.subrepo.as_deref().unwrap_or(""), &b.package))
	});
	Ok(found)
}

fn enabled_frontends(names: &[String]) -> Result<Vec<&'static dyn Frontend>, ForgeDiagnostic> {
	names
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
	discovery: &Discovery,
	frontends: &[&'static dyn Frontend],
	subrepo: Option<String>,
	root: &Path,
	found: &mut Vec<PackageSource>,
) -> Result<(), ForgeDiagnostic> {
	if let Some((file, frontend)) = config_file_in(&dir, frontends) {
		let package = dir
			.strip_prefix(root)
			.map(|path| path.to_string_lossy().into_owned())
			.unwrap_or_default();
		found.push(PackageSource {
			package,
			file,
			frontend,
			subrepo,
			root: root.to_path_buf(),
		});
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

		walk(path, discovery, frontends, subrepo.clone(), root, found)?;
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
		let found = discover_packages(&dir, &discovery(&["toml", "rhai"]), &[]).unwrap();
		let owners: Vec<_> = found
			.iter()
			.map(|package| (package.package.as_str(), package.frontend))
			.collect();
		assert_eq!(owners, vec![("a", "toml"), ("b", "rhai")]);
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn disabled_frontends_are_not_discovered() {
		let dir = workspace("disabled");
		let found = discover_packages(&dir, &discovery(&["toml"]), &[]).unwrap();
		assert_eq!(found.len(), 1);
		assert_eq!(found[0].package, "a");
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn unknown_frontends_are_rejected_with_the_available_names() {
		let dir = workspace("unknown");
		let error = discover_packages(&dir, &discovery(&["lua"]), &[]).unwrap_err();
		assert!(error.message.contains("unknown frontend `lua`"));
		assert!(error.help.unwrap().contains("toml, rhai"));
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn subrepo_packages_are_namespaced_and_rooted_at_the_subrepo() {
		let dir = workspace("subrepo");
		let subrepo_root = dir.join("vendor/codec");
		std::fs::create_dir_all(subrepo_root.join("lib")).unwrap();
		std::fs::write(subrepo_root.join("lib/FORGE.toml"), "").unwrap();
		let root_name = "codec".to_string();
		let subrepos = vec![SubrepoRoot {
			name: root_name,
			root: subrepo_root.clone(),
			frontends: vec!["toml".into()],
			discover: true,
		}];

		let found = discover_packages(&dir, &discovery(&["toml"]), &subrepos).unwrap();
		let subrepo_packages: Vec<_> = found
			.iter()
			.filter(|package| package.subrepo.is_some())
			.map(|package| package.package.as_str())
			.collect();
		assert_eq!(subrepo_packages, vec!["lib"]);
		assert!(
			found
				.iter()
				.all(|package| package.root == subrepo_root || package.root == dir)
		);
		std::fs::remove_dir_all(dir).unwrap();
	}
}
