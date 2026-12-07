use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use forge_cmake::genex::Genex;
use forge_cmake::model::TestSpec;
use forge_cmake::{
	CustomRule, Environment, Language, Project, Resolved, Runner, TargetKind, is_assembly, is_compilable, language_of, paths,
};
use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::declaration::{FieldsBuilder, TargetDecl, TargetKind as DeclKind};

const HEADER_EXTENSIONS: &[&str] = &["h", "hh", "hpp", "hxx", "h++", "inc", "inl", "ipp", "tcc"];

pub fn lower(
	project: &Project,
	resolved: &[Resolved],
	workspace: &Path,
	package: &str,
	test_data: &BTreeMap<String, Vec<String>>,
	custom: &[CustomRule],
	env: &Environment,
) -> Result<Vec<TargetDecl>, ForgeDiagnostic> {
	let mut headers = HeaderIndex::new(workspace);
	let tests = executable_tests(project)?;
	let produced_outputs: Vec<String> = custom.iter().flat_map(|rule| rule.outputs.iter().cloned()).collect();
	let mut declarations = Vec::new();

	for target in resolved {
		let references = artifact_references(target);

		let declaration = lower_target(project, env, target, package, &mut headers, &produced_outputs)?;
		declarations.push(declaration);

		let invocations = tests.get(target.name.as_str()).cloned().unwrap_or_default();
		for test in invocations {
			let data = test_data.get(&target.name);
			let declaration = lower_test_rule(project, env, target, test, data, workspace, &references)?;
			declarations.push(declaration);
		}
	}

	for rule in custom {
		declarations.push(lower_custom(rule)?);
	}

	Ok(declarations)
}

fn executable_tests(project: &Project) -> Result<HashMap<&str, Vec<&TestSpec>>, ForgeDiagnostic> {
	let mut tests: HashMap<&str, Vec<&TestSpec>> = HashMap::new();
	for test in &project.tests {
		let unsupported = |message: String| {
			ForgeDiagnostic::error(
				codes::script::CMAKE_UNSUPPORTED,
				format!("{message} (defined at {})", test.defined_at),
			)
			.with_help("forge runs tests that execute a built executable target")
		};

		let command = test.command.first().map(String::as_str).unwrap_or_default();
		if command == forge_cmake::custom::CMAKE_COMMAND {
			continue;
		}
		let executable = project
			.target(command)
			.filter(|target| target.kind == TargetKind::Executable && !target.imported)
			.ok_or_else(|| {
				unsupported(format!(
					"test `{}` runs `{command}`, which is not an executable target",
					test.name
				))
			})?;
		if test.working_directory.is_some() {
			return Err(unsupported(format!("test `{}` sets a working directory", test.name)));
		}

		tests.entry(executable.name.as_str()).or_default().push(test);
	}
	Ok(tests)
}

fn lower_target(
	project: &Project,
	env: &Environment,
	target: &Resolved,
	package: &str,
	headers: &mut HeaderIndex,
	produced_outputs: &[String],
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
		} else if is_header(source) {
			header_files.push(source.clone());
		} else {
			return Err(unsupported_source(project, target, source));
		}
	}
	let include_dirs: Vec<String> = target.include_dirs.iter().map(|directory| directory.path.clone()).collect();
	let mut discovered = std::collections::BTreeSet::new();
	for source in &sources {
		scan_includes(headers.workspace, source, &include_dirs, &mut discovered);
	}
	header_files.extend(discovered);
	header_files.sort();
	header_files.dedup();

	let only_c = |sources: &[String]| {
		sources
			.iter()
			.all(|source| matches!(language_of(source), Some(Language::C)) || is_assembly(source))
	};
	let mut builder = FieldsBuilder::new(kind, target.name.clone())?;
	let c_only = only_c(&sources);

	if let Some(compiler) = compiler_for(&env.compiler_id, c_only) {
		builder.string("compiler", compiler.to_string())?;
	}

	builder.string_list("srcs", sources)?;

	let header_paths: Vec<String> = header_files.iter().map(|path| relative(path)).collect();
	builder.string_list("hdrs", header_paths)?;

	let include_paths: Vec<String> = target
		.include_dirs
		.iter()
		.map(|directory| relative(&directory.path))
		.collect();
	builder.string_list("includes", include_paths)?;

	let root = paths::normalize(&headers.workspace.to_string_lossy());
	let root = format!("{}/", root.trim_end_matches('/'));
	let referenced = artifact_references(target);

	builder.string_list("defines", relocate_paths(&target.definitions, &root))?;
	builder.string_list("flags", relocate_paths(&target.options, &root))?;
	for (source, flags) in source_flags {
		builder.source_flags(source, flags)?;
	}
	for dependency in &target.dependencies {
		builder.dependency(dependency.clone(), forge_core::DependencyEdge::Hard)?;
	}
	for name in referenced.iter().filter(|name| !target.dependencies.contains(name)) {
		builder.dependency(name.clone(), forge_core::DependencyEdge::OrderOnly)?;
	}
	if kind != DeclKind::Library {
		builder.string_list("system_libs", target.system_libs.clone())?;

		let mut produced = Vec::new();
		let mut link_flags = Vec::new();
		for flag in relocate_paths(&target.link_options, &root) {
			if produced_outputs.iter().any(|output| output == &flag) {
				produced.push(flag);
			} else {
				link_flags.push(flag);
			}
		}

		builder.string_list("link_flags", link_flags)?;
		if !produced.is_empty() {
			builder.metadata(produced_archives(&produced))?;
		}
	}
	if let Some(standard) = &target.standard {
		builder.string("standard", standard.clone())?;
	} else if c_only {
		builder.string("standard", "gnu17".to_string())?;
	}
	builder.finish()
}

fn lower_test_rule(
	project: &Project,
	env: &Environment,
	target: &Resolved,
	test: &TestSpec,
	data: Option<&Vec<String>>,
	workspace: &Path,
	target_references: &[String],
) -> Result<TargetDecl, ForgeDiagnostic> {
	let genex = Genex {
		env,
		project,
		language: "CXX",
		link_context: false,
		artifacts: true,
	};
	let evaluate = |text: &str| -> Result<String, ForgeDiagnostic> {
		genex
			.evaluate(text)
			.map_err(|error| ForgeDiagnostic::error(codes::script::CMAKE_ERROR, error.to_string()))
	};

	let command = format!("{{artifact:{}}}", target.name);
	let mut args = Vec::new();
	for argument in &test.command[1..] {
		args.push(evaluate(argument)?);
	}

	let mut referenced = target_references.to_vec();
	forge_cmake::custom::collect_artifacts(&command, &mut referenced);
	for argument in &args {
		forge_cmake::custom::collect_artifacts(argument, &mut referenced);
	}
	referenced.sort();
	referenced.dedup();

	let mut builder = FieldsBuilder::new(DeclKind::Rule, test.name.clone())?;
	builder.string("command", command)?;
	builder.string_list("args", args)?;
	builder.boolean("test", true)?;
	builder.dependency(target.name.clone(), forge_core::DependencyEdge::Hard)?;

	for name in referenced.iter().filter(|name| *name != &target.name) {
		builder.dependency(name.clone(), forge_core::DependencyEdge::OrderOnly)?;
	}
	builder.string_list("artifacts", referenced.clone())?;

	let mut input_files = Vec::new();
	for entry in data.into_iter().flatten() {
		input_files.extend(super::data::expand(workspace, entry));
	}
	if !input_files.is_empty() {
		builder.string_list("inputs", input_files)?;
	}

	builder.finish()
}

fn compiler_for(compiler_id: &str, c_only: bool) -> Option<&'static str> {
	match compiler_id {
		"GNU" if c_only => Some("gcc"),
		"GNU" => Some("g++"),
		"Clang" | "AppleClang" if c_only => Some("clang"),
		"Clang" | "AppleClang" => Some("clang++"),
		_ => None,
	}
}

fn relocate_paths(values: &[String], root: &str) -> Vec<String> {
	let mut relocated = Vec::with_capacity(values.len());
	for value in values {
		relocated.push(value.replace(root, ""));
	}
	relocated
}

fn artifact_references(target: &Resolved) -> Vec<String> {
	let mut referenced = Vec::new();
	for value in target.definitions.iter().chain(&target.options) {
		forge_cmake::custom::collect_artifacts(value, &mut referenced);
	}
	referenced.sort();
	referenced.dedup();
	referenced
}

fn scan_includes(workspace: &Path, source: &str, include_dirs: &[String], seen: &mut std::collections::BTreeSet<String>) {
	let Ok(text) = std::fs::read_to_string(workspace.join(source)) else {
		return;
	};

	for line in text.lines() {
		let Some((name, quoted)) = include_target(line) else {
			continue;
		};
		let Some(found) = resolve_include(workspace, source, name, quoted, include_dirs) else {
			continue;
		};

		if seen.insert(found.clone()) {
			scan_includes(workspace, &found, include_dirs, seen);
		}
	}
}

fn include_target(line: &str) -> Option<(&str, bool)> {
	let rest = line.trim_start().strip_prefix('#')?;
	let rest = rest.trim_start().strip_prefix("include")?;
	let rest = rest.trim_start();

	if let Some(rest) = rest.strip_prefix('"') {
		let end = rest.find('"')?;
		return Some((&rest[..end], true));
	}

	let rest = rest.strip_prefix('<')?;
	let end = rest.find('>')?;
	Some((&rest[..end], false))
}

fn resolve_include(workspace: &Path, source: &str, name: &str, quoted: bool, include_dirs: &[String]) -> Option<String> {
	if paths::is_absolute(name) {
		return None;
	}

	let mut candidates = Vec::new();
	if quoted {
		candidates.push(paths::join(&paths::parent(source), name));
	}

	for directory in include_dirs {
		if paths::is_absolute(directory) {
			continue;
		}
		candidates.push(paths::join(directory, name));
	}

	candidates.into_iter().find(|candidate| workspace.join(candidate).is_file())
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

fn lower_custom(rule: &CustomRule) -> Result<TargetDecl, ForgeDiagnostic> {
	let mut builder = FieldsBuilder::new(DeclKind::Rule, rule.name.clone())?;
	let (command, mut args) = match &rule.runner {
		Runner::CmakeScript => {
			let executable = std::env::current_exe().map_err(|error| {
				ForgeDiagnostic::error(
					codes::script::CMAKE_ERROR,
					format!("cannot locate the forge executable to run a CMake script: {error}"),
				)
			})?;
			(executable.to_string_lossy().into_owned(), vec!["cmake-script".to_string()])
		}
		Runner::Program(program) => (program.clone(), Vec::new()),
	};
	args.extend(rule.args.iter().cloned());

	builder.string("command", command)?;
	builder.string_list("args", args)?;
	builder.string_list("inputs", rule.inputs.clone())?;
	if rule.test {
		builder.boolean("test", true)?;
	}
	for output in &rule.outputs {
		builder.output(output.clone(), false)?;
	}
	for (path, content) in &rule.writes {
		builder.write(path.clone(), content.clone())?;
	}
	for dependency in &rule.deps {
		builder.dependency(dependency.clone(), forge_core::DependencyEdge::Hard)?;
	}
	builder.finish()
}

fn produced_archives(paths: &[String]) -> toml::Table {
	let mut archives = toml::Table::new();
	for (index, path) in paths.iter().enumerate() {
		let mut entry = toml::Table::new();
		entry.insert("lib".to_string(), toml::Value::String(path.clone()));
		archives.insert(format!("produced_{index}"), toml::Value::Table(entry));
	}

	let mut c = toml::Table::new();
	c.insert("static".to_string(), toml::Value::Table(archives));
	let mut metadata = toml::Table::new();
	metadata.insert("c".to_string(), toml::Value::Table(c));
	metadata
}
