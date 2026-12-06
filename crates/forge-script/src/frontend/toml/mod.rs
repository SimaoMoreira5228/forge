mod format;
mod parser;
#[cfg(test)]
mod tests;

pub use format::canonical;
pub use parser::{interpolate, parse_forge_toml};

use forge_diagnostics::ForgeDiagnostic;

use super::{Formatter, Frontend, FrontendContext, FrontendOutput, PackageOutput};
use crate::discovery::PackageSource;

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
		let targets = parse_forge_toml(text)?;
		let output = FrontendOutput {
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
		Some(canonical)
	}
}
