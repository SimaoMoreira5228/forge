use crate::condition::ConditionHost;

use super::Interpreter;

impl ConditionHost for Interpreter<'_> {
	fn variable(&self, name: &str) -> Option<String> {
		if name.starts_with("ENV:") {
			return None;
		}
		if let Some(cache_name) = name.strip_prefix("CACHE:") {
			return self.vars.cache_get(cache_name).map(str::to_string);
		}
		self.vars.get(name).map(str::to_string)
	}

	fn is_target(&self, name: &str) -> bool {
		self.project.has_target(name)
	}

	fn is_command(&self, name: &str) -> bool {
		self.command_exists(name)
	}

	fn path_exists(&self, path: &str) -> bool {
		self.workspace_path(&self.resolve_source_path(path)).exists()
	}

	fn is_directory(&self, path: &str) -> bool {
		self.workspace_path(&self.resolve_source_path(path)).is_dir()
	}

	fn record_match(&mut self, groups: &[String]) {
		for (index, group) in groups.iter().enumerate() {
			self.vars.set(&format!("CMAKE_MATCH_{index}"), group.clone());
		}
		self.vars
			.set("CMAKE_MATCH_COUNT", (groups.len().saturating_sub(1)).to_string());
	}
}

impl Interpreter<'_> {
	pub(super) fn define_platform_variables(&mut self) {
		let env = self.env;
		let system = env.system_name.as_str();

		self.vars.set("CMAKE_SYSTEM_NAME", system);
		self.vars.set("CMAKE_HOST_SYSTEM_NAME", system);
		self.vars.set("CMAKE_SYSTEM_PROCESSOR", env.system_processor.clone());
		self.vars.set("CMAKE_HOST_SYSTEM_PROCESSOR", env.system_processor.clone());
		self.vars.set("CMAKE_SIZEOF_VOID_P", "8");
		self.vars.set("CMAKE_COMMAND", crate::custom::CMAKE_COMMAND);
		self.vars.set("CMAKE_AR", "ar");
		self.vars.set("CMAKE_RANLIB", "ranlib");

		let unix = matches!(system, "Linux" | "Darwin" | "FreeBSD" | "OpenBSD" | "NetBSD");
		if unix {
			self.vars.set("UNIX", "1");
		}
		if system == "Darwin" {
			self.vars.set("APPLE", "1");
		}
		if system == "Windows" {
			self.vars.set("WIN32", "1");
		}

		for language in ["C", "CXX"] {
			self.vars
				.set(&format!("CMAKE_{language}_COMPILER_ID"), env.compiler_id.clone());
			self.vars
				.set(&format!("CMAKE_{language}_COMPILER_VERSION"), env.compiler_version.clone());
			self.vars.set(&format!("CMAKE_{language}_COMPILER_LOADED"), "1");
			self.vars.set(&format!("CMAKE_{language}_COMPILER_ARCHITECTURE_ID"), "");
			self.vars.set(&format!("CMAKE_{language}_COMPILER_FRONTEND_VARIANT"), "");
		}
		self.vars.set("CMAKE_C_STANDARD_DEFAULT", "17");
		self.vars.set("CMAKE_CXX_STANDARD_DEFAULT", "17");
		self.vars.set("CMAKE_C_COMPILER", "cc");
		self.vars.set("CMAKE_CXX_COMPILER", "c++");

		if !env.build_type.is_empty() {
			self.vars.set("CMAKE_BUILD_TYPE", env.build_type.clone());
		}

		self.vars.set("CMAKE_VERSION", "3.31.0");
		self.vars.set("CMAKE_MAJOR_VERSION", "3");
		self.vars.set("CMAKE_MINOR_VERSION", "31");
		self.vars.set("CMAKE_PATCH_VERSION", "0");
		self.vars.set("CMAKE_GENERATOR", "Forge");
	}
}
