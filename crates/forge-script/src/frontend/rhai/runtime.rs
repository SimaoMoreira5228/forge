use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use forge_diagnostics::ForgeDiagnostic;
use rhai::{Dynamic, EvalAltResult, Map};

use super::declarations::register_collectors;
use crate::declaration::TargetDecl;
use crate::frontend::FrontendOutput;
use crate::glob;
use crate::host::rhai::CallStyle;
use crate::host::{self, ResolutionContext, UNRESOLVED_FETCH};

pub fn run_forge_rhai(
	script: &str,
	package_dir: &Path,
	platform: &forge_core::Platform,
) -> Result<FrontendOutput, ForgeDiagnostic> {
	run_forge_rhai_configured(script, package_dir, platform, &toml::Table::new())
}

pub fn run_forge_rhai_configured(
	script: &str,
	package_dir: &Path,
	platform: &forge_core::Platform,
	config: &toml::Table,
) -> Result<FrontendOutput, ForgeDiagnostic> {
	run_forge_rhai_resolving(script, package_dir, platform, config, &ResolutionContext::default())
}

pub fn run_forge_rhai_resolving(
	script: &str,
	package_dir: &Path,
	platform: &forge_core::Platform,
	config: &toml::Table,
	resolution: &ResolutionContext,
) -> Result<FrontendOutput, ForgeDiagnostic> {
	run_forge_rhai_inner(script, package_dir, platform, config, resolution, None)
}

pub fn run_forge_rhai_resolve(
	script: &str,
	package_dir: &Path,
	platform: &forge_core::Platform,
	config: &toml::Table,
	resolution: &ResolutionContext,
	targets: &[toml::Table],
) -> Result<FrontendOutput, ForgeDiagnostic> {
	run_forge_rhai_inner(script, package_dir, platform, config, resolution, Some(targets))
}

fn run_forge_rhai_inner(
	script: &str,
	package_dir: &Path,
	platform: &forge_core::Platform,
	config: &toml::Table,
	resolution: &ResolutionContext,
	targets: Option<&[toml::Table]>,
) -> Result<FrontendOutput, ForgeDiagnostic> {
	let imported = Rc::new(RefCell::new(None::<String>));
	let decls: Rc<RefCell<Vec<TargetDecl>>> = Rc::new(RefCell::new(Vec::new()));
	let dependencies = Rc::new(RefCell::new(Vec::new()));
	let requirements = Rc::new(RefCell::new(Vec::new()));
	let candidates = Rc::new(RefCell::new(Vec::new()));
	let mut engine = rhai::Engine::new();
	engine.set_max_expr_depths(128, 128);
	engine.set_max_call_levels(128);

	register_collectors(&mut engine, &decls, &dependencies, &requirements, &candidates);
	register_platform(&mut engine, platform);
	register_workspace_access(&mut engine, package_dir);
	host::rhai::register_data(&mut engine);
	let bytes = resolution.bytes.clone();
	let requested = resolution.requested.clone();
	engine.register_fn("fetch", move |url: &str| -> Result<String, Box<EvalAltResult>> {
		if let Some(text) = bytes.get(url) {
			return Ok(text.clone());
		}
		requested.borrow_mut().push(url.to_string());
		Err(format!("{UNRESOLVED_FETCH} {url}").into())
	});

	let scratch = resolution.scratch.clone();
	engine.register_fn("scratch_get", move |key: &str| -> Dynamic {
		match scratch.borrow().get(key) {
			Some(value) => Dynamic::from(value.clone()),
			None => Dynamic::UNIT,
		}
	});
	let scratch = resolution.scratch.clone();
	engine.register_fn("scratch_put", move |key: &str, value: &str| {
		scratch.borrow_mut().insert(key.to_string(), value.to_string());
	});

	let claim = imported.clone();
	engine.register_fn("imported_lock", move |origin: &str| -> Result<(), Box<EvalAltResult>> {
		if origin.is_empty() || claim.borrow().as_ref().is_some_and(|current| current != origin) {
			return Err("conflicting or empty imported lock authority".into());
		}
		*claim.borrow_mut() = Some(origin.to_string());
		Ok(())
	});
	let mut scope = rhai::Scope::new();
	scope.push_constant("resolving_dependencies", resolution.resolving);
	let selection = selected_packages(&resolution.selected.borrow());
	scope.push_dynamic("selected_packages", selection);
	scope.push_constant("conflict", resolution.conflict.clone());
	scope.push_dynamic(
		"cell_config",
		host::rhai::toml_to_dynamic(toml::Value::Table(config.clone())).map_err(|e| ForgeDiagnostic::error(101, e))?,
	);
	if let Some(targets) = targets {
		let array: rhai::Array = targets
			.iter()
			.map(|target| {
				host::rhai::toml_to_dynamic(toml::Value::Table(target.clone())).map_err(|e| ForgeDiagnostic::error(101, e))
			})
			.collect::<Result<_, _>>()?;
		scope.push_dynamic("targets", Dynamic::from(array));
	}
	engine
		.eval_with_scope::<()>(&mut scope, script)
		.map_err(|e| ForgeDiagnostic::error(101, format!("rhai error: {e}")).with_source("FORGE.rhai", script))?;

	Ok(FrontendOutput {
		targets: decls.borrow().clone(),
		dependencies: dependencies.borrow().clone(),
		requirements: requirements.borrow().clone(),
		candidates: candidates.borrow().clone(),
		imported_lock: imported.borrow().clone(),
	})
}

fn selected_packages(selected: &BTreeMap<String, String>) -> Dynamic {
	let mut packages = Map::new();
	for (name, version) in selected {
		packages.insert(name.as_str().into(), Dynamic::from(version.clone()));
	}
	Dynamic::from(packages)
}

fn register_platform(engine: &mut rhai::Engine, platform: &forge_core::Platform) {
	let os = platform.os.clone();
	engine.register_fn("platform_os", move || -> String { os.clone() });
	let arch = platform.arch.clone();
	engine.register_fn("platform_arch", move || -> String { arch.clone() });
	let abi = platform.abi.clone().unwrap_or_default();
	engine.register_fn("platform_abi", move || -> String { abi.clone() });
}

fn register_workspace_access(engine: &mut rhai::Engine, package_dir: &Path) {
	let read_root = package_dir.to_path_buf();
	let glob_root = package_dir.to_path_buf();
	let exists_root = package_dir.to_path_buf();
	let glob_files_root = package_dir.to_path_buf();
	host::rhai::register_workspace_files(
		engine,
		Box::new(move |path| {
			let full = resolve_path(&read_root, path);
			std::fs::read_to_string(&full).map_err(|e| format!("read_file `{}`: {e}", full.display()))
		}),
		Box::new(move |pattern| expand_glob(&glob_root, pattern)),
		CallStyle::Free,
	);
	engine.register_fn(
		"glob_files",
		move |pattern: &str| -> Result<rhai::Array, Box<EvalAltResult>> {
			Ok(expand_glob(&glob_files_root, pattern)?
				.into_iter()
				.map(Dynamic::from)
				.collect())
		},
	);
	engine.register_fn("path_exists", move |path: &str| -> bool {
		resolve_path(&exists_root, path).exists()
	});
}

fn resolve_path(root: &Path, path: &str) -> PathBuf {
	if Path::new(path).is_absolute() {
		return PathBuf::from(path);
	}
	root.join(path)
}

fn expand_glob(root: &Path, pattern: &str) -> Result<Vec<String>, String> {
	let hits = glob::expand_glob(root, pattern).map_err(|e| format!("glob `{pattern}` failed: {e}"))?;
	if hits.is_empty() {
		return Err(format!("glob `{pattern}` matched nothing"));
	}
	Ok(hits.into_iter().map(|path| path.to_string_lossy().into_owned()).collect())
}
