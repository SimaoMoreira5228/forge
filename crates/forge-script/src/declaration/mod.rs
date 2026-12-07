mod fields;

pub use fields::FieldsBuilder;

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceExpr {
	File(PathBuf),
	Glob(String),
}

impl SourceExpr {
	pub fn pattern(&self) -> std::borrow::Cow<'_, str> {
		match self {
			SourceExpr::File(p) => p.to_string_lossy(),
			SourceExpr::Glob(p) => std::borrow::Cow::Borrowed(p),
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
	Text(String),
	Glob(String),
	GlobFiles(String),
}

impl Value {
	pub fn into_string(self) -> String {
		match self {
			Value::Text(s) | Value::Glob(s) | Value::GlobFiles(s) => s,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
	Library,
	Binary,
	Test,
	Rule,
}

impl TargetKind {
	pub fn table_name(self) -> &'static str {
		match self {
			TargetKind::Library => "library",
			TargetKind::Binary => "binary",
			TargetKind::Test => "test",
			TargetKind::Rule => "rule",
		}
	}

	fn allowed_keys(self) -> &'static [&'static str] {
		match self {
			TargetKind::Library | TargetKind::Binary => &[
				"visibility",
				"compatible_with",
				"srcs",
				"hdrs",
				"deps",
				"includes",
				"defines",
				"flags",
				"source_flags",
				"compiler",
				"standard",
				"system_libs",
				"linker",
				"link_flags",
				"env",
				"metadata",
				"worker",
			],
			TargetKind::Test => &[
				"visibility",
				"compatible_with",
				"srcs",
				"hdrs",
				"deps",
				"includes",
				"defines",
				"flags",
				"source_flags",
				"standard",
				"system_libs",
				"args",
				"data",
				"timeout_secs",
				"compiler",
				"linker",
				"link_flags",
				"env",
				"metadata",
				"worker",
			],
			TargetKind::Rule => &[
				"visibility",
				"compatible_with",
				"command",
				"compiler",
				"args",
				"artifacts",
				"writes",
				"test",
				"inputs",
				"outputs",
				"output_dir",
				"deps",
				"env",
				"metadata",
				"worker",
			],
		}
	}
}

#[derive(Debug, Clone)]
pub struct PlatformOverride {
	pub key: String,
	pub platform_name: Option<String>,
	pub predicates: Vec<String>,
	pub overlay: TargetDecl,
}

impl PlatformOverride {
	pub fn link_flags_overlay_len(&self) -> usize {
		self.overlay.link_flags.len()
	}
}

#[derive(Debug, Clone)]
pub struct TargetDecl {
	pub kind: TargetKind,
	pub name: String,
	pub overrides: Vec<PlatformOverride>,
	pub visibility: forge_core::Visibility,
	pub compatible_with: Vec<String>,
	pub sources: Vec<SourceExpr>,
	pub headers: Vec<SourceExpr>,
	pub deps: Vec<forge_core::DependencyDecl>,
	pub includes: Vec<String>,
	pub defines: Vec<String>,
	pub flags: Vec<String>,
	pub source_flags: std::collections::BTreeMap<String, Vec<String>>,
	pub writes: std::collections::BTreeMap<String, String>,
	pub run_as_test: bool,
	pub compiler: Option<String>,
	pub standard: Option<String>,
	pub system_libs: Vec<String>,
	pub linker: Option<String>,
	pub link_flags: Vec<String>,
	pub command: Option<String>,
	pub args: Vec<String>,
	pub artifacts: Vec<String>,
	pub inputs: Vec<SourceExpr>,
	pub resolved_inputs: Vec<PathBuf>,
	pub outputs: Vec<(PathBuf, bool)>,
	pub output_dir: Option<String>,
	pub env: std::collections::BTreeMap<String, String>,
	pub metadata: toml::Table,
	pub timeout_secs: u64,
	pub data: Vec<PathBuf>,
	pub worker: Option<String>,
	pub fields_set: std::collections::BTreeSet<String>,
}

impl TargetDecl {
	fn apply_overlay(&mut self, overlay: &TargetDecl) {
		let set = |field: &str| overlay.fields_set.contains(field);
		if set("visibility") {
			self.visibility = overlay.visibility.clone();
		}
		if set("compatible_with") {
			self.compatible_with = overlay.compatible_with.clone();
		}
		if set("srcs") {
			self.sources = overlay.sources.clone();
		}
		if set("hdrs") {
			self.headers = overlay.headers.clone();
		}
		if set("deps") {
			self.deps = overlay.deps.clone();
		}
		if set("includes") {
			self.includes = overlay.includes.clone();
		}
		if set("defines") {
			self.defines = overlay.defines.clone();
		}
		if set("test") {
			self.run_as_test = overlay.run_as_test;
		}
		if set("writes") {
			self.writes = overlay.writes.clone();
		}
		if set("source_flags") {
			self.source_flags = overlay.source_flags.clone();
		}
		if set("flags") {
			self.flags = overlay.flags.clone();
		}
		if set("compiler") {
			self.compiler = overlay.compiler.clone();
		}
		if set("standard") {
			self.standard = overlay.standard.clone();
		}
		if set("system_libs") {
			self.system_libs = overlay.system_libs.clone();
		}
		if set("linker") {
			self.linker = overlay.linker.clone();
		}
		if set("link_flags") {
			self.link_flags = overlay.link_flags.clone();
		}
		if set("command") {
			self.command = overlay.command.clone();
		}
		if set("worker") {
			self.worker = overlay.worker.clone();
		}
		if set("args") {
			self.args = overlay.args.clone();
		}
		if set("artifacts") {
			self.artifacts = overlay.artifacts.clone();
		}
		if set("inputs") {
			self.inputs = overlay.inputs.clone();
		}
		if set("outputs") {
			self.outputs = overlay.outputs.clone();
		}
		if set("output_dir") {
			self.output_dir = overlay.output_dir.clone();
		}
		if set("timeout_secs") {
			self.timeout_secs = overlay.timeout_secs;
		}
		if set("data") {
			self.data = overlay.data.clone();
		}
		if set("metadata") {
			self.metadata = overlay.metadata.clone();
		}
		if set("env") {
			for (k, v) in &overlay.env {
				self.env.insert(k.clone(), v.clone());
			}
		}
	}

	pub fn apply_platform_overrides(
		&mut self,
		active: &forge_core::Platform,
		declared: &std::collections::BTreeMap<String, forge_core::Platform>,
	) {
		let matching: Vec<TargetDecl> = self
			.overrides
			.iter()
			.filter(|candidate| match &candidate.platform_name {
				Some(name) => declared.get(name).is_some_and(|declared| declared.covers(active)),
				None => candidate.predicates.iter().all(|p| active.matches(p)),
			})
			.map(|candidate| candidate.overlay.clone())
			.collect();
		for overlay in matching {
			self.apply_overlay(&overlay);
		}
	}

	pub fn new(kind: TargetKind, name: impl Into<String>) -> Self {
		Self {
			overrides: Vec::new(),
			kind,
			name: name.into(),
			visibility: forge_core::Visibility::Package,
			compatible_with: vec![],
			sources: vec![],
			headers: vec![],
			deps: vec![],
			includes: vec![],
			defines: vec![],
			flags: vec![],
			source_flags: Default::default(),
			writes: Default::default(),
			run_as_test: false,
			compiler: None,
			standard: None,
			system_libs: vec![],
			linker: None,
			link_flags: vec![],
			command: None,
			args: vec![],
			inputs: vec![],
			resolved_inputs: vec![],
			outputs: vec![],
			output_dir: None,
			env: std::collections::BTreeMap::new(),
			metadata: toml::Table::new(),
			timeout_secs: 60,
			data: vec![],
			artifacts: vec![],
			worker: None,
			fields_set: Default::default(),
		}
	}
}
