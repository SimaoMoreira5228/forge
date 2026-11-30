use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use forge_core::ActionSpec;
use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::toolchain::ResolvedToolchain;

fn is_absolute_like(path: &Path) -> bool {
	path.is_absolute() || matches!(path.components().next(), Some(std::path::Component::RootDir))
}

pub(crate) fn pinned_roots(toolchains: &std::collections::BTreeMap<String, ResolvedToolchain>) -> Vec<PathBuf> {
	toolchains
		.values()
		.filter(|tool| tool.pinned)
		.map(|tool| tool.root.clone())
		.collect()
}

pub(crate) fn listed_inputs(
	workspace: &Path,
	file: &Path,
	pinned_roots: &[PathBuf],
) -> Result<Option<Vec<PathBuf>>, String> {
	let workspace = std::path::absolute(workspace).map_err(|e| e.to_string())?;
	let text = match std::fs::read_to_string(file) {
		Ok(text) => text,
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(e) => return Err(format!("cannot read depfile {}: {e}", file.display())),
	};

	forge_core::depfile::parse(&text)
		.into_iter()
		.filter_map(|input| depfile_input_path(&workspace, Path::new(&input), pinned_roots).transpose())
		.collect::<Result<Vec<_>, _>>()
		.map(Some)
}

pub fn hashed_inputs(
	workspace: &Path,
	spec: &ActionSpec,
	pinned_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, ForgeDiagnostic> {
	let mut inputs: BTreeSet<PathBuf> = spec.inputs.iter().chain(&spec.execution_deps).cloned().collect();
	let Some(depfile) = &spec.depfile else {
		return Ok(inputs.into_iter().collect());
	};

	let listed = listed_inputs(workspace, &workspace.join(depfile), pinned_roots)
		.map_err(|e| ForgeDiagnostic::error(codes::inputs::MISSING_INPUT, format!("action `{}`: {e}", spec.name)))?;
	match listed {
		Some(listed) => inputs.extend(listed),
		None => inputs.extend(spec.staged_inputs.iter().cloned()),
	}

	Ok(inputs.into_iter().collect())
}

pub(crate) fn depfile_input_path(workspace: &Path, input: &Path, toolchains: &[PathBuf]) -> Result<Option<PathBuf>, String> {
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
		} else if let Ok(path) = input.strip_prefix(workspace) {
			path
		} else {
			return Ok(Some(input.to_path_buf()));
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
