pub mod cmake;
pub mod rhai;
pub mod toml;

use std::path::Path;

pub use cmake::CmakeFrontend;
use forge_diagnostics::ForgeDiagnostic;
pub use rhai::RhaiFrontend;
pub use toml::TomlFrontend;

use crate::discovery::PackageSource;
use crate::host::ResolutionContext;

pub type Formatter = fn(&str) -> Result<String, ForgeDiagnostic>;

#[derive(Debug, Clone)]
pub struct FrontendOutput {
	pub targets: Vec<crate::declaration::TargetDecl>,
	pub dependencies: Vec<forge_core::DependencyRequest>,
	pub requirements: Vec<forge_core::DependencyRequirement>,
	pub candidates: Vec<forge_core::PackageCandidate>,
	pub imported_lock: Option<String>,
}

pub struct FrontendContext<'a> {
	pub workspace: &'a Path,
	pub platform: &'a forge_core::Platform,
	pub resolution: &'a ResolutionContext,
	pub configs: &'a std::collections::BTreeMap<String, ::toml::Table>,
	pub build_defs: &'a [String],
	pub subrepo_roots: &'a std::collections::BTreeMap<String, std::path::PathBuf>,
	pub archives: Option<std::sync::Arc<dyn crate::host::ArchiveFetcher>>,
}

#[derive(Debug, Clone)]
pub struct PackageOutput {
	pub package: String,
	pub output: FrontendOutput,
}

pub trait Frontend: Sync {
	fn name(&self) -> &'static str;

	fn file_name(&self) -> &'static str;

	fn load(
		&self,
		context: &FrontendContext,
		source: &PackageSource,
		text: &str,
	) -> Result<Vec<PackageOutput>, ForgeDiagnostic>;

	fn formatter(&self) -> Option<Formatter> {
		None
	}
}

static FRONTENDS: [&dyn Frontend; 3] = [&TomlFrontend, &RhaiFrontend, &CmakeFrontend];

pub fn all() -> &'static [&'static dyn Frontend] {
	&FRONTENDS
}

pub fn named(name: &str) -> Option<&'static dyn Frontend> {
	FRONTENDS.iter().copied().find(|frontend| frontend.name() == name)
}

pub fn owning(file_name: &str) -> Option<&'static dyn Frontend> {
	FRONTENDS.iter().copied().find(|frontend| frontend.file_name() == file_name)
}

pub fn default_names() -> Vec<String> {
	vec!["toml".to_string(), "rhai".to_string()]
}

pub fn supported_names() -> String {
	FRONTENDS
		.iter()
		.map(|frontend| frontend.name())
		.collect::<Vec<_>>()
		.join(", ")
}
