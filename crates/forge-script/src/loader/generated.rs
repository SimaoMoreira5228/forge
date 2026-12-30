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
	package: &str,
	subrepo_prefix: Option<&Path>,
	generated: &[DynamicDir],
) -> Result<Vec<PathBuf>, ForgeDiagnostic> {
	let mut resolved = Vec::new();
	let glob_prefix = subrepo_prefix.unwrap_or(Path::new(package));

	for source in sources {
		match source {
			SourceExpr::File(path) => resolved.push(match subrepo_prefix {
				Some(prefix) => prefixed(path, prefix),
				None if root.join(path).exists() => prefixed(path, Path::new(package)),
				None => path.clone(),
			}),
			SourceExpr::Glob(pattern) => {
				let hits = glob::expand_glob(root, pattern).map_err(|error| {
					ForgeDiagnostic::error(codes::script::BAD_EXPRESSION, format!("glob `{pattern}` failed: {error}"))
				})?;
				if hits.is_empty() && !targets_generated_dir(pattern, generated) {
					return Err(ForgeDiagnostic::error(
						codes::inputs::MISSING_INPUT,
						format!("glob `{pattern}` matched nothing under {}", root.display()),
					));
				}

				for hit in hits {
					resolved.push(prefixed(&hit, glob_prefix));
				}
			}
		}
	}

	Ok(resolved)
}

fn prefixed(path: &Path, prefix: &Path) -> PathBuf {
	if path.is_absolute() {
		path.to_path_buf()
	} else {
		prefix.join(path)
	}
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
		build_defs: inputs.build_defs,
		subrepo_roots: inputs.subrepo_roots,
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
					label: Label::in_subrepo(pkg.subrepo.as_deref(), &pkg.package, decl.name),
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

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn workspace_file_sources_keep_their_declared_path() {
		let sources = vec![SourceExpr::File(PathBuf::from("modules.a/greet.rs"))];
		let resolved = resolve_sources(&sources, Path::new("/workspace/modules.a"), "modules.a", None, &[]).unwrap();
		assert_eq!(resolved, vec![PathBuf::from("modules.a/greet.rs")]);
	}

	#[test]
	fn subrepo_file_sources_are_prefixed_with_the_subrepo_package() {
		let sources = vec![SourceExpr::File(PathBuf::from("codec.c"))];
		let prefix = PathBuf::from("vendor/codec/lib");
		let resolved =
			resolve_sources(&sources, Path::new("/workspace/vendor/codec/lib"), "lib", Some(&prefix), &[]).unwrap();
		assert_eq!(resolved, vec![PathBuf::from("vendor/codec/lib/codec.c")]);
	}
}
