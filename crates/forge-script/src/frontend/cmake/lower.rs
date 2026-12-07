use std::collections::HashMap;
use std::path::Path;

use forge_cmake::{Language, Project, Resolved, TargetKind, is_assembly, is_compilable, language_of, paths};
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
		TargetKind::Static | TargetKind::Object => DeclKind::Library,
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
	let mut source_flags: Vec<(String, Vec<String>)> = Vec::new();
	let mut header_files: Vec<String> = Vec::new();
	for source in &target.sources {
		if is_compilable(source) {
			sources.push(relative(source));
			let flags = per_source_flags(project, source);
			if !flags.is_empty() {
				source_flags.push((relative(source), flags));
			}
			header_files.extend(headers.next_to(source));
			if !is_assembly(source) {
				header_files.push(source.clone());
			}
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

	let only_c = |sources: &[String]| {
		sources
			.iter()
			.all(|source| matches!(language_of(source), Some(Language::C)) || is_assembly(source))
	};
	let mut builder = FieldsBuilder::new(kind, target.name.clone())?;
	let c_only = only_c(&sources);
	builder.string_list("srcs", sources)?;
	builder.string_list("hdrs", header_files.iter().map(|path| relative(path)).collect())?;
	builder.string_list(
		"includes",
		target.include_dirs.iter().map(|dir| relative(&dir.path)).collect(),
	)?;
	builder.string_list("defines", target.definitions.clone())?;
	builder.string_list("flags", target.options.clone())?;
	for (source, flags) in source_flags {
		builder.source_flags(source, flags)?;
	}
	for dependency in &target.dependencies {
		builder.dependency(dependency.clone(), forge_core::DependencyEdge::Hard)?;
	}
	if kind == DeclKind::Binary {
		builder.string_list("system_libs", target.system_libs.clone())?;
		builder.string_list("link_flags", target.link_options.clone())?;
	}
	if let Some(standard) = &target.standard {
		builder.string("standard", standard.clone())?;
	} else if c_only {
		builder.string("standard", "gnu17".to_string())?;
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

fn per_source_flags(project: &Project, source: &str) -> Vec<String> {
	let Some(properties) = project.source_properties.get(source) else {
		return Vec::new();
	};

	let mut flags: Vec<String> = properties.definitions.iter().map(|define| format!("-D{define}")).collect();
	flags.extend(properties.options.iter().cloned());
	flags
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

	fn next_to(&mut self, source: &str) -> Vec<String> {
		let directory = paths::parent(source);
		self.under(&directory)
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
