pub mod db;
pub mod materialized;
pub mod registry;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use forge_core::OutputKind;
use forge_diagnostics::{ForgeDiagnostic, codes};

use crate::store::hasher;

static STORE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct Cas {
	root: PathBuf,
}

impl Cas {
	pub fn open() -> Self {
		Self {
			root: crate::store::Store::open().actions(),
		}
	}

	fn action_dir(&self, cache_key: &str) -> PathBuf {
		self.root.join(cache_key)
	}

	pub fn at(root: impl Into<PathBuf>) -> Self {
		Self { root: root.into() }
	}

	pub(crate) fn action_path(&self, cache_key: &str) -> PathBuf {
		self.action_dir(cache_key)
	}

	pub fn contains(&self, cache_key: &str) -> bool {
		self.action_dir(cache_key).join("manifest.json").exists()
	}

	pub fn published_kind(&self, cache_key: &str, path: &Path) -> Option<OutputKind> {
		let target = self.action_dir(cache_key).join(path);
		if target.is_dir() {
			Some(OutputKind::Directory)
		} else if target.is_file() {
			Some(OutputKind::File)
		} else {
			None
		}
	}

	pub fn restore(
		&self,
		cache_key: &str,
		outputs: &[(std::path::PathBuf, OutputKind)],
		workspace: &Path,
	) -> Result<Option<Vec<(String, String)>>, ForgeDiagnostic> {
		let dir = self.action_dir(cache_key);
		let expected: BTreeMap<String, String> = self.stored_output_digests(cache_key)?.into_iter().collect();

		for (rel, kind) in outputs {
			let src = dir.join(rel);
			let dst = workspace.join(rel);
			let actual = match kind {
				OutputKind::File => {
					crate::store::publish::publish_file(&src, &dst).map_err(|e| ForgeDiagnostic::io(&dst, e))?;
					hasher::hex(&hasher::hash_file(&dst).map_err(|e| ForgeDiagnostic::io(&dst, e))?)
				}
				OutputKind::Directory => {
					crate::store::publish::publish_tree(&src, &dst).map_err(|e| ForgeDiagnostic::io(&dst, e))?;
					String::new()
				}
			};

			if let Some(want) = expected.get(&rel.to_string_lossy().into_owned())
				&& !actual.is_empty()
				&& &actual != want
			{
				let _ = fs::remove_dir_all(&dir);
				return Ok(None);
			}
		}

		touch_last_accessed(&dir);
		Ok(Some(self.stored_output_digests(cache_key)?))
	}

	pub fn verify(&self, cache_key: &str) -> Result<Vec<String>, ForgeDiagnostic> {
		let dir = self.action_dir(cache_key);
		let manifest = self.stored_output_digests(cache_key)?;
		let mut mismatches = Vec::new();

		for (rel, expected) in manifest {
			let path = dir.join(&rel);
			let actual = if path.is_dir() {
				hash_tree(&path)?
			} else if path.is_file() {
				hasher::hex(&hasher::hash_file(&path).map_err(|e| ForgeDiagnostic::io(&path, e))?)
			} else {
				mismatches.push(format!("{rel}: missing"));
				continue;
			};

			if actual != expected {
				mismatches.push(format!("{rel}: expected {expected}, found {actual}"));
			}
		}

		Ok(mismatches)
	}

	pub fn verify_all(&self) -> Result<Vec<(String, Vec<String>)>, ForgeDiagnostic> {
		let mut corrupt = Vec::new();
		if !self.root.is_dir() {
			return Ok(corrupt);
		}

		for entry in fs::read_dir(&self.root)
			.map_err(|e| ForgeDiagnostic::io(&self.root, e))?
			.flatten()
		{
			if !entry.file_type().map_err(|e| ForgeDiagnostic::io(&entry.path(), e))?.is_dir() {
				continue;
			}
			let key = entry.file_name().to_string_lossy().into_owned();
			if !entry.path().join("manifest.json").is_file() {
				continue;
			}
			let mismatches = match self.verify(&key) {
				Ok(mismatches) => mismatches,
				Err(error) => vec![format!("unreadable manifest: {error}")],
			};
			if !mismatches.is_empty() {
				corrupt.push((key, mismatches));
			}
		}

		Ok(corrupt)
	}

	pub fn evict(&self, cache_key: &str) {
		let _ = fs::remove_dir_all(self.action_dir(cache_key));
	}

	pub fn stored_output_digests(&self, cache_key: &str) -> Result<Vec<(String, String)>, ForgeDiagnostic> {
		let bytes = fs::read(self.action_dir(cache_key).join("manifest.json"))
			.map_err(|e| ForgeDiagnostic::io(&self.action_dir(cache_key).join("manifest.json"), e))?;
		let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| {
			ForgeDiagnostic::error(
				codes::hermetic::HERMETIC_VIOLATION,
				format!("action {cache_key} has no readable output manifest: {e}"),
			)
		})?;
		Ok(manifest
			.outputs
			.into_iter()
			.map(|output| (output.path, output.hash))
			.collect())
	}

	pub fn store(
		&self,
		cache_key: &str,
		outputs: &[(PathBuf, OutputKind)],
		sandbox: &Path,
	) -> Result<Vec<(String, String)>, ForgeDiagnostic> {
		let dir = self.action_dir(cache_key);
		let sequence = STORE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
		let temporary = dir.with_extension(format!("store-{}-{sequence}", std::process::id()));
		let _ = fs::remove_dir_all(&temporary);
		fs::create_dir_all(&temporary).map_err(|e| ForgeDiagnostic::io(&temporary, e))?;
		let mut recorded = Vec::with_capacity(outputs.len());
		for (rel, kind) in outputs {
			let src = sandbox.join(rel);
			let dst = temporary.join(rel);
			let hash = match kind {
				OutputKind::File => hasher::hex(&link_or_copy_file(&src, &dst)?),
				OutputKind::Directory => link_or_copy_tree(&src, &dst)?,
			};
			recorded.push(StoredOutput {
				path: rel.to_string_lossy().into_owned(),
				hash,
			});
		}
		let manifest = Manifest { outputs: recorded };
		let bytes = serde_json::to_vec(&manifest)
			.map_err(|e| ForgeDiagnostic::error(codes::hermetic::HERMETIC_VIOLATION, format!("manifest encode: {e}")))?;
		std::fs::write(temporary.join("manifest.json"), bytes)
			.map_err(|e| ForgeDiagnostic::io(&temporary.join("manifest.json"), e))?;

		if dir.exists() {
			fs::remove_dir_all(&dir).map_err(|e| ForgeDiagnostic::io(&dir, e))?;
		}
		if let Some(parent) = dir.parent() {
			fs::create_dir_all(parent).map_err(|e| ForgeDiagnostic::io(parent, e))?;
		}
		fs::rename(&temporary, &dir).map_err(|e| ForgeDiagnostic::io(&dir, e))?;
		touch_last_accessed(&dir);
		Ok(manifest
			.outputs
			.into_iter()
			.map(|output| (output.path, output.hash))
			.collect())
	}

	pub fn alias(&self, from_key: &str, to_key: &str) -> Result<(), ForgeDiagnostic> {
		let from = self.action_dir(from_key);
		let to = self.action_dir(to_key);
		if to.join("manifest.json").exists() {
			return Ok(());
		}

		let temporary = to.with_extension(format!("alias-{}", std::process::id()));
		let _ = fs::remove_dir_all(&temporary);
		link_tree(&from, &temporary)?;
		if let Some(parent) = to.parent() {
			fs::create_dir_all(parent).map_err(|e| ForgeDiagnostic::io(parent, e))?;
		}
		match fs::rename(&temporary, &to) {
			Ok(()) => Ok(()),
			Err(_) if to.join("manifest.json").exists() => {
				let _ = fs::remove_dir_all(&temporary);

				Ok(())
			}
			Err(e) => Err(ForgeDiagnostic::io(&to, e)),
		}
	}

	pub fn gc(&self, max_bytes: u64) -> Result<u64, ForgeDiagnostic> {
		let store = crate::store::Store::open();
		let _lease = store.lock("lease")?;
		let _publication = store.lock("store")?;
		let actions = self.root.clone();
		if !actions.exists() {
			return Ok(0);
		}
		let mut entries: Vec<(PathBuf, u64, u64)> = Vec::new();
		for entry in fs::read_dir(&actions)
			.map_err(|e| ForgeDiagnostic::io(&actions, e))?
			.flatten()
		{
			let path = entry.path();
			let size = dir_size(&path)?;
			let accessed = fs::metadata(path.join(".accessed"))
				.and_then(|m| m.modified())
				.ok()
				.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
				.map(|d| d.as_secs())
				.unwrap_or(0);
			entries.push((path, size, accessed));
		}
		entries.sort_by_key(|(_, _, accessed)| *accessed);
		let total: u64 = entries.iter().map(|(_, s, _)| s).sum();
		let mut removed = 0u64;
		let mut running = total;
		for (path, size, _) in entries {
			if running <= max_bytes {
				break;
			}
			if fs::remove_dir_all(&path).is_ok() {
				running -= size;
				removed += size;
			}
		}
		Ok(removed)
	}

	pub fn wipe(&self) -> Result<(), ForgeDiagnostic> {
		let dir = self.root.clone();
		if dir.exists() {
			fs::remove_dir_all(&dir).map_err(|e| ForgeDiagnostic::io(&dir, e))?;
		}
		Ok(())
	}
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Manifest {
	outputs: Vec<StoredOutput>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredOutput {
	path: String,
	hash: String,
}

fn link_or_copy_file(from: &Path, to: &Path) -> Result<[u8; 32], ForgeDiagnostic> {
	if to.exists() {
		fs::remove_file(to).map_err(|e| ForgeDiagnostic::io(to, e))?;
	}

	if let Some(parent) = to.parent() {
		fs::create_dir_all(parent).map_err(|e| ForgeDiagnostic::io(parent, e))?;
	}

	if fs::hard_link(from, to).is_ok() {
		return hasher::hash_file(to).map_err(|e| ForgeDiagnostic::io(to, e));
	}

	copy_file(from, to)
}

fn link_or_copy_tree(from: &Path, to: &Path) -> Result<String, ForgeDiagnostic> {
	if !from.is_dir() {
		return Err(ForgeDiagnostic::error(
			codes::hermetic::HERMETIC_VIOLATION,
			format!("expected output directory `{}` was not produced", from.display()),
		));
	}

	fs::create_dir_all(to).map_err(|e| ForgeDiagnostic::io(to, e))?;

	let mut hasher = blake3::Hasher::new();
	for file in files_under(from) {
		let relative = file.strip_prefix(from).unwrap_or(&file);
		hasher.update(relative.to_string_lossy().as_bytes());
		hasher.update(&[0]);
		hasher.update(&link_or_copy_file(&file, &to.join(relative))?);
	}

	Ok(hasher::hex(hasher.finalize().as_bytes()))
}

fn hash_tree(root: &Path) -> Result<String, ForgeDiagnostic> {
	let mut hasher = blake3::Hasher::new();
	for file in files_under(root) {
		let relative = file.strip_prefix(root).unwrap_or(&file);
		let hash = hasher::hash_file(&file).map_err(|e| ForgeDiagnostic::io(&file, e))?;
		hasher.update(relative.to_string_lossy().as_bytes());
		hasher.update(&[0]);
		hasher.update(&hash);
	}
	Ok(hasher::hex(hasher.finalize().as_bytes()))
}

fn files_under(root: &Path) -> Vec<PathBuf> {
	let mut files: Vec<PathBuf> = walkdir::WalkDir::new(root)
		.into_iter()
		.filter_map(Result::ok)
		.filter(|entry| entry.file_type().is_file())
		.map(|entry| entry.path().to_path_buf())
		.collect();
	files.sort();
	files
}

fn copy_file(from: &Path, to: &Path) -> Result<[u8; 32], ForgeDiagnostic> {
	if !from.exists() {
		return Err(ForgeDiagnostic::error(
			codes::hermetic::HERMETIC_VIOLATION,
			format!("expected output `{}` was not produced", from.display()),
		));
	}

	if let Some(parent) = to.parent() {
		fs::create_dir_all(parent).map_err(|e| ForgeDiagnostic::io(parent, e))?;
	}

	let mut reader = fs::File::open(from).map_err(|e| ForgeDiagnostic::io(from, e))?;
	let mut writer = fs::File::create(to).map_err(|e| ForgeDiagnostic::io(to, e))?;
	let mut hasher = blake3::Hasher::new();
	let mut buffer = vec![0u8; 128 * 1024];

	loop {
		let read = std::io::Read::read(&mut reader, &mut buffer).map_err(|e| ForgeDiagnostic::io(from, e))?;
		if read == 0 {
			break;
		}

		hasher.update(&buffer[..read]);
		std::io::Write::write_all(&mut writer, &buffer[..read]).map_err(|e| ForgeDiagnostic::io(to, e))?;
	}

	drop(writer);

	let mode = reader.metadata().map_err(|e| ForgeDiagnostic::io(from, e))?.permissions();
	fs::set_permissions(to, mode).map_err(|e| ForgeDiagnostic::io(to, e))?;

	Ok(*hasher.finalize().as_bytes())
}

fn link_tree(from: &Path, to: &Path) -> Result<(), ForgeDiagnostic> {
	let entries = walkdir::WalkDir::new(from).into_iter().filter_map(Result::ok);

	for entry in entries {
		let relative = entry.path().strip_prefix(from).unwrap_or(entry.path());
		let target = to.join(relative);

		if entry.file_type().is_dir() {
			fs::create_dir_all(&target).map_err(|e| ForgeDiagnostic::io(&target, e))?;
		} else if fs::hard_link(entry.path(), &target).is_err() {
			fs::copy(entry.path(), &target).map_err(|e| ForgeDiagnostic::io(&target, e))?;
		}
	}

	Ok(())
}

fn touch_last_accessed(dir: &Path) {
	let marker = dir.join(".accessed");
	let _ = fs::File::create(&marker);
}

fn dir_size(dir: &Path) -> Result<u64, ForgeDiagnostic> {
	let mut total = 0;
	for entry in walkdir::WalkDir::new(dir) {
		let entry =
			entry.map_err(|e| ForgeDiagnostic::error(codes::hermetic::HERMETIC_VIOLATION, format!("walk failed: {e}")))?;
		if entry.file_type().is_file() {
			total += entry.metadata().map(|m| m.len()).unwrap_or(0);
		}
	}
	Ok(total)
}

pub fn digest_of(bytes: &[u8]) -> String {
	hasher::hex(blake3::hash(bytes).as_bytes())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn scratch(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("forge-cas-{name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		fs::create_dir_all(&dir).unwrap();
		dir
	}

	fn outputs() -> Vec<(PathBuf, OutputKind)> {
		vec![(PathBuf::from("out.txt"), OutputKind::File)]
	}

	#[test]
	fn stored_outputs_verify_clean_and_atomically() {
		let dir = scratch("clean");
		let cas = Cas::at(dir.join("cas"));
		let sandbox = dir.join("sandbox");
		fs::create_dir_all(&sandbox).unwrap();
		fs::write(sandbox.join("out.txt"), b"hello").unwrap();

		cas.store("key", &outputs(), &sandbox).unwrap();

		assert!(cas.contains("key"));
		assert!(cas.verify("key").unwrap().is_empty());
		assert_eq!(
			fs::read_dir(cas.root.clone()).unwrap().count(),
			1,
			"a store must not leave temporary directories behind"
		);

		fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn verification_reports_corrupted_outputs() {
		let dir = scratch("corrupt");
		let cas = Cas::at(dir.join("cas"));
		let sandbox = dir.join("sandbox");
		fs::create_dir_all(&sandbox).unwrap();
		fs::write(sandbox.join("out.txt"), b"hello").unwrap();
		cas.store("key", &outputs(), &sandbox).unwrap();

		fs::write(cas.action_path("key").join("out.txt"), b"corrupt").unwrap();

		let mismatches = cas.verify("key").unwrap();
		assert_eq!(mismatches.len(), 1);
		assert!(mismatches[0].contains("out.txt"));
		assert!(mismatches[0].contains("expected"));

		fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn corrupt_restores_are_misses_and_evict_the_entry() {
		let dir = scratch("restore");
		let cas = Cas::at(dir.join("cas"));
		let sandbox = dir.join("sandbox");
		fs::create_dir_all(&sandbox).unwrap();
		fs::write(sandbox.join("out.txt"), b"hello").unwrap();
		cas.store("key", &outputs(), &sandbox).unwrap();
		fs::write(cas.action_path("key").join("out.txt"), b"corrupt").unwrap();

		let workspace = dir.join("workspace");
		fs::create_dir_all(&workspace).unwrap();
		let restored = cas.restore("key", &outputs(), &workspace).unwrap();

		assert!(restored.is_none());
		assert!(!cas.contains("key"));

		fs::remove_dir_all(dir).unwrap();
	}
}
