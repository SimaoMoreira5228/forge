use std::path::Path;

use forge_cmake::Environment;
use forge_diagnostics::{ForgeDiagnostic, codes};

use super::diagnostics;

pub fn run(directory: &Path, arguments: &[String]) -> Result<(), ForgeDiagnostic> {
	let mut environment = Environment::new(directory);
	environment.script_mode = true;

	let mut script = None;
	let mut words = arguments.iter();
	while let Some(word) = words.next() {
		if let Some(definition) = word.strip_prefix("-D") {
			let (name, value) = definition.split_once('=').unwrap_or((definition, ""));
			environment.cache.insert(name.to_string(), value.to_string());
			continue;
		}
		if word == "-P" {
			script = words.next().cloned();
			continue;
		}
		return Err(ForgeDiagnostic::error(
			codes::script::CMAKE_UNSUPPORTED,
			format!("cmake-script does not support the argument `{word}`"),
		)
		.with_help("pass -D<name>=<value> definitions followed by -P <script>"));
	}

	let script =
		script.ok_or_else(|| ForgeDiagnostic::error(codes::script::CMAKE_ERROR, "cmake-script needs -P <script>"))?;
	forge_cmake::run_script(&environment, &script).map_err(diagnostics::to_diagnostic)
}
