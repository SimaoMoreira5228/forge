mod forge_rhai;
mod forge_toml;

use std::path::Path;

use forge_diagnostics::ForgeDiagnostic;

use crate::discover::PackageSource;
use crate::rhai_rt::{ResolutionContext, ScriptOutput};

pub use forge_rhai::RhaiFrontend;
pub use forge_toml::TomlFrontend;

pub type Formatter = fn(&str) -> Result<String, ForgeDiagnostic>;

pub struct FrontendContext<'a> {
	pub workspace: &'a Path,
	pub platform: &'a forge_core::Platform,
	pub resolution: &'a ResolutionContext,
}

#[derive(Debug, Clone)]
pub struct PackageOutput {
	pub package: String,
	pub output: ScriptOutput,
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

static FRONTENDS: [&dyn Frontend; 2] = [&TomlFrontend, &RhaiFrontend];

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
