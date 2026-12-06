use forge_diagnostics::ForgeDiagnostic;

use super::{Formatter, Frontend, FrontendContext, PackageOutput};
use crate::discover::PackageSource;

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
		let output = crate::rhai_rt::run_forge_rhai_resolving(
			text,
			&package_dir,
			context.platform,
			&toml::Table::new(),
			context.resolution,
		)?;
		Ok(vec![PackageOutput {
			package: source.package.clone(),
			output,
		}])
	}

	fn formatter(&self) -> Option<Formatter> {
		Some(crate::rhai_fmt::canonical)
	}
}
