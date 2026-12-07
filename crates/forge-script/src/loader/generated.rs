use std::path::{Path, PathBuf};

use forge_core::BuildGraph;
use forge_core::label::Label;
use forge_diagnostics::{ForgeDiagnostic, codes};

use super::LoadInputs;
use crate::declaration::SourceExpr;
use crate::glob;

pub fn resolve_sources(
	sources: &[SourceExpr],
	root: &Path,
	generated: &[DynamicDir],
) -> Result<Vec<PathBuf>, ForgeDiagnostic> {
	let mut resolved = Vec::new();
	for source in sources {
		match source {
			SourceExpr::File(p) => resolved.push(p.clone()),
			SourceExpr::Glob(pattern) => {
				let hits = glob::expand_glob(root, pattern).map_err(|e| {
					ForgeDiagnostic::error(codes::script::BAD_EXPRESSION, format!("glob `{pattern}` failed: {e}"))
				})?;
				if hits.is_empty() && !targets_generated_dir(pattern, generated) {
					return Err(ForgeDiagnostic::error(
						codes::inputs::MISSING_INPUT,
						format!("glob `{pattern}` matched nothing under {}", root.display()),
					));
				}
				resolved.extend(hits);
			}
		}
	}
	Ok(resolved)
}

#[derive(Debug, Clone)]
pub struct DynamicDir {
	pub dir: String,
	pub label: Label,
}

fn targets_generated_dir(pattern: &str, generated: &[DynamicDir]) -> bool {
	let literal = pattern.split(['*', '?']).next().unwrap_or("");
	let literal = literal.trim_start_matches("./").trim_end_matches('/');
	!literal.is_empty()
		&& generated
			.iter()
			.any(|d| literal == d.dir || literal.starts_with(&format!("{}/", d.dir)))
}

pub fn collect_generated_dirs(inputs: &LoadInputs) -> Vec<DynamicDir> {
	let mut dirs = Vec::new();
	let resolution = crate::host::ResolutionContext::default();
	let context = crate::frontend::FrontendContext {
		workspace: inputs.workspace,
		platform: inputs.platform,
		resolution: &resolution,
		configs: inputs.frontend_configs(),
		archives: inputs.archives.clone(),
	};
	for pkg in inputs.packages {
		let Ok(text) = std::fs::read_to_string(&pkg.file) else {
			continue;
		};
		let Some(frontend) = crate::frontend::named(pkg.frontend) else {
			continue;
		};
		let outputs = frontend.load(&context, pkg, &text).unwrap_or_default();
		let decls = outputs.into_iter().flat_map(|loaded| loaded.output.targets);
		for decl in decls {
			if decl.kind == crate::declaration::TargetKind::Rule
				&& let Some(dir) = decl.output_dir
			{
				dirs.push(DynamicDir {
					dir: dir.trim_end_matches('/').to_string(),
					label: Label::new(&pkg.package, decl.name),
				});
			}
		}
	}
	dirs
}

pub(super) fn wire_generated_sources(graph: &mut BuildGraph, generated: &[DynamicDir]) {
	if generated.is_empty() {
		return;
	}
	for id in graph.node_ids().collect::<Vec<_>>() {
		for source in graph.component(id).sources.clone() {
			let text = source.to_string_lossy();
			let Some(owner) = generated.iter().find(|d| text.starts_with(&format!("{}/", d.dir))) else {
				continue;
			};
			let Some(rule) = graph.get(&owner.label) else {
				continue;
			};
			if rule != id && !graph.dependencies_of(id).contains(&rule) {
				graph.connect(id, rule, forge_core::DependencyEdge::OrderOnly);
			}
		}
	}
}
