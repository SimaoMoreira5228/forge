use crate::error::{CmakeError, Result};
use crate::paths;

use super::Interpreter;

const INSTALL_DIRECTORIES: &[(&str, &str)] = &[
	("BINDIR", "bin"),
	("SBINDIR", "sbin"),
	("LIBEXECDIR", "libexec"),
	("SYSCONFDIR", "etc"),
	("LIBDIR", "lib"),
	("INCLUDEDIR", "include"),
	("DATAROOTDIR", "share"),
	("DATADIR", "share"),
	("MANDIR", "share/man"),
	("DOCDIR", "share/doc"),
];

impl Interpreter<'_> {
	pub(crate) fn find_module(&self, name: &str) -> Option<String> {
		let search = self.vars.get("CMAKE_MODULE_PATH").unwrap_or_default().to_string();
		crate::expand::split_list(&search).into_iter().find_map(|directory| {
			let candidate = paths::join(&directory, &format!("{name}.cmake"));
			self.workspace_path(&candidate).is_file().then_some(candidate)
		})
	}

	pub(crate) fn builtin_module(&mut self, name: &str) -> Result<bool> {
		match name {
			"GNUInstallDirs" => {
				for (suffix, value) in INSTALL_DIRECTORIES {
					self.vars.set(&format!("CMAKE_INSTALL_{suffix}"), *value);
				}
				Ok(true)
			}
			"CTest" => {
				self.vars.cache_set("BUILD_TESTING", "ON");
				Ok(true)
			}
			"CPack" | "FetchContent" | "CMakeDependentOption" | "CMakePackageConfigHelpers" | "FeatureSummary" => Ok(true),
			"CheckCCompilerFlag"
			| "CheckCXXCompilerFlag"
			| "CheckCSourceCompiles"
			| "CheckCXXSourceCompiles"
			| "CheckIncludeFile"
			| "CheckSymbolExists"
			| "CheckFunctionExists"
			| "CheckTypeSize" => Err(CmakeError::unsupported(format!("CMake module `{name}` is not supported"))
				.with_help("feature probes would run a compiler during evaluation, which a hermetic build forbids")),
			_ => Ok(false),
		}
	}
}
