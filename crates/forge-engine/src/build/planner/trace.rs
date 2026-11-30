use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use forge_script::cells::WorkspaceHooks;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Observation {
	Read { path: PathBuf, digest: Option<String> },
	Glob { root: PathBuf, pattern: String, digest: Option<String> },
	ToolchainRead { root: PathBuf, path: String, digest: Option<String> },
	ToolchainGlob { root: PathBuf, pattern: String, digest: Option<String> },
	Depfile { path: PathBuf, digest: Option<String> },
}

impl Observation {
	fn still_holds(&self) -> bool {
		match self {
			Observation::Read { path, digest } | Observation::Depfile { path, digest } => read_digest(path) == *digest,
			Observation::Glob { root, pattern, digest } => {
				let hits = forge_script::glob::expand_glob(root, pattern).ok().map(|hits| {
					hits.into_iter()
						.map(|hit| hit.to_string_lossy().into_owned())
						.collect::<Vec<_>>()
				});
				hits.map(|hits| digest_list(&hits)) == *digest
			}
			Observation::ToolchainRead { root, path, digest } => {
				forge_script::glob::toolchain_read(root, path)
					.ok()
					.map(|text| digest_text(&text))
					== *digest
			}
			Observation::ToolchainGlob { root, pattern, digest } => {
				forge_script::glob::toolchain_glob(root, pattern)
					.ok()
					.map(|hits| digest_list(&hits))
					== *digest
			}
		}
	}
}

pub(crate) fn all_hold(observations: &[Observation]) -> bool {
	observations.par_iter().all(Observation::still_holds)
}

#[derive(Clone, Default)]
pub(crate) struct PlanTrace {
	observations: Rc<RefCell<Vec<Observation>>>,
}

impl PlanTrace {
	pub(crate) fn record(&self, observation: Observation) {
		self.observations.borrow_mut().push(observation);
	}

	pub(crate) fn finish(&self) -> Vec<Observation> {
		let mut observations = self.observations.borrow().clone();
		observations.sort();
		observations.dedup();
		observations
	}

	pub(crate) fn workspace_hooks(&self, root: PathBuf) -> WorkspaceHooks {
		let reads = root.clone();
		let reader_trace = self.clone();
		let glob_trace = self.clone();

		WorkspaceHooks {
			read_file: Box::new(move |path: &str| -> Result<String, String> {
				let full = if Path::new(path).is_absolute() {
					PathBuf::from(path)
				} else {
					reads.join(path)
				};
				let text = std::fs::read_to_string(&full);
				reader_trace.record(Observation::Read {
					path: full.clone(),
					digest: text.as_ref().ok().map(|text| digest_text(text)),
				});

				text.map_err(|e| format!("cannot read {}: {e}", full.display()))
			}),
			glob: Box::new(move |pattern: &str| -> Result<Vec<String>, String> {
				let hits = forge_script::glob::expand_glob(&root, pattern).map_err(|e| e.to_string())?;
				let hits: Vec<String> = hits.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
				glob_trace.record(Observation::Glob {
					root: root.clone(),
					pattern: pattern.to_string(),
					digest: Some(digest_list(&hits)),
				});

				Ok(hits)
			}),
		}
	}
}

pub(crate) fn read_digest(path: &Path) -> Option<String> {
	std::fs::read_to_string(path).ok().map(|text| digest_text(&text))
}

pub(crate) fn digest_text(text: &str) -> String {
	blake3::hash(text.as_bytes()).to_hex().to_string()
}

pub(crate) fn digest_list(items: &[String]) -> String {
	let mut hasher = blake3::Hasher::new();
	for item in items {
		hasher.update(&(item.len() as u64).to_le_bytes());
		hasher.update(item.as_bytes());
	}

	hasher.finalize().to_hex().to_string()
}
