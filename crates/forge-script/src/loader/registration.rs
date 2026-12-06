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
	let labels = register_components(graph, decls.clone(), package, package_dir, &[])?;
	wire_dependencies(graph, decls, package, &forge_core::Platform::host())?;
	Ok(labels)
}

pub(super) fn register_components(
	graph: &mut BuildGraph,
	decls: Vec<TargetDecl>,
	package: &str,
	package_dir: &Path,
	generated: &[DynamicDir],
) -> Result<Vec<Label>, ForgeDiagnostic> {
	let mut labels = Vec::new();
	for decl in &decls {
		let label = Label::new(package, decl.name.clone());
		let sources = resolve_sources(&decl.sources, package_dir, generated)?;
		let headers = resolve_sources(&decl.headers, package_dir, generated)?;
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
	package: &str,
	active: &forge_core::Platform,
) -> Result<(), ForgeDiagnostic> {
	for decl in decls {
		let from = graph
			.get(&Label::new(package, decl.name.clone()))
			.expect("registered just before");
		for dep in &decl.deps {
			wire_dependency(graph, from, dep, active)?;
		}
	}
	Ok(())
}

fn wire_dependency(
	graph: &mut BuildGraph,
	from: forge_core::ComponentId,
	dep: &forge_core::DependencyDecl,
	active: &forge_core::Platform,
) -> Result<(), ForgeDiagnostic> {
	let mut to = resolve_target(graph, from, &dep.label)?;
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
	reference: &str,
) -> Result<forge_core::ComponentId, ForgeDiagnostic> {
	let context = graph.component(from).label.package().to_string();
	if let Ok(label) = Label::parse(reference, &context)
		&& let Some(id) = graph.get(&label)
	{
		return Ok(id);
	}
	let matches: Vec<String> = graph
		.labels()
		.filter(|l| l.name() == reference.trim_start_matches(':'))
		.map(|l| l.to_string())
		.collect();
	match matches.len() {
		1 => Label::parse(&matches[0], &context)
			.ok()
			.and_then(|label| graph.get(&label))
			.ok_or_else(|| unknown_dep(reference, graph)),
		0 => Err(unknown_dep(reference, graph)),
		_ => Err(ForgeDiagnostic::error(2, format!("ambiguous dependency `{reference}`"))
			.with_help(format!("matches: {}", matches.join(", ")))),
	}
}

fn ensure_variant(
	graph: &mut BuildGraph,
	target: forge_core::ComponentId,
	transition: forge_core::ConfigTransition,
) -> Result<forge_core::ComponentId, ForgeDiagnostic> {
	let mut variant = graph.component(target).clone();
	variant.label = Label::new(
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
