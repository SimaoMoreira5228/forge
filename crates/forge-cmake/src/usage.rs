use std::collections::BTreeMap;

use crate::environment::Environment;
use crate::error::{CmakeError, Result};
use crate::expand::split_list;
use crate::genex::Genex;
use crate::model::{IncludeDir, Project, Target, TargetKind};

#[derive(Debug, Clone)]
pub struct Resolved {
	pub name: String,
	pub kind: TargetKind,
	pub sources: Vec<String>,
	pub include_dirs: Vec<IncludeDir>,
	pub definitions: Vec<String>,
	pub options: Vec<String>,
	pub link_options: Vec<String>,
	pub system_libs: Vec<String>,
	pub dependencies: Vec<String>,
	pub standard: Option<String>,
	pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
	C,
	Cxx,
}

impl Language {
	pub fn name(self) -> &'static str {
		match self {
			Language::C => "C",
			Language::Cxx => "CXX",
		}
	}
}

pub fn language_of(source: &str) -> Option<Language> {
	let extension = source.rsplit('.').next()?;
	match extension {
		"c" => Some(Language::C),
		"cc" | "cpp" | "cxx" | "C" | "c++" => Some(Language::Cxx),
		_ => None,
	}
}

pub fn is_assembly(source: &str) -> bool {
	source.ends_with(".S") || source.ends_with(".s")
}

pub fn is_compilable(source: &str) -> bool {
	language_of(source).is_some() || is_assembly(source)
}

pub fn languages_of(target: &Target) -> Vec<Language> {
	let mut languages = Vec::new();
	for source in &target.sources {
		if let Some(language) = language_of(source)
			&& !languages.contains(&language)
		{
			languages.push(language);
		}
	}
	languages
}

#[derive(Default)]
struct Accumulator {
	include_dirs: Vec<IncludeDir>,
	definitions: Vec<String>,
	options: Vec<String>,
	link_options: Vec<String>,
	features: Vec<String>,
	system_libs: Vec<String>,
	dependencies: Vec<String>,
	visited_usage: Vec<String>,
}

pub struct Resolver<'a> {
	env: &'a Environment,
	project: &'a Project,
	language: Language,
}

pub fn resolve_all(project: &Project, env: &Environment) -> Result<Vec<Resolved>> {
	let mut pending: Vec<String> = project
		.targets()
		.iter()
		.filter(|target| is_buildable_kind(target) && !target.properties.contains_key("EXCLUDE_FROM_ALL"))
		.map(|target| target.name.clone())
		.collect();
	for test in &project.tests {
		if let Some(name) = test.command.first()
			&& project.target(name).is_some_and(is_buildable_kind)
		{
			pending.push(project.canonical_name(name).to_string());
		}
	}

	let mut resolved: Vec<Resolved> = Vec::new();
	while let Some(name) = pending.pop() {
		if resolved.iter().any(|existing| existing.name == name) {
			continue;
		}
		let target = project.target(&name).expect("queued targets exist");
		let result = resolve_target(project, env, target)?;
		pending.extend(result.dependencies.iter().cloned());
		resolved.push(result);
	}

	let order: Vec<&str> = project.targets().iter().map(|target| target.name.as_str()).collect();
	resolved.sort_by_key(|result| order.iter().position(|name| *name == result.name));
	Ok(resolved)
}

fn is_buildable_kind(target: &Target) -> bool {
	!target.imported && target.kind != TargetKind::Interface && !is_empty_archive(target)
}

pub(crate) fn is_archive_target(target: &Target) -> bool {
	target.kind == TargetKind::Static && !target.imported && !is_empty_archive(target)
}

fn is_empty_archive(target: &Target) -> bool {
	matches!(target.kind, TargetKind::Static | TargetKind::Object)
		&& !target.sources.iter().any(|source| is_compilable(source))
}

fn resolve_target(project: &Project, env: &Environment, target: &Target) -> Result<Resolved> {
	let languages = languages_of(target);
	let primary = languages.first().copied().unwrap_or(Language::Cxx);
	let first = Resolver {
		env,
		project,
		language: primary,
	}
	.resolve(target)?;

	for other in languages.iter().skip(1) {
		let alternate = Resolver {
			env,
			project,
			language: *other,
		}
		.resolve(target)?;
		if alternate.differs_in_flags(&first) {
			return Err(CmakeError::unsupported(format!(
				"target `{}` mixes C and C++ sources with language-dependent compile options",
				target.name
			))
			.with_help("split the sources into one target per language"));
		}
	}
	Ok(first)
}

impl Resolved {
	fn differs_in_flags(&self, other: &Resolved) -> bool {
		self.options != other.options
			|| self.definitions != other.definitions
			|| self.include_dirs != other.include_dirs
			|| self.link_options != other.link_options
	}
}

impl Resolver<'_> {
	fn genex(&self, link_context: bool) -> Genex<'_> {
		Genex {
			env: self.env,
			project: self.project,
			language: self.language.name(),
			link_context,
			artifacts: false,
		}
	}

	fn root(&self) -> String {
		self.env.root.to_string_lossy().into_owned()
	}

	fn evaluate_list(&self, items: &[String], link_context: bool) -> Result<Vec<String>> {
		let genex = self.genex(link_context);
		let mut values = Vec::new();
		for item in items {
			values.extend(split_list(&genex.evaluate(item)?));
		}
		Ok(values)
	}

	fn evaluate_includes(&self, directories: &[IncludeDir]) -> Result<Vec<IncludeDir>> {
		let genex = self.genex(false);
		let mut values = Vec::new();
		for directory in directories {
			for path in split_list(&genex.evaluate(&directory.path)?) {
				values.push(IncludeDir {
					path: crate::paths::strip_root(&path, &self.root()),
					system: directory.system,
				});
			}
		}
		Ok(values)
	}

	fn resolve(&self, target: &Target) -> Result<Resolved> {
		let mut state = Accumulator::default();
		self.append_requirements(&mut state, &target.build)?;

		let items = self.evaluate_list(&target.build.link_items, true)?;
		for item in &items {
			self.link_item(&mut state, item, target)?;
		}

		if target.kind == TargetKind::Executable {
			for dependency in state.dependencies.clone() {
				self.closure_libs(&mut state, &dependency, &mut Vec::new())?;
			}
		}

		let sources: Vec<String> = self
			.evaluate_list(&target.sources, false)?
			.iter()
			.map(|source| crate::paths::strip_root(source, &self.root()))
			.collect();
		let standard = self.standard(target, &state.features);
		Ok(Resolved {
			name: target.name.clone(),
			kind: target.kind,
			sources,
			include_dirs: dedupe(state.include_dirs),
			definitions: dedupe(state.definitions),
			options: state.options,
			link_options: dedupe(state.link_options),
			system_libs: dedupe(state.system_libs),
			dependencies: state.dependencies,
			standard,
			properties: target.properties.clone(),
		})
	}

	fn append_requirements(&self, state: &mut Accumulator, requirements: &crate::model::Requirements) -> Result<()> {
		state.include_dirs.extend(self.evaluate_includes(&requirements.include_dirs)?);
		state
			.definitions
			.extend(self.evaluate_list(&requirements.definitions, false)?);
		state.options.extend(self.evaluate_list(&requirements.options, false)?);
		state
			.link_options
			.extend(self.evaluate_list(&requirements.link_options, false)?);
		state.features.extend(self.evaluate_list(&requirements.features, false)?);
		Ok(())
	}

	fn link_item(&self, state: &mut Accumulator, item: &str, owner: &Target) -> Result<()> {
		if !self.project.has_target(item) {
			self.plain_item(state, item);
			return Ok(());
		}
		let canonical = self.project.canonical_name(item).to_string();
		self.collect_usage(state, &canonical)?;
		self.add_dependency(state, &canonical, owner)
	}

	fn plain_item(&self, state: &mut Accumulator, item: &str) {
		if let Some(name) = item.strip_prefix("-l") {
			state.system_libs.push(name.to_string());
		} else if item.starts_with('-') || item.contains('/') || item.ends_with(".a") || item.ends_with(".so") {
			state.link_options.push(item.to_string());
		} else {
			state.system_libs.push(item.to_string());
		}
	}

	fn collect_usage(&self, state: &mut Accumulator, name: &str) -> Result<()> {
		if state.visited_usage.iter().any(|visited| visited == name) {
			return Ok(());
		}
		state.visited_usage.push(name.to_string());

		let target = self.project.target(name).expect("link items name existing targets");
		self.append_requirements(state, &target.interface)?;

		let items = self.evaluate_list(&target.interface.link_items, true)?;
		for item in items {
			if self.project.has_target(&item) {
				let canonical = self.project.canonical_name(&item).to_string();
				self.collect_usage(state, &canonical)?;
			}
		}
		Ok(())
	}

	fn add_dependency(&self, state: &mut Accumulator, name: &str, owner: &Target) -> Result<()> {
		let target = self.project.target(name).expect("link items name existing targets");
		match target.kind {
			TargetKind::Static | TargetKind::Object if !target.imported && !is_empty_archive(target) => {
				if !state.dependencies.iter().any(|existing| existing == name) {
					state.dependencies.push(name.to_string());
				}
				Ok(())
			}
			TargetKind::Interface | TargetKind::Static | TargetKind::Object => {
				if let Some(location) = target.properties.get("IMPORTED_LOCATION") {
					state.link_options.push(location.clone());
				}
				let items = self.evaluate_list(&target.interface.link_items, true)?;
				for item in items {
					self.link_item(state, &item, owner)?;
				}
				Ok(())
			}
			TargetKind::Shared | TargetKind::Module => Err(CmakeError::unsupported(format!(
				"target `{}` links shared library `{name}`",
				owner.name
			))
			.with_help("forge's C cell builds static archives and executables only")),
			TargetKind::Executable => Err(CmakeError::evaluation(format!(
				"target `{}` links executable `{name}`",
				owner.name
			))),
		}
	}

	fn closure_libs(&self, state: &mut Accumulator, name: &str, visited: &mut Vec<String>) -> Result<()> {
		if visited.iter().any(|existing| existing == name) {
			return Ok(());
		}
		visited.push(name.to_string());
		let Some(target) = self.project.target(name) else {
			return Ok(());
		};

		let mut items = self.evaluate_list(&target.build.link_items, true)?;
		items.extend(self.evaluate_list(&target.interface.link_items, true)?);
		let (targets, plain): (Vec<String>, Vec<String>) = items.into_iter().partition(|item| self.project.has_target(item));
		for item in &plain {
			self.plain_item(state, item);
		}
		for item in &targets {
			let canonical = self.project.canonical_name(item).to_string();
			self.closure_libs(state, &canonical, visited)?;
		}
		Ok(())
	}

	fn standard(&self, target: &Target, features: &[String]) -> Option<String> {
		let (property, extensions_property, prefix, feature_prefix) = match self.language {
			Language::Cxx => ("CXX_STANDARD", "CXX_EXTENSIONS", "c++", "cxx_std_"),
			Language::C => ("C_STANDARD", "C_EXTENSIONS", "c", "c_std_"),
		};

		let mut level: Option<u32> = target.properties.get(property).and_then(|value| value.parse().ok());
		let required = features
			.iter()
			.chain(target.build.features.iter())
			.filter_map(|feature| feature.strip_prefix(feature_prefix))
			.filter_map(|number| number.parse::<u32>().ok())
			.max();
		if let Some(required) = required {
			level = Some(level.map_or(required, |current| current.max(required)));
		}

		let level = level?;
		let extensions = target
			.properties
			.get(extensions_property)
			.is_none_or(|value| crate::condition::is_true_constant(value));
		Some(match extensions {
			true => format!("gnu{}{level}", if prefix == "c++" { "++" } else { "" }),
			false => format!("{prefix}{level}"),
		})
	}
}

fn dedupe<T: PartialEq>(items: Vec<T>) -> Vec<T> {
	let mut unique: Vec<T> = Vec::new();
	for item in items {
		if !unique.contains(&item) {
			unique.push(item);
		}
	}
	unique
}
