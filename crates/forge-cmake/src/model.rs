use std::collections::{BTreeMap, HashMap};

use crate::error::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
	Executable,
	Static,
	Shared,
	Module,
	Object,
	Interface,
}

impl TargetKind {
	pub fn name(self) -> &'static str {
		match self {
			TargetKind::Executable => "EXECUTABLE",
			TargetKind::Static => "STATIC_LIBRARY",
			TargetKind::Shared => "SHARED_LIBRARY",
			TargetKind::Module => "MODULE_LIBRARY",
			TargetKind::Object => "OBJECT_LIBRARY",
			TargetKind::Interface => "INTERFACE_LIBRARY",
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeDir {
	pub path: String,
	pub system: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Requirements {
	pub include_dirs: Vec<IncludeDir>,
	pub definitions: Vec<String>,
	pub options: Vec<String>,
	pub link_options: Vec<String>,
	pub features: Vec<String>,
	pub link_items: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SourceProperties {
	pub definitions: Vec<String>,
	pub options: Vec<String>,
	pub generated: bool,
}

#[derive(Debug, Clone)]
pub struct Target {
	pub name: String,
	pub kind: TargetKind,
	pub imported: bool,
	pub directory: String,
	pub defined_at: Option<Span>,
	pub sources: Vec<String>,
	pub build: Requirements,
	pub interface: Requirements,
	pub properties: BTreeMap<String, String>,
	pub order_dependencies: Vec<String>,
}

impl Target {
	pub fn new(name: impl Into<String>, kind: TargetKind, directory: impl Into<String>) -> Self {
		Self {
			name: name.into(),
			kind,
			imported: false,
			directory: directory.into(),
			defined_at: None,
			sources: Vec::new(),
			build: Requirements::default(),
			interface: Requirements::default(),
			properties: BTreeMap::new(),
			order_dependencies: Vec::new(),
		}
	}
}

#[derive(Debug, Clone)]
pub struct TestSpec {
	pub name: String,
	pub command: Vec<String>,
	pub working_directory: Option<String>,
	pub defined_at: Span,
}

#[derive(Debug, Clone)]
pub struct CustomCommand {
	pub outputs: Vec<String>,
	pub command: Vec<String>,
	pub depends: Vec<String>,
	pub defined_at: Span,
}

#[derive(Debug, Clone)]
pub struct GeneratedFile {
	pub output: String,
	pub content: String,
	pub defined_at: Span,
}

#[derive(Debug, Clone)]
pub struct IgnoredCommand {
	pub name: String,
	pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageLevel {
	Status,
	Warning,
}

#[derive(Debug, Clone)]
pub struct Message {
	pub level: MessageLevel,
	pub text: String,
	pub span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct Project {
	pub custom_commands: Vec<CustomCommand>,
	pub generated_files: Vec<GeneratedFile>,
	targets: Vec<Target>,
	index: HashMap<String, usize>,
	aliases: HashMap<String, String>,
	pub source_properties: HashMap<String, SourceProperties>,
	pub tests: Vec<TestSpec>,
	pub ignored: Vec<IgnoredCommand>,
	pub messages: Vec<Message>,
}

impl Project {
	pub fn targets(&self) -> &[Target] {
		&self.targets
	}

	pub fn canonical_name<'a>(&'a self, name: &'a str) -> &'a str {
		self.aliases.get(name).map(String::as_str).unwrap_or(name)
	}

	pub fn target(&self, name: &str) -> Option<&Target> {
		let canonical = self.canonical_name(name);
		self.index.get(canonical).map(|position| &self.targets[*position])
	}

	pub fn target_mut(&mut self, name: &str) -> Option<&mut Target> {
		let canonical = self.aliases.get(name).cloned().unwrap_or_else(|| name.to_string());
		let position = *self.index.get(&canonical)?;
		Some(&mut self.targets[position])
	}

	pub fn targets_in_directory_mut<'a>(&'a mut self, directory: &'a str) -> impl Iterator<Item = &'a mut Target> {
		self.targets.iter_mut().filter(move |target| target.directory == directory)
	}

	pub fn has_target(&self, name: &str) -> bool {
		self.target(name).is_some()
	}

	pub fn property(&self, name: &str, property: &str) -> Option<String> {
		let target = self.target(name)?;
		let imported = if target.imported { "TRUE" } else { "FALSE" };

		Some(match property {
			"TYPE" => target.kind.name().to_string(),
			"NAME" => target.name.clone(),
			"SOURCE_DIR" => target.directory.clone(),
			"IMPORTED" => imported.to_string(),
			"SOURCES" => join_semicolon(&target.sources),
			"INTERFACE_INCLUDE_DIRECTORIES" => include_directories(&target.interface.include_dirs),
			"INCLUDE_DIRECTORIES" => include_directories(&target.build.include_dirs),
			"INTERFACE_COMPILE_DEFINITIONS" => join_semicolon(&target.interface.definitions),
			"COMPILE_DEFINITIONS" => join_semicolon(&target.build.definitions),
			"INTERFACE_COMPILE_OPTIONS" => join_semicolon(&target.interface.options),
			"COMPILE_OPTIONS" => join_semicolon(&target.build.options),
			"INTERFACE_LINK_OPTIONS" => join_semicolon(&target.interface.link_options),
			"LINK_OPTIONS" => join_semicolon(&target.build.link_options),
			"INTERFACE_LINK_LIBRARIES" => join_semicolon(&target.interface.link_items),
			"LINK_LIBRARIES" => join_semicolon(&target.build.link_items),
			other => return target.properties.get(other).cloned(),
		})
	}

	pub fn add_target(&mut self, target: Target) {
		self.index.insert(target.name.clone(), self.targets.len());
		self.targets.push(target);
	}

	pub fn add_alias(&mut self, alias: &str, target: &str) {
		let canonical = self.canonical_name(target).to_string();
		self.aliases.insert(alias.to_string(), canonical);
	}
}

fn join_semicolon(items: &[String]) -> String {
	items.join(";")
}

fn include_directories(directories: &[IncludeDir]) -> String {
	let paths: Vec<&str> = directories.iter().map(|directory| directory.path.as_str()).collect();
	paths.join(";")
}
