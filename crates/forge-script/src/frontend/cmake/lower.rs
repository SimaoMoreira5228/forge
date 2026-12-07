use std::collections::HashMap;
use std::path::Path;

use forge_cmake::{Project, Resolved, TargetKind, language_of, paths};
use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::declaration::{FieldsBuilder, TargetDecl, TargetKind as DeclKind};

const HEADER_EXTENSIONS: &[&str] = &["h", "hh", "hpp", "hxx", "h++", "inc", "inl", "ipp", "tcc"];

pub fn lower(
	project: &Project,
	resolved: &[Resolved],
	workspace: &Path,
	package: &str,
) -> Result<Vec<TargetDecl>, ForgeDiagnostic> {
	let mut headers = HeaderIndex::new(workspace);
	let mut declarations = Vec::new();
	for target in resolved {
		declarations.push(lower_target(project, target, package, &mut headers)?);
	}
	Ok(declarations)
}

fn lower_target(
	project: &Project,
	target: &Resolved,
	package: &str,
	headers: &mut HeaderIndex,
) -> Result<TargetDecl, ForgeDiagnostic> {
	let kind = match target.kind {
		TargetKind::Static => DeclKind::Library,
		TargetKind::Executable => DeclKind::Binary,
		other => return Err(unsupported_kind(project, target, other)),
	};

	let relative = |path: &str| -> String {
		if paths::is_absolute(path) || package.is_empty() {
			return path.to_string();
		}
		paths::relative_to(path, package)
	};

	let mut sources = Vec::new();
	let mut header_files: Vec<String> = Vec::new();
	for source in &target.sources {
		reject_per_source_options(project, target, source)?;
		if language_of(source).is_some() {
			sources.push(relative(source));
			header_files.extend(headers.next_to(source));
		} else if is_header(source) {
			header_files.push(source.clone());
		} else {
			return Err(unsupported_source(project, target, source));
		}
	}
	for directory in &target.include_dirs {
		if !paths::is_absolute(&directory.path) {
			header_files.extend(headers.under(&directory.path));
		}
	}
	header_files.sort();
	header_files.dedup();

	let mut builder = FieldsBuilder::new(kind, target.name.clone())?;
	builder.string_list("srcs", sources)?;
	builder.string_list("hdrs", header_files.iter().map(|path| relative(path)).collect())?;
	builder.string_list(
		"includes",
		target.include_dirs.iter().map(|dir| relative(&dir.path)).collect(),
	)?;
	builder.string_list("defines", target.definitions.clone())?;
	builder.string_list("flags", target.options.clone())?;
	for dependency in &target.dependencies {
		builder.dependency(dependency.clone(), forge_core::DependencyEdge::Hard)?;
	}
	if kind == DeclKind::Binary {
		builder.string_list("system_libs", target.system_libs.clone())?;
		builder.string_list("link_flags", target.link_options.clone())?;
	}
	if let Some(standard) = &target.standard {
		builder.string("standard", standard.clone())?;
	}
	builder.finish()
}

fn is_header(source: &str) -> bool {
	let extension = source.rsplit('.').next().unwrap_or_default();
	HEADER_EXTENSIONS.contains(&extension)
}

fn definition_site(project: &Project, target: &Resolved) -> String {
	project
		.target(&target.name)
		.and_then(|found| found.defined_at.as_ref())
		.map(|span| format!(" (defined at {span})"))
		.unwrap_or_default()
}

fn unsupported_kind(project: &Project, target: &Resolved, kind: TargetKind) -> ForgeDiagnostic {
	ForgeDiagnostic::error(
		codes::script::CMAKE_UNSUPPORTED,
		format!(
			"CMake target `{}` is a {}, which forge cannot build{}",
			target.name,
			kind.name(),
			definition_site(project, target)
		),
	)
	.with_help("forge builds static libraries and executables; make the target STATIC or exclude it from the build")
}

fn unsupported_source(project: &Project, target: &Resolved, source: &str) -> ForgeDiagnostic {
	ForgeDiagnostic::error(
		codes::script::CMAKE_UNSUPPORTED,
		format!(
			"source `{source}` of target `{}` is neither C nor C++{}",
			target.name,
			definition_site(project, target)
		),
	)
	.with_help("only .c, .cc, .cpp, .cxx sources and common header extensions are supported")
}

fn reject_per_source_options(project: &Project, target: &Resolved, source: &str) -> Result<(), ForgeDiagnostic> {
	let Some(properties) = project.source_properties.get(source) else {
		return Ok(());
	};
	if properties.definitions.is_empty() && properties.options.is_empty() {
		return Ok(());
	}
	Err(ForgeDiagnostic::error(
		codes::script::CMAKE_UNSUPPORTED,
		format!(
			"per-source compile options on `{source}` are not supported{}",
			definition_site(project, target)
		),
	)
	.with_help("move the source into its own library so the options can apply to the whole target"))
}

struct HeaderIndex<'a> {
	workspace: &'a Path,
	recursive: HashMap<String, Vec<String>>,
}

impl<'a> HeaderIndex<'a> {
	fn new(workspace: &'a Path) -> Self {
		Self {
			workspace,
			recursive: HashMap::new(),
		}
	}

	fn next_to(&self, source: &str) -> Vec<String> {
		let directory = paths::parent(source);
		let Ok(entries) = std::fs::read_dir(self.workspace.join(&directory)) else {
			return Vec::new();
		};
		entries
			.flatten()
			.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
			.map(|entry| entry.file_name().to_string_lossy().into_owned())
			.filter(|name| is_header(name))
			.map(|name| paths::join(&directory, &name))
			.collect()
	}

	fn under(&mut self, directory: &str) -> Vec<String> {
		if let Some(cached) = self.recursive.get(directory) {
			return cached.clone();
		}
		let mut found = Vec::new();
		let mut pending = vec![paths::normalize(directory)];
		while let Some(current) = pending.pop() {
			let Ok(entries) = std::fs::read_dir(self.workspace.join(&current)) else {
				continue;
			};
			for entry in entries.flatten() {
				let name = entry.file_name().to_string_lossy().into_owned();
				let path = paths::join(&current, &name);
				let Ok(kind) = entry.file_type() else {
					continue;
				};
				if kind.is_dir() {
					if !name.starts_with('.') && name != "forge-out" {
						pending.push(path);
					}
				} else if is_header(&name) {
					found.push(path);
				}
			}
		}
		found.sort();
		self.recursive.insert(directory.to_string(), found.clone());
		found
	}
}
