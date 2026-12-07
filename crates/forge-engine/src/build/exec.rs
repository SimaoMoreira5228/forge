use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use forge_core::ActionSpec;
use forge_diagnostics::{ForgeDiagnostic, codes};

use super::{BuildOutcome, compose_key, depfile};
use crate::cache::Cas;
use crate::cache::db::CacheDb;
use crate::execution::runner::SandboxRunner;
use crate::execution::worker::WorkerPool;
use crate::store::hasher;
use crate::toolchain::{ResolvedToolchain, ToolchainPaths};

type PreciseKey = (String, BTreeMap<PathBuf, String>);

pub(super) struct ExecContext<'a> {
	pub(super) run_tests: bool,
	pub(super) discovery: bool,
	pub(super) record_proofs: bool,
	pub(super) force: bool,
	pub(super) store: &'a crate::store::Store,
	pub(super) registry: Option<&'a crate::cache::registry::Registry>,
	pub(super) dynamic: &'a std::collections::BTreeSet<String>,
	pub(super) workspace: PathBuf,
	pub(super) specs: &'a [ActionSpec],
	pub(super) cas: &'a Cas,
	pub(super) db: &'a CacheDb,
	pub(super) materialized: &'a crate::cache::materialized::Materialized,
	pub(super) runner: &'a SandboxRunner,
	pub(super) workers: &'a WorkerPool<'a>,
	pub(super) toolchains_paths: &'a ToolchainPaths,
	pub(super) toolchains: &'a BTreeMap<String, ResolvedToolchain>,
	pub(super) profile_fingerprint: String,
	pub(super) outcome: parking_lot::Mutex<BuildOutcome>,
	pub(super) progress: &'a crate::build::progress::Progress,
	pub(super) hash_cache: hasher::HashCache,
	pub(super) pinned_roots: Vec<PathBuf>,
	pub(super) proofs: parking_lot::Mutex<Vec<Option<crate::build::proof::ActionProof>>>,
}

impl ExecContext<'_> {
	pub(super) fn run(&self, index: usize) -> Result<(), ForgeDiagnostic> {
		let spec = &self.specs[index];
		if self.discovery && !self.dynamic.contains(&spec.component) {
			return Ok(());
		}
		let is_test_run = spec.is_test;
		if is_test_run && !self.run_tests {
			return Ok(());
		}

		self.progress.started(&spec.name);
		let action_started = Instant::now();
		let hash_inputs = depfile::hashed_inputs(&self.workspace, spec, &self.pinned_roots)?;
		let hash_started = Instant::now();
		let input_hashes = hasher::hash_inputs(&self.workspace, &hash_inputs, &self.hash_cache)
			.map_err(|e| ForgeDiagnostic::error(codes::inputs::MISSING_INPUT, format!("action `{}`: {e}", spec.name)))?;
		let hash_duration = hash_started.elapsed();
		if hash_duration.as_secs() >= 10 {
			eprintln!(
				"hashing `{}` took {:.1}s ({} inputs, {} execution deps)",
				spec.name,
				hash_duration.as_secs_f64(),
				spec.inputs.len(),
				spec.execution_deps.len()
			);
		}
		let key = compose_key(spec, &input_hashes, &self.profile_fingerprint, self.toolchains)?;
		let manifest = manifest_of(&input_hashes);
		self.db.record_action_inputs(&key, &manifest);

		if !self.force
			&& is_test_run
			&& let Some(verdict) = self.db.prior_test_verdict(&key)
			&& verdict == "PASSED"
		{
			self.outcome.lock().test_cache_hits += 1;
			let digests = self.cas.stored_output_digests(&key)?;
			self.record_proof(index, spec, &input_hashes, &key, &digests)?;
			self.progress
				.action_finished(&spec.name, true, Some(action_started.elapsed().as_millis()));
			return Ok(());
		}

		let mut cached = !self.force && !is_test_run && self.cas.contains(&key);
		if !cached
			&& !self.force
			&& !is_test_run
			&& let Some(registry) = self.registry
		{
			cached = registry.fetch(&key, self.store, self.cas)?;
		}
		if cached {
			let out_tuples: Vec<(PathBuf, forge_core::OutputKind)> =
				spec.outputs.iter().map(|o| (o.path.clone(), o.kind)).collect();
			let stale_files: Vec<(PathBuf, forge_core::OutputKind)> = out_tuples
				.iter()
				.filter(|(rel, kind)| {
					matches!(kind, forge_core::OutputKind::File)
						&& !self
							.materialized
							.confirm(&self.workspace, rel, &self.cas.action_path(&key).join(rel), &key)
				})
				.cloned()
				.collect();
			let stale_dirs: Vec<PathBuf> = out_tuples
				.iter()
				.filter(|(_, kind)| matches!(kind, forge_core::OutputKind::Directory))
				.map(|(rel, _)| rel.clone())
				.collect();
			let digests = if stale_files.is_empty() {
				Some(self.cas.stored_output_digests(&key)?)
			} else {
				self.cas.restore(&key, &stale_files, &self.workspace)?
			};

			if let Some(digests) = digests {
				for (rel, _) in &stale_files {
					self.materialized.record(&self.workspace, rel, &key);
				}
				for rel in &stale_dirs {
					self.materialized
						.sync_dir(&self.cas.action_path(&key), &self.workspace, rel, &key)?;
				}
				self.db.record_action(&key, &spec.component, &spec.name);
				self.db.mark_cache_hit(&key);
				self.outcome.lock().cache_hits += 1;
				self.record_proof(index, spec, &input_hashes, &key, &digests)?;
				self.progress
					.action_finished(&spec.name, true, Some(action_started.elapsed().as_millis()));
				return Ok(());
			}

			self.cas.evict(&key);
		}

		let sandbox = self.runner.prepare(&key, spec)?;
		let report = match &spec.worker {
			Some(binding) => self.workers.execute(spec, binding, &sandbox),
			None => self.runner.execute(spec, &sandbox, self.toolchains_paths),
		};

		if !report.success {
			if is_test_run {
				self.db.record_test(
					&key,
					&spec.component,
					"FAILED",
					report.duration.as_millis(),
					&report.stderr_tail,
				);
			}
			return Err(ForgeDiagnostic::error(
				codes::hermetic::HERMETIC_VIOLATION,
				format!("action `{}` failed", spec.name),
			)
			.with_help(format!(
				"command: {} {}\nworking directory: {}\nstdout:\n{}\nstderr:\n{}",
				self.toolchains_paths.expand(&spec.command),
				spec.args
					.iter()
					.map(|arg| self.toolchains_paths.expand(arg))
					.collect::<Vec<_>>()
					.join(" "),
				spec.workdir.as_deref().unwrap_or(Path::new(".")).display(),
				if report.stdout_tail.trim().is_empty() {
					"(empty)"
				} else {
					report.stdout_tail.trim()
				},
				if report.stderr_tail.trim().is_empty() {
					"(empty)"
				} else {
					report.stderr_tail.trim()
				},
			)));
		}

		if let Err(e) = self.runner.collect(spec, &sandbox) {
			return Err(e.with_help(format!(
				"action stderr:n{}",
				if report.stderr_tail.trim().is_empty() {
					"(empty)"
				} else {
					report.stderr_tail.trim()
				}
			)));
		}
		let out_tuples: Vec<(PathBuf, forge_core::OutputKind)> =
			spec.outputs.iter().map(|o| (o.path.clone(), o.kind)).collect();
		let digests = self.cas.store(&key, &out_tuples, &sandbox)?;
		let precise = self.precise_key(spec, &key, &sandbox)?;
		if let Some((precise_key, _)) = &precise {
			self.cas.alias(&key, precise_key)?;
		}
		self.runner.discard(&key);
		for (rel, kind) in &out_tuples {
			if matches!(kind, forge_core::OutputKind::File) {
				self.materialized.record(&self.workspace, rel, &key);
				if let Some((precise_key, _)) = &precise {
					self.materialized.record(&self.workspace, rel, precise_key);
				}
			}
		}

		self.db.record_action(&key, &spec.component, &spec.name);
		self.db.record_duration(&key, report.duration.as_millis());
		if is_test_run {
			self.db.record_test(
				&key,
				&spec.component,
				"PASSED",
				report.duration.as_millis(),
				&report.stderr_tail,
			);
		}
		{
			let mut outcome = self.outcome.lock();
			outcome.executed += 1;
		}
		let (proof_key, proof_hashes) = match &precise {
			Some((precise_key, hashes)) => {
				self.db.record_action(precise_key, &spec.component, &spec.name);
				self.db.record_action_inputs(precise_key, &manifest_of(hashes));

				(precise_key.as_str(), hashes)
			}
			None => (key.as_str(), &input_hashes),
		};
		self.record_proof(index, spec, proof_hashes, proof_key, &digests)?;
		self.progress
			.action_finished(&spec.name, false, Some(action_started.elapsed().as_millis()));
		Ok(())
	}

	fn precise_key(&self, spec: &ActionSpec, key: &str, sandbox: &Path) -> Result<Option<PreciseKey>, ForgeDiagnostic> {
		let Some(depfile) = &spec.depfile else {
			return Ok(None);
		};
		let Ok(Some(listed)) = depfile::listed_inputs(&self.workspace, &sandbox.join(depfile), &self.pinned_roots) else {
			return Ok(None);
		};

		let mut precise: std::collections::BTreeSet<PathBuf> =
			spec.inputs.iter().chain(&spec.execution_deps).cloned().collect();
		precise.extend(listed);
		let precise: Vec<PathBuf> = precise.into_iter().collect();
		let hashes = hasher::hash_inputs(&self.workspace, &precise, &self.hash_cache)
			.map_err(|e| ForgeDiagnostic::error(codes::inputs::MISSING_INPUT, format!("action `{}`: {e}", spec.name)))?;
		let precise_key = compose_key(spec, &hashes, &self.profile_fingerprint, self.toolchains)?;

		Ok((precise_key != key).then_some((precise_key, hashes)))
	}

	fn record_proof(
		&self,
		index: usize,
		spec: &ActionSpec,
		input_hashes: &BTreeMap<PathBuf, String>,
		key: &str,
		output_digests: &[(String, String)],
	) -> Result<(), ForgeDiagnostic> {
		if !self.record_proofs || spec.is_test {
			return Ok(());
		}
		let proof = crate::build::proof::ActionProof {
			action: spec.name.clone(),
			component: spec.component.clone(),
			key: key.to_string(),
			toolchain: spec.toolchain_id.clone(),
			inputs: input_hashes
				.iter()
				.map(|(path, hash)| (path.to_string_lossy().into_owned(), hash.clone()))
				.collect(),
			outputs: output_digests.to_vec(),
		};
		self.proofs.lock()[index] = Some(proof);
		Ok(())
	}
}

fn manifest_of(hashes: &BTreeMap<PathBuf, String>) -> Vec<(String, String)> {
	hashes
		.iter()
		.map(|(path, hash)| (path.to_string_lossy().into_owned(), hash.clone()))
		.collect()
}
