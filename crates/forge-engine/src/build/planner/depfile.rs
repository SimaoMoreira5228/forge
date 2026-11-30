use std::path::{Path, PathBuf};

use super::path_string;

fn is_absolute_like(path: &Path) -> bool {
	path.is_absolute() || matches!(path.components().next(), Some(std::path::Component::RootDir))
}

pub(super) fn depfile_inputs(workspace: &Path, depfile: &Path, toolchains: &[PathBuf]) -> Result<Vec<String>, String> {
	let workspace = std::path::absolute(workspace).map_err(|e| e.to_string())?;
	let path = workspace.join(depfile);
	let text = match std::fs::read_to_string(&path) {
		Ok(text) => text,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
		Err(e) => return Err(format!("cannot read depfile {}: {e}", path.display())),
	};
	forge_core::depfile::parse(&text)
		.into_iter()
		.filter_map(|input| depfile_input_path(&workspace, Path::new(&input), toolchains).transpose())
		.map(|result| result.map(|p| path_string(&p)))
		.collect()
}

pub(super) fn depfile_input_path(workspace: &Path, input: &Path, toolchains: &[PathBuf]) -> Result<Option<PathBuf>, String> {
	if is_absolute_like(input) && toolchains.iter().any(|root| input.starts_with(root)) {
		return Ok(None);
	}
	let relative = if let Ok(path) = input.strip_prefix("FORGE_EXEC_ROOT") {
		path
	} else if is_absolute_like(input) {
		if let Ok(path) = input.strip_prefix(workspace.join("forge-out/exec")) {
			path
		} else if let Ok(path) = input.strip_prefix(workspace.join("forge-out/sandbox")) {
			let mut components = path.components();
			components.next();
			components.as_path()
		} else {
			input
				.strip_prefix(workspace)
				.map_err(|_| format!("depfile input is outside workspace: {}", input.display()))?
		}
	} else {
		input
	};
	let mut normalized = PathBuf::new();
	for component in relative.components() {
		match component {
			std::path::Component::CurDir => {}
			std::path::Component::Normal(part) => normalized.push(part),
			std::path::Component::ParentDir if normalized.pop() => {}
			_ => return Err(format!("depfile input escapes workspace: {}", input.display())),
		}
	}
	if normalized.as_os_str().is_empty() {
		return Err(format!("depfile input is not a file path: {}", input.display()));
	}
	Ok(Some(normalized))
}
