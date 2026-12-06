mod declarations;
mod format;
mod runtime;
#[cfg(test)]
mod tests;

pub use runtime::{run_forge_rhai, run_forge_rhai_configured, run_forge_rhai_resolve, run_forge_rhai_resolving};

use forge_diagnostics::ForgeDiagnostic;

use super::{Formatter, Frontend, FrontendContext, PackageOutput};
use crate::discovery::PackageSource;

pub struct RhaiFrontend;

impl Frontend for RhaiFrontend {
	fn name(&self) -> &'static str {
		"rhai"
	}

	fn file_name(&self) -> &'static str {
		"FORGE.rhai"
	}

	fn load(
		&self,
		context: &FrontendContext,
		source: &PackageSource,
		text: &str,
	) -> Result<Vec<PackageOutput>, ForgeDiagnostic> {
		let package_dir = context.workspace.join(&source.package);
		let output =
			run_forge_rhai_resolving(text, &package_dir, context.platform, &toml::Table::new(), context.resolution)?;
		Ok(vec![PackageOutput {
			package: source.package.clone(),
			output,
		}])
	}

	fn formatter(&self) -> Option<Formatter> {
		Some(format::canonical)
	}
}
