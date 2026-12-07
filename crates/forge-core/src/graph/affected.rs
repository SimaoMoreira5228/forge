use std::collections::BTreeSet;
use std::path::Path;

use super::build_graph::BuildGraph;
use super::component::ComponentId;

const BUILD_FILES: &[&str] = &["FORGE.toml", "FORGE.rhai", "CMakeLists.txt"];

pub fn affected_targets(graph: &BuildGraph, files: &[String]) -> BTreeSet<ComponentId> {
	let mut affected = BTreeSet::new();

	for file in files {
		let normalized = normalize(file);
		affected.extend(graph.components_containing_path(&normalized));

		if let Some(package) = package_of_build_file(&normalized) {
			affected.extend(graph.components_in_project(&package));

			if let Some(directory) = Path::new(&normalized).parent() {
				let prefix = format!("{}/", directory.to_string_lossy());
				affected.extend(graph.components_containing_path(&prefix));
			}
		}
	}

	let mut pending: Vec<ComponentId> = affected.iter().copied().collect();
	while let Some(target) = pending.pop() {
		for dependent in graph.transitive_dependents(target) {
			if affected.insert(dependent) {
				pending.push(dependent);
			}
		}
	}

	affected
}

fn normalize(file: &str) -> String {
	file.trim_start_matches("./").replace('\\', "/")
}

fn package_of_build_file(file: &str) -> Option<String> {
	let path = Path::new(file);
	let name = path.file_name()?.to_str()?;
	if !BUILD_FILES.contains(&name) {
		return None;
	}

	let directory = path.parent()?.to_string_lossy();
	let directory = directory.trim_matches('/');
	Some(if directory.is_empty() {
		"//".to_string()
	} else {
		directory.to_string()
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::graph::component::{Component, ComponentKind, LinkType};
	use crate::label::Label;

	fn component(package: &str, name: &str, sources: &[&str]) -> Component {
		Component {
			label: Label::new(package, name),
			kind: ComponentKind::Library { link: LinkType::Static },
			visibility: crate::Visibility::Public,
			compatible_with: Vec::new(),
			sources: sources.iter().map(std::path::PathBuf::from).collect(),
			headers: Vec::new(),
			configuration: crate::ConfigTransition::Target,
		}
	}

	#[test]
	fn changed_sources_affect_dependents_and_build_files_affect_packages() {
		let mut graph = BuildGraph::new();
		let core = graph.add_component(component("lib/core", "core", &["lib/core/a.c"])).unwrap();
		let app = graph
			.add_component(component("apps/tool", "tool", &["apps/tool/main.c"]))
			.unwrap();
		graph.connect(app, core, crate::DependencyEdge::Hard);

		let files = vec!["lib/core/a.c".to_string()];
		let affected = affected_targets(&graph, &files);
		assert!(affected.contains(&core));
		assert!(affected.contains(&app));
		assert_eq!(affected.len(), 2);

		let files = vec!["apps/tool/FORGE.toml".to_string()];
		let affected = affected_targets(&graph, &files);
		assert!(affected.contains(&app));
		assert!(!affected.contains(&core));
	}
}
