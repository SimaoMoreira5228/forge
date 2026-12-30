use std::path::Path;

use forge_core::BuildGraph;
use forge_core::graph::component::{Component, ComponentKind, LinkType};
use forge_core::label::Label;
use forge_diagnostics::{ForgeDiagnostic, codes};

use super::generated::{DynamicDir, resolve_sources};
use crate::declaration::TargetDecl;

pub fn register_package(
	graph: &mut BuildGraph,
	decls: Vec<TargetDecl>,
	package: &str,
	package_dir: &Path,
) -> Result<Vec<Label>, ForgeDiagnostic> {
	let labels = register_components(graph, decls.clone(), None, package, package_dir, None, &[])?;
	wire_dependencies(graph, decls, None, package, &forge_core::Platform::host())?;
	Ok(labels)
}

pub(super) fn register_components(
	graph: &mut BuildGraph,
	decls: Vec<TargetDecl>,
	subrepo: Option<&str>,
	package: &str,
	package_dir: &Path,
	source_prefix: Option<&Path>,
	generated: &[DynamicDir],
) -> Result<Vec<Label>, ForgeDiagnostic> {
	let mut labels = Vec::new();
	for decl in &decls {
		let label = Label::in_subrepo(subrepo, package, decl.name.clone());
		let sources = resolve_sources(&decl.sources, package_dir, package, source_prefix, generated)?;
		let headers = resolve_sources(&decl.headers, package_dir, package, source_prefix, generated)?;
		let kind = component_kind(decl);
		graph.add_component(Component {
			label: label.clone(),
			kind,
			visibility: decl.visibility.clone(),
			compatible_with: decl.compatible_with.clone(),
			sources,
			headers,
			configuration: forge_core::ConfigTransition::Target,
		})?;
		labels.push(label);
	}
	Ok(labels)
}

pub fn wire_dependencies(
	graph: &mut BuildGraph,
	decls: Vec<TargetDecl>,
	subrepo: Option<&str>,
	package: &str,
	active: &forge_core::Platform,
) -> Result<(), ForgeDiagnostic> {
	for decl in decls {
		let from = graph
			.get(&Label::in_subrepo(subrepo, package, decl.name.clone()))
			.expect("registered just before");

		for dep in &decl.deps {
			wire_dependency(graph, from, dep, subrepo, active)?;
		}
	}
	Ok(())
}

fn wire_dependency(
	graph: &mut BuildGraph,
	from: forge_core::ComponentId,
	dep: &forge_core::DependencyDecl,
	subrepo: Option<&str>,
	active: &forge_core::Platform,
) -> Result<(), ForgeDiagnostic> {
	let mut to = resolve_target(graph, from, subrepo, &dep.label)?;
	if let forge_core::DependencyEdge::Transition(transition) = dep.edge
		&& transition.resolve(active) != *active
	{
		to = ensure_variant(graph, to, transition)?;
	}
	graph.connect(from, to, dep.edge.clone());
	Ok(())
}

fn resolve_target(
	graph: &BuildGraph,
	from: forge_core::ComponentId,
	subrepo: Option<&str>,
	reference: &str,
) -> Result<forge_core::ComponentId, ForgeDiagnostic> {
	let context = graph.component(from).label.package().to_string();
	if let Ok(label) = Label::parse_in(reference, &context, subrepo)
		&& let Some(id) = graph.get(&label)
	{
		return Ok(id);
	}

	let name = reference.trim_start_matches(':');
	let matches: Vec<&Label> = graph
		.labels()
		.filter(|label| label.name() == name)
		.filter(|label| label.subrepo() == subrepo)
		.collect();
	match matches.len() {
		1 => graph.get(matches[0]).ok_or_else(|| unknown_dep(reference, graph)),
		0 => Err(unknown_dep(reference, graph)),
		_ => Err(
			ForgeDiagnostic::error(2, format!("ambiguous dependency `{reference}`")).with_help(format!(
				"matches: {}",
				matches.iter().map(|label| label.to_string()).collect::<Vec<_>>().join(", ")
			)),
		),
	}
}

fn ensure_variant(
	graph: &mut BuildGraph,
	target: forge_core::ComponentId,
	transition: forge_core::ConfigTransition,
) -> Result<forge_core::ComponentId, ForgeDiagnostic> {
	let mut variant = graph.component(target).clone();
	variant.label = Label::in_subrepo(
		variant.label.subrepo(),
		variant.label.package(),
		format!("{}__{}", variant.label.name(), transition.as_str()),
	);
	if let Some(existing) = graph.get(&variant.label) {
		return Ok(existing);
	}
	variant.configuration = transition;
	graph.add_component(variant)
}

fn unknown_dep(dep: &str, graph: &BuildGraph) -> ForgeDiagnostic {
	let candidates: Vec<&str> = graph.labels().map(|l| l.name()).collect();
	let suggestion = forge_diagnostics::suggest::closest(dep, candidates);
	let d = ForgeDiagnostic::error(codes::targets::UNKNOWN_TARGET, format!("unknown dependency `{dep}`"));
	match suggestion {
		Some(s) => d.with_help(format!("did you mean `{s}`?")),
		None => d.with_help("the target must be declared before it can be referenced"),
	}
}

fn component_kind(decl: &TargetDecl) -> ComponentKind {
	match decl.kind {
		crate::declaration::TargetKind::Library => ComponentKind::Library { link: LinkType::Static },
		crate::declaration::TargetKind::Binary => ComponentKind::Binary,
		crate::declaration::TargetKind::Test => ComponentKind::Test,
		crate::declaration::TargetKind::Rule => ComponentKind::Generic {
			command: decl.command.clone().unwrap_or_default(),
		},
	}
}
