mod archives;
mod config;
mod data;
mod diagnostics;
mod lower;
mod probe;
mod script;

use forge_diagnostics::ForgeDiagnostic;

use super::{Frontend, FrontendContext, FrontendOutput, PackageOutput};
use crate::discovery::PackageSource;

pub struct CmakeFrontend;

pub use script::run as run_script;

impl Frontend for CmakeFrontend {
	fn name(&self) -> &'static str {
		"cmake"
	}

	fn file_name(&self) -> &'static str {
		"CMakeLists.txt"
	}

	fn load(
		&self,
		context: &FrontendContext,
		source: &PackageSource,
		_text: &str,
	) -> Result<Vec<PackageOutput>, ForgeDiagnostic> {
		let mut environment = config::environment(context.workspace, &source.package, context.configs.get("cmake"))?;
		for (name, root) in context.subrepo_roots {
			environment
				.fetch
				.entry(name.to_ascii_lowercase())
				.or_insert_with(|| root.to_string_lossy().into_owned());
		}
		environment.downloader = context.archives.clone().map(archives::downloader);
		let project = forge_cmake::evaluate(&environment).map_err(diagnostics::to_diagnostic)?;
		let resolved = forge_cmake::resolve_all(&project, &environment).map_err(diagnostics::to_diagnostic)?;
		let test_data = config::test_data(context.configs.get("cmake"))?;
		let custom = forge_cmake::resolve_custom(&project, &environment).map_err(diagnostics::to_diagnostic)?;
		let targets = lower::lower(
			&project,
			&resolved,
			context.workspace,
			&source.package,
			&test_data,
			&custom,
			&environment,
		)?;

		Ok(vec![PackageOutput {
			package: source.package.clone(),
			output: FrontendOutput {
				targets,
				dependencies: Vec::new(),
				requirements: Vec::new(),
				candidates: Vec::new(),
				imported_lock: None,
			},
		}])
	}
}
