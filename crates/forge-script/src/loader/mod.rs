mod generated;
mod registration;
#[cfg(test)]
mod tests;

use generated::wire_generated_sources;
pub use generated::{DynamicDir, collect_generated_dirs, resolve_sources};
use registration::register_components;
pub use registration::{register_package, wire_dependencies};

use std::collections::BTreeMap;

use forge_core::BuildGraph;
use forge_core::label::Label;
use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::declaration::TargetDecl;
use crate::discovery::PackageSource;

pub type DeclMap = BTreeMap<String, TargetDecl>;

pub struct LoadedWorkspace {
	pub graph: BuildGraph,
	pub decls: DeclMap,
	pub dependencies: Vec<forge_core::DependencyRequest>,
	pub requirements: Vec<forge_core::DependencyRequirement>,
	pub candidates: Vec<forge_core::PackageCandidate>,
	pub imported_lock: Option<String>,
	pub diagnostics: Vec<ForgeDiagnostic>,
}

pub fn load_workspace(
	workspace: &std::path::Path,
	packages: &[PackageSource],
	platform: &forge_core::Platform,
	declared_platforms: &std::collections::BTreeMap<String, forge_core::Platform>,
	bootstrap: &[(String, String)],
	cell_configs: &BTreeMap<String, toml::Table>,
) -> LoadedWorkspace {
	load_workspace_resolving(
		workspace,
		packages,
		platform,
		declared_platforms,
		bootstrap,
		cell_configs,
		&crate::host::ResolutionContext::default(),
	)
}

pub fn load_workspace_resolving(
	workspace: &std::path::Path,
	packages: &[PackageSource],
	platform: &forge_core::Platform,
	declared_platforms: &std::collections::BTreeMap<String, forge_core::Platform>,
	bootstrap: &[(String, String)],
	cell_configs: &BTreeMap<String, toml::Table>,
	resolution: &crate::host::ResolutionContext,
) -> LoadedWorkspace {
	let mut graph = BuildGraph::new();
	let mut files: Vec<(String, Vec<TargetDecl>)> = Vec::new();
	let mut pending_wires: Vec<(String, Vec<TargetDecl>)> = Vec::new();
	let mut dependencies = Vec::new();
	let mut requirements = Vec::new();
	let mut candidates = Vec::new();
	let mut imported_lock = None;
	let mut sink = Vec::new();
	let empty_config = toml::Table::new();

	for (cell, script) in bootstrap {
		let config = cell_configs.get(cell).unwrap_or(&empty_config);
		match crate::frontend::rhai::run_forge_rhai_resolving(script, workspace, platform, config, resolution) {
			Ok(output) => {
				if let Some(claim) = output.imported_lock {
					if let Some(existing) = &imported_lock {
						if existing != &claim {
							sink.push(ForgeDiagnostic::error(
								101,
								format!("conflicting imported lock authorities `{existing}` and `{claim}` (cell `{cell}`)"),
							));
						}
					} else {
						imported_lock = Some(claim);
					}
				}
				dependencies.extend(output.dependencies);
				requirements.extend(output.requirements);
				candidates.extend(output.candidates);
				files.push((String::new(), output.targets));
			}
			Err(d) => sink.push(d),
		}
	}

	let context = crate::frontend::FrontendContext {
		workspace,
		platform,
		resolution,
	};
	for pkg in packages {
		let text = match std::fs::read_to_string(&pkg.file) {
			Ok(text) => text,
			Err(e) => {
				sink.push(ForgeDiagnostic::error(
					codes::inputs::MISSING_INPUT,
					format!("{}: {e}", pkg.file.display()),
				));
				continue;
			}
		};
		let Some(frontend) = crate::frontend::named(pkg.frontend) else {
			sink.push(ForgeDiagnostic::error(
				101,
				format!("{}: unknown frontend `{}`", pkg.file.display(), pkg.frontend),
			));
			continue;
		};
		let outputs = match frontend.load(&context, pkg, &text) {
			Ok(outputs) => outputs,
			Err(e) => {
				sink.push(e);
				continue;
			}
		};
		for loaded in outputs {
			let output = loaded.output;
			if output.imported_lock.is_some() {
				sink.push(ForgeDiagnostic::error(
					101,
					format!(
						"{}: imported lock authority may only be declared by a workspace cell",
						pkg.file.display()
					),
				));
				continue;
			}
			dependencies.extend(output.dependencies);
			requirements.extend(output.requirements);
			candidates.extend(output.candidates);
			files.push((loaded.package, output.targets));
		}
	}

	if imported_lock.is_some() && (!requirements.is_empty() || !candidates.is_empty()) {
		sink.push(ForgeDiagnostic::error(
			101,
			"imported dependencies are externally managed; solver requirements and candidates are not allowed",
		));
	}
	let generated: Vec<_> = files
		.iter()
		.flat_map(|(package, decls)| {
			decls.iter().filter_map(move |decl| {
				if decl.kind != crate::declaration::TargetKind::Rule {
					return None;
				}
				decl.output_dir.as_ref().map(|dir| DynamicDir {
					dir: dir.trim_end_matches('/').to_string(),
					label: Label::new(package, decl.name.clone()),
				})
			})
		})
		.collect();
	for (package, file_decls) in files {
		let package_dir = workspace.join(&package);
		let mut usable = Vec::new();
		for mut decl in file_decls {
			decl.apply_platform_overrides(platform, declared_platforms);
			match resolve_sources(&decl.inputs, &package_dir, &generated) {
				Ok(resolved) => {
					decl.resolved_inputs = resolved;
					usable.push(decl);
				}
				Err(e) => sink.push(e),
			}
		}

		match register_components(&mut graph, usable.clone(), &package, &package_dir, &generated) {
			Ok(_) => pending_wires.push((package, usable)),
			Err(e) => sink.push(e),
		}
	}

	let mut decls: DeclMap = BTreeMap::new();
	for (package, package_decls) in pending_wires {
		wire_dependencies(&mut graph, package_decls.clone(), &package, platform).unwrap_or_else(|e| sink.push(e));
		for decl in package_decls {
			decls.insert(Label::new(&package, decl.name.clone()).to_string(), decl);
		}
	}
	wire_generated_sources(&mut graph, &generated);
	if graph.node_count() == 0 && packages.is_empty() && sink.is_empty() {
		sink.push(ForgeDiagnostic::error(
			codes::targets::UNKNOWN_TARGET,
			"no targets registered by workspace cells and no FORGE.toml or FORGE.rhai found",
		));
	}
	LoadedWorkspace {
		graph,
		decls,
		dependencies,
		requirements,
		candidates,
		imported_lock,
		diagnostics: sink,
	}
}
