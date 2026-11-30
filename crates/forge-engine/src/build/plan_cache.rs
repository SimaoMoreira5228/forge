use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use forge_core::ActionSpec;
use serde::{Deserialize, Serialize};

use super::planner::trace::{Observation, all_hold};
use super::planner::{ActionDag, PlanContext};

const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Record {
	format: u32,
	context: String,
	observations: Vec<Observation>,
	specs: Vec<ActionSpec>,
	deps: Vec<Vec<usize>>,
}

struct DigestWriter(blake3::Hasher);

impl std::fmt::Write for DigestWriter {
	fn write_str(&mut self, text: &str) -> std::fmt::Result {
		self.0.update(text.as_bytes());

		Ok(())
	}
}

pub(crate) fn context_digest(ctx: &PlanContext<'_>) -> String {
	let mut writer = DigestWriter(blake3::Hasher::new());
	let _ = write!(
		writer,
		"{FORMAT}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
		env!("CARGO_PKG_VERSION"),
		executable_stamp(),
		ctx.graph,
		ctx.decls,
		ctx.profile,
		ctx.platform,
		ctx.toolchains,
		ctx.cells,
		ctx.cell_config,
		(ctx.workspace, ctx.fetched_sources),
	);

	writer.0.finalize().to_hex().to_string()
}

fn executable_stamp() -> Option<(u64, std::time::SystemTime)> {
	let metadata = std::env::current_exe().and_then(std::fs::metadata).ok()?;

	Some((metadata.len(), metadata.modified().ok()?))
}

fn record_path(out_dir: &Path, profile: &str) -> PathBuf {
	out_dir.join("plan").join(format!("{profile}.json"))
}

pub(crate) fn load(out_dir: &Path, profile: &str, context: &str) -> Option<ActionDag> {
	let text = std::fs::read(record_path(out_dir, profile)).ok()?;
	let record: Record = serde_json::from_slice(&text).ok()?;
	if record.format != FORMAT || record.context != context || !all_hold(&record.observations) {
		return None;
	}

	Some(ActionDag {
		specs: record.specs,
		deps: record.deps,
	})
}

pub(crate) fn store(out_dir: &Path, profile: &str, context: &str, observations: Vec<Observation>, dag: &ActionDag) {
	let record = Record {
		format: FORMAT,
		context: context.to_string(),
		observations,
		specs: dag.specs.clone(),
		deps: dag.deps.clone(),
	};
	let Ok(bytes) = serde_json::to_vec(&record) else {
		return;
	};

	let path = record_path(out_dir, profile);
	let Some(parent) = path.parent() else {
		return;
	};
	if std::fs::create_dir_all(parent).is_err() {
		return;
	}

	let temporary = parent.join(format!("{profile}.{}.tmp", std::process::id()));
	if std::fs::write(&temporary, bytes).is_ok() {
		let _ = std::fs::rename(&temporary, &path);
	}
}
