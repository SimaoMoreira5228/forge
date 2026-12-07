use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use forge_cmake::{Environment, ImportedTarget, Package};
use forge_diagnostics::{ForgeDiagnostic, codes};
use serde::Deserialize;

use super::probe::HostProbeRunner;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawConfig {
	compiler: Option<String>,
	compiler_version: Option<String>,
	build_type: Option<String>,
	probe_mode: Option<String>,
	c_compiler: Option<String>,
	cxx_compiler: Option<String>,
	#[serde(default)]
	probes: BTreeMap<String, toml::Value>,
	#[serde(default)]
	cache: BTreeMap<String, toml::Value>,
	#[serde(default)]
	packages: BTreeMap<String, RawPackage>,
	#[serde(default)]
	fetch: BTreeMap<String, String>,
	#[serde(default)]
	programs: BTreeMap<String, String>,
	#[serde(default)]
	test_data: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawPackage {
	#[serde(default)]
	variables: BTreeMap<String, String>,
	#[serde(default)]
	targets: BTreeMap<String, RawImported>,
	module: Option<RawImported>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawImported {
	#[serde(default)]
	include_dirs: Vec<String>,
	#[serde(default)]
	definitions: Vec<String>,
	#[serde(default)]
	options: Vec<String>,
	#[serde(default)]
	link_items: Vec<String>,
}

impl From<RawImported> for ImportedTarget {
	fn from(raw: RawImported) -> Self {
		Self {
			include_dirs: raw.include_dirs,
			definitions: raw.definitions,
			options: raw.options,
			link_items: raw.link_items,
		}
	}
}

pub fn test_data(table: Option<&toml::Table>) -> Result<BTreeMap<String, Vec<String>>, ForgeDiagnostic> {
	let Some(table) = table else {
		return Ok(BTreeMap::new());
	};
	let raw: RawConfig = toml::Value::Table(table.clone()).try_into().map_err(|error| {
		ForgeDiagnostic::error(codes::script::WRONG_TYPE, format!("invalid [frontend.cmake] table: {error}"))
	})?;
	Ok(raw.test_data)
}

pub fn environment(workspace: &Path, package: &str, table: Option<&toml::Table>) -> Result<Environment, ForgeDiagnostic> {
	let raw: RawConfig = match table {
		Some(table) => toml::Value::Table(table.clone()).try_into().map_err(|error| {
			ForgeDiagnostic::error(codes::script::WRONG_TYPE, format!("invalid [frontend.cmake] table: {error}"))
		})?,
		None => RawConfig::default(),
	};

	let mut environment = Environment::new(workspace);
	environment.source_dir = if package.is_empty() {
		".".to_string()
	} else {
		package.to_string()
	};
	if let Some(compiler) = raw.compiler {
		environment.compiler_id = compiler;
	}
	if let Some(version) = raw.compiler_version {
		environment.compiler_version = version;
	}
	if let Some(build_type) = raw.build_type {
		environment.build_type = build_type;
	}

	for (name, value) in raw.cache {
		environment.cache.insert(name.clone(), cache_value(&name, &value)?);
	}

	for (name, value) in raw.probes {
		environment.probes.insert(name.clone(), cache_value(&name, &value)?);
	}
	configure_probe_runner(&mut environment, raw.probe_mode.as_deref(), raw.c_compiler, raw.cxx_compiler)?;

	environment.programs = raw.programs;
	for (name, directory) in raw.fetch {
		environment.fetch.insert(name.to_ascii_lowercase(), directory);
	}

	for (name, package) in raw.packages {
		environment.packages.insert(
			name,
			Package {
				variables: package.variables,
				targets: package
					.targets
					.into_iter()
					.map(|(key, target)| (key, target.into()))
					.collect(),
				module: package.module.map(Into::into),
			},
		);
	}
	Ok(environment)
}

fn configure_probe_runner(
	environment: &mut Environment,
	mode: Option<&str>,
	c_compiler: Option<String>,
	cxx_compiler: Option<String>,
) -> Result<(), ForgeDiagnostic> {
	match mode.unwrap_or("declared") {
		"declared" => Ok(()),
		"host" => {
			let runner = HostProbeRunner::new(
				c_compiler.unwrap_or_else(|| "cc".to_string()),
				cxx_compiler.unwrap_or_else(|| "c++".to_string()),
			);
			environment.probe_runner = Some(Arc::new(runner));
			Ok(())
		}
		other => Err(ForgeDiagnostic::error(
			codes::script::WRONG_TYPE,
			format!("[frontend.cmake] probe_mode `{other}` is unknown"),
		)
		.with_help("use \"declared\" (results come from [frontend.cmake.probes]) or \"host\" (run the system compiler)")),
	}
}

fn cache_value(name: &str, value: &toml::Value) -> Result<String, ForgeDiagnostic> {
	match value {
		toml::Value::String(text) => Ok(text.clone()),
		toml::Value::Boolean(flag) => Ok(if *flag { "ON" } else { "OFF" }.to_string()),
		toml::Value::Integer(number) => Ok(number.to_string()),
		_ => Err(ForgeDiagnostic::error(
			codes::script::WRONG_TYPE,
			format!("[frontend.cmake.cache] `{name}` must be a string, boolean or integer"),
		)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn table(text: &str) -> toml::Table {
		text.parse().unwrap()
	}

	#[test]
	fn defaults_leave_the_environment_untouched() {
		let environment = environment(Path::new("/w"), "", None).unwrap();
		assert_eq!(environment.source_dir, ".");
		assert_eq!(environment.compiler_id, "GNU");
		assert!(environment.cache.is_empty());
	}

	#[test]
	fn nested_packages_use_their_package_directory_as_the_source_root() {
		let environment = environment(Path::new("/w"), "third_party/foo", None).unwrap();
		assert_eq!(environment.source_dir, "third_party/foo");
	}

	#[test]
	fn cache_values_accept_booleans_strings_and_integers() {
		let config = table("[cache]\nA = true\nB = \"x\"\nC = 3\n");
		let environment = environment(Path::new("/w"), "", Some(&config)).unwrap();
		assert_eq!(environment.cache["A"], "ON");
		assert_eq!(environment.cache["B"], "x");
		assert_eq!(environment.cache["C"], "3");
	}

	#[test]
	fn packages_and_modules_map_onto_the_evaluator_environment() {
		let config = table(
			"compiler = \"Clang\"\n[packages.zstd.targets.\"zstd::libzstd\"]\nlink_items = [\"zstd\"]\n[packages.libzstd.module]\ninclude_dirs = [\"/usr/include\"]\n",
		);
		let environment = environment(Path::new("/w"), "", Some(&config)).unwrap();
		assert_eq!(environment.compiler_id, "Clang");
		assert_eq!(environment.packages["zstd"].targets["zstd::libzstd"].link_items, vec!["zstd"]);
		assert_eq!(
			environment.packages["libzstd"].module.as_ref().unwrap().include_dirs,
			vec!["/usr/include"]
		);
	}

	#[test]
	fn fetch_directories_are_keyed_by_lowercase_content_name() {
		let config = table("[fetch]\nZlib_Ng = \"third_party/zlib-ng\"\n");
		let environment = environment(Path::new("/w"), "", Some(&config)).unwrap();
		assert_eq!(environment.fetch["zlib_ng"], "third_party/zlib-ng");
	}

	#[test]
	fn unknown_keys_and_bad_cache_values_are_rejected() {
		assert!(environment(Path::new("/w"), "", Some(&table("typo = 1\n"))).is_err());
		assert!(environment(Path::new("/w"), "", Some(&table("[cache]\nA = [1]\n"))).is_err());
	}
}
