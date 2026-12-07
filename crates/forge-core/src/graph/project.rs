use std::collections::{BTreeMap, BTreeSet};

use super::build_graph::BuildGraph;
use crate::label::Label;

#[derive(Debug, Clone, Default)]
pub struct ProjectNode {
	pub targets: BTreeSet<Label>,
	pub dependencies: BTreeSet<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectGraph {
	nodes: BTreeMap<String, ProjectNode>,
}

impl ProjectGraph {
	pub fn from_build_graph(graph: &BuildGraph) -> Self {
		let mut projects: BTreeMap<String, ProjectNode> = BTreeMap::new();

		for id in graph.node_ids() {
			let component = graph.component(id);
			let project = component.label.project();
			let node = projects.entry(project.clone()).or_default();
			node.targets.insert(component.label.clone());

			for dependency in graph.dependencies_of(id) {
				let dependency_project = graph.component(dependency).label.project();
				if dependency_project != project {
					node.dependencies.insert(dependency_project);
				}
			}
		}

		Self { nodes: projects }
	}

	pub fn projects(&self) -> impl Iterator<Item = &str> {
		self.nodes.keys().map(String::as_str)
	}

	pub fn node(&self, project: &str) -> Option<&ProjectNode> {
		self.nodes.get(project)
	}

	pub fn dependencies(&self, project: &str) -> Option<&BTreeSet<String>> {
		self.node(project).map(|node| &node.dependencies)
	}

	pub fn transitive_dependencies(&self, seeds: impl IntoIterator<Item = String>) -> BTreeSet<String> {
		let mut dependencies: BTreeSet<String> = seeds.into_iter().collect();
		let mut pending: Vec<String> = dependencies.iter().cloned().collect();

		while let Some(project) = pending.pop() {
			let Some(node) = self.nodes.get(&project) else {
				continue;
			};
			for dependency in &node.dependencies {
				if dependencies.insert(dependency.clone()) {
					pending.push(dependency.clone());
				}
			}
		}

		dependencies
	}

	pub fn affected(&self, seeds: impl IntoIterator<Item = String>) -> BTreeSet<String> {
		let mut affected: BTreeSet<String> = seeds.into_iter().collect();
		let mut pending: Vec<String> = affected.iter().cloned().collect();

		while let Some(project) = pending.pop() {
			for (candidate, node) in &self.nodes {
				if !node.dependencies.contains(&project) || !affected.insert(candidate.clone()) {
					continue;
				}
				pending.push(candidate.clone());
			}
		}

		affected
	}

	pub fn targets(&self, projects: &BTreeSet<String>) -> BTreeSet<Label> {
		let mut targets = BTreeSet::new();

		for project in projects {
			if let Some(node) = self.nodes.get(project) {
				targets.extend(node.targets.iter().cloned());
			}
		}

		targets
	}

	pub fn output_dot(&self) -> String {
		let mut output = String::from("digraph forge_projects {\n  rankdir=LR;\n");

		for (project, node) in &self.nodes {
			let _ = std::fmt::Write::write_fmt(&mut output, format_args!("  \"{project}\" [shape=box];\n"));
			for dependency in &node.dependencies {
				let _ = std::fmt::Write::write_fmt(&mut output, format_args!("  \"{project}\" -> \"{dependency}\";\n"));
			}
		}

		output.push_str("}\n");
		output
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::graph::component::{Component, ComponentKind, LinkType};
	use crate::label::Label;

	fn component(package: &str, name: &str) -> Component {
		Component {
			label: Label::new(package, name),
			kind: ComponentKind::Library { link: LinkType::Static },
			visibility: crate::Visibility::Public,
			compatible_with: Vec::new(),
			sources: Vec::new(),
			headers: Vec::new(),
			configuration: crate::ConfigTransition::Target,
		}
	}

	#[test]
	fn lifts_target_dependencies_into_project_dependencies() {
		let mut graph = BuildGraph::new();
		let core = graph.add_component(component("lib/core", "core")).unwrap();
		let app = graph.add_component(component("apps/tool", "tool")).unwrap();
		let tests = graph.add_component(component("apps/tool", "tests")).unwrap();
		graph.connect(app, core, crate::DependencyEdge::Hard);
		graph.connect(tests, app, crate::DependencyEdge::Hard);

		let projects = ProjectGraph::from_build_graph(&graph);
		assert_eq!(
			projects.dependencies("apps/tool").unwrap(),
			&BTreeSet::from(["lib/core".to_string()])
		);
		assert!(projects.dependencies("lib/core").unwrap().is_empty());
		assert_eq!(
			projects.affected(["lib/core".to_string()]).into_iter().collect::<Vec<_>>(),
			vec!["apps/tool".to_string(), "lib/core".to_string()]
		);
	}
}
