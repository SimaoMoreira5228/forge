use crate::error::{CmakeError, Result, Span};
use crate::expand::{join_list, split_list};
use crate::model::{IncludeDir, Target, TargetKind};

use super::Interpreter;

const INHERITED_VARIABLES: &[(&str, &str)] = &[
	("CMAKE_CXX_STANDARD", "CXX_STANDARD"),
	("CMAKE_C_STANDARD", "C_STANDARD"),
	("CMAKE_CXX_STANDARD_REQUIRED", "CXX_STANDARD_REQUIRED"),
	("CMAKE_C_STANDARD_REQUIRED", "C_STANDARD_REQUIRED"),
	("CMAKE_CXX_EXTENSIONS", "CXX_EXTENSIONS"),
	("CMAKE_C_EXTENSIONS", "C_EXTENSIONS"),
	("CMAKE_POSITION_INDEPENDENT_CODE", "POSITION_INDEPENDENT_CODE"),
];

impl Interpreter<'_> {
	pub(crate) fn create_target(&mut self, name: &str, kind: TargetKind, span: &Span, exclude: bool) -> Result<()> {
		if self.project.has_target(name) {
			return Err(CmakeError::evaluation(format!("target `{name}` already exists")));
		}

		let directory = self.directory().clone();
		let mut target = Target::new(name, kind, directory.source.clone());
		target.defined_at = Some(span.clone());
		target.build.include_dirs = directory.state.include_dirs.clone();
		target.build.definitions = directory.state.definitions.clone();
		target.build.options = directory.state.options.clone();
		target.build.link_options = directory.state.link_options.clone();
		target.build.link_items = directory.state.link_items.clone();

		for (variable, property) in INHERITED_VARIABLES {
			if let Some(value) = self.vars.get(variable) {
				target.properties.insert((*property).to_string(), value.to_string());
			}
		}
		if exclude || directory.state.exclude_from_all {
			target.properties.insert("EXCLUDE_FROM_ALL".to_string(), "1".to_string());
		}

		self.project.add_target(target);
		Ok(())
	}

	pub(crate) fn require_target(&mut self, name: &str) -> Result<&mut Target> {
		if !self.project.has_target(name) {
			return Err(CmakeError::evaluation(format!("target `{name}` does not exist"))
				.with_help("create it with add_library or add_executable before configuring it"));
		}
		Ok(self.project.target_mut(name).expect("existence was just checked"))
	}

	pub(crate) fn add_target_sources(&mut self, name: &str, sources: &[String]) -> Result<()> {
		let resolved: Vec<String> = sources
			.iter()
			.map(|source| match source.starts_with("$<") {
				true => source.clone(),
				false => self.resolve_source_path(source),
			})
			.collect();
		let target = self.require_target(name)?;
		target.sources.extend(resolved);
		Ok(())
	}

	pub(crate) fn normalized_include(&self, path: &str) -> String {
		if path.starts_with("$<") {
			return path.to_string();
		}
		self.resolve_source_path(path)
	}

	pub(crate) fn set_target_property(&mut self, name: &str, property: &str, values: &[String], append: bool) -> Result<()> {
		let items: Vec<String> = values.iter().flat_map(|value| split_list(value)).collect();
		let includes: Vec<IncludeDir> = items
			.iter()
			.map(|path| IncludeDir {
				path: self.normalized_include(path),
				system: false,
			})
			.collect();
		let target = self.require_target(name)?;

		match property {
			"INTERFACE_INCLUDE_DIRECTORIES" => replace_or_extend(&mut target.interface.include_dirs, includes, append),
			"INCLUDE_DIRECTORIES" => replace_or_extend(&mut target.build.include_dirs, includes, append),
			"INTERFACE_COMPILE_DEFINITIONS" => replace_or_extend(&mut target.interface.definitions, items, append),
			"COMPILE_DEFINITIONS" => replace_or_extend(&mut target.build.definitions, items, append),
			"INTERFACE_COMPILE_OPTIONS" => replace_or_extend(&mut target.interface.options, items, append),
			"COMPILE_OPTIONS" => replace_or_extend(&mut target.build.options, items, append),
			"INTERFACE_LINK_OPTIONS" => replace_or_extend(&mut target.interface.link_options, items, append),
			"LINK_OPTIONS" => replace_or_extend(&mut target.build.link_options, items, append),
			"INTERFACE_LINK_LIBRARIES" => replace_or_extend(&mut target.interface.link_items, items, append),
			"LINK_LIBRARIES" => replace_or_extend(&mut target.build.link_items, items, append),
			"INTERFACE_COMPILE_FEATURES" => replace_or_extend(&mut target.interface.features, items, append),
			"COMPILE_FEATURES" => replace_or_extend(&mut target.build.features, items, append),
			_ => {
				let joined = join_list(&items);
				let entry = target.properties.entry(property.to_string()).or_default();
				if append && !entry.is_empty() {
					entry.push(';');
				}
				if !append {
					entry.clear();
				}
				entry.push_str(&joined);
			}
		}
		Ok(())
	}

	pub(crate) fn target_property(&self, name: &str, property: &str) -> Option<String> {
		if property == "ALIASED_TARGET" {
			let canonical = self.project.canonical_name(name);
			return (canonical != name).then(|| canonical.to_string());
		}
		let target = self.project.target(name)?;
		let includes = |dirs: &[IncludeDir]| join_list(&dirs.iter().map(|dir| dir.path.clone()).collect::<Vec<_>>());
		match property {
			"TYPE" => Some(target.kind.name().to_string()),
			"NAME" => Some(target.name.clone()),
			"SOURCE_DIR" => Some(target.directory.clone()),
			"IMPORTED" => Some(if target.imported { "TRUE" } else { "FALSE" }.to_string()),
			"SOURCES" => Some(join_list(&target.sources)),
			"INTERFACE_INCLUDE_DIRECTORIES" => Some(includes(&target.interface.include_dirs)),
			"INCLUDE_DIRECTORIES" => Some(includes(&target.build.include_dirs)),
			"INTERFACE_COMPILE_DEFINITIONS" => Some(join_list(&target.interface.definitions)),
			"COMPILE_DEFINITIONS" => Some(join_list(&target.build.definitions)),
			"INTERFACE_COMPILE_OPTIONS" => Some(join_list(&target.interface.options)),
			"COMPILE_OPTIONS" => Some(join_list(&target.build.options)),
			"INTERFACE_LINK_LIBRARIES" => Some(join_list(&target.interface.link_items)),
			"LINK_LIBRARIES" => Some(join_list(&target.build.link_items)),
			other => target.properties.get(other).cloned(),
		}
	}

	pub(crate) fn set_source_property(&mut self, source: &str, property: &str, values: &[String]) -> Result<()> {
		let path = self.resolve_source_path(source);
		let entry = self.project.source_properties.entry(path).or_default();
		let items: Vec<String> = values.iter().flat_map(|value| split_list(value)).collect();
		match property {
			"COMPILE_DEFINITIONS" => entry.definitions.extend(items),
			"COMPILE_OPTIONS" => entry.options.extend(items),
			"COMPILE_FLAGS" => entry
				.options
				.extend(items.iter().flat_map(|item| item.split_whitespace().map(str::to_string))),
			"GENERATED" => entry.generated = items.first().is_some_and(|value| crate::condition::is_true_constant(value)),
			"LANGUAGE" | "SKIP_PRECOMPILE_HEADERS" | "SKIP_UNITY_BUILD_INCLUSION" | "HEADER_FILE_ONLY" => {}
			other => {
				return Err(CmakeError::unsupported(format!(
					"source file property `{other}` is not supported"
				)));
			}
		}
		Ok(())
	}

	pub(crate) fn global_property(&self, name: &str) -> Option<String> {
		if name == "GENERATOR_IS_MULTI_CONFIG" {
			return Some("FALSE".to_string());
		}
		self.global_properties.get(name).cloned()
	}
}

fn replace_or_extend<T>(field: &mut Vec<T>, values: Vec<T>, append: bool) {
	if !append {
		field.clear();
	}
	field.extend(values);
}

pub(crate) fn push_scoped<T: Clone>(build: &mut Vec<T>, interface: &mut Vec<T>, scope: &str, values: Vec<T>) -> Result<()> {
	match scope {
		"PRIVATE" => build.extend(values),
		"PUBLIC" => {
			build.extend(values.clone());
			interface.extend(values);
		}
		"INTERFACE" => interface.extend(values),
		other => {
			return Err(CmakeError::evaluation(format!(
				"expected PRIVATE, PUBLIC or INTERFACE, found `{other}`"
			)));
		}
	}
	Ok(())
}
