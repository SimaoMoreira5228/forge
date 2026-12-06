use forge_diagnostics::ForgeDiagnostic;

use super::{Formatter, Frontend, FrontendContext, PackageOutput};
use crate::discover::PackageSource;
use crate::rhai_rt::ScriptOutput;

pub struct TomlFrontend;

impl Frontend for TomlFrontend {
	fn name(&self) -> &'static str {
		"toml"
	}

	fn file_name(&self) -> &'static str {
		"FORGE.toml"
	}

	fn load(
		&self,
		_context: &FrontendContext,
		source: &PackageSource,
		text: &str,
	) -> Result<Vec<PackageOutput>, ForgeDiagnostic> {
		let targets = crate::parser::parse_forge_toml(text)?;
		let output = ScriptOutput {
			targets,
			dependencies: Vec::new(),
			requirements: Vec::new(),
			candidates: Vec::new(),
			imported_lock: None,
		};
		Ok(vec![PackageOutput {
			package: source.package.clone(),
			output,
		}])
	}

	fn formatter(&self) -> Option<Formatter> {
		Some(crate::fmt::canonical)
	}
}
