mod declarations;
mod format;
mod runtime;
#[cfg(test)]
mod tests;

use forge_diagnostics::ForgeDiagnostic;
pub use runtime::{run_forge_rhai, run_forge_rhai_configured, run_forge_rhai_resolve, run_forge_rhai_resolving};

use super::{Formatter, Frontend, FrontendContext, PackageOutput};
use crate::discovery::PackageSource;

pub struct RhaiFrontend;

fn prepend_build_defs(build_defs: &[String], text: &str) -> String {
	if build_defs.is_empty() {
		return text.to_string();
	}

	let mut script = String::new();
	for definition in build_defs {
		script.push_str(definition);
		script.push('\n');
	}
	script.push_str(text);
	script
}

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
		let package_dir = source.root.join(&source.package);
		let script = prepend_build_defs(context.build_defs, text);
		let output = run_forge_rhai_resolving(
			&script,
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
		Some(format::canonical)
	}
}
