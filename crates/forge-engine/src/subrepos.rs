use std::path::{Path, PathBuf};

use forge_diagnostics::ForgeDiagnostic;
use forge_script::Subrepo;
use forge_script::discovery::SubrepoRoot;
use forge_script::host::ArchiveFetcher;

use crate::store::Store;
use crate::store::archives::StoreArchives;

const MARKER: &str = ".forge-source";

pub fn materialize(
	workspace: &Path,
	subrepos: &std::collections::BTreeMap<String, Subrepo>,
	offline: bool,
) -> Result<Vec<SubrepoRoot>, ForgeDiagnostic> {
	let fetcher = StoreArchives::new(Store::open(), offline);
	materialize_with(workspace, subrepos, &fetcher)
}

pub fn materialize_with(
	workspace: &Path,
	subrepos: &std::collections::BTreeMap<String, Subrepo>,
	fetcher: &dyn ArchiveFetcher,
) -> Result<Vec<SubrepoRoot>, ForgeDiagnostic> {
	let mut roots = Vec::with_capacity(subrepos.len());

	for subrepo in subrepos.values() {
		let root = match &subrepo.source {
			forge_script::SubrepoSource::Path { path } => {
				let root = absolute(workspace, path);
				if !root.is_dir() {
					return Err(ForgeDiagnostic::error(
						107,
						format!("subrepo `{}` path {} is not a directory", subrepo.name, root.display()),
					));
				}
				if !root.starts_with(workspace) {
					return Err(ForgeDiagnostic::error(
						107,
						format!("subrepo `{}` path {} leaves the workspace", subrepo.name, root.display()),
					)
					.with_help("path subrepos must live inside the workspace; use a pinned url+sha256 otherwise"));
				}
				root
			}
			forge_script::SubrepoSource::Archive { url, sha256 } => {
				let base = workspace.join("forge-out/subrepos").join(&subrepo.name);
				let marker = base.join(MARKER);

				let current = std::fs::read_to_string(&marker).ok();
				if current.as_deref() != Some(sha256.as_str()) {
					let _ = std::fs::remove_dir_all(&base);
					std::fs::create_dir_all(&base).map_err(|error| ForgeDiagnostic::io(&base, error))?;

					let archive = fetcher.fetch(url, sha256)?;
					fetcher.extract(&archive, &base)?;

					std::fs::write(&marker, sha256).map_err(|error| ForgeDiagnostic::io(&marker, error))?;
				}
				base
			}
		};

		let root = match &subrepo.source_dir {
			Some(directory) => root.join(directory),
			None => root,
		};
		if !root.is_dir() {
			return Err(ForgeDiagnostic::error(
				107,
				format!(
					"subrepo `{}` resolved to {}, which is not a directory",
					subrepo.name,
					root.display()
				),
			));
		}

		roots.push(SubrepoRoot {
			name: subrepo.name.clone(),
			root,
			frontends: subrepo.frontends.clone().unwrap_or_default(),
			discover: subrepo.discover,
		});
	}

	roots.sort_by(|left, right| left.name.cmp(&right.name));
	Ok(roots)
}

fn absolute(workspace: &Path, path: &Path) -> PathBuf {
	if path.is_absolute() {
		path.to_path_buf()
	} else {
		workspace.join(path)
	}
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;

	use forge_script::SubrepoSource;

	use super::*;

	struct FakeArchives;

	impl ArchiveFetcher for FakeArchives {
		fn fetch(&self, _url: &str, _sha256: &str) -> Result<PathBuf, ForgeDiagnostic> {
			Ok(PathBuf::from("/fake/archive.tar.gz"))
		}

		fn extract(&self, _archive: &Path, destination: &Path) -> Result<(), ForgeDiagnostic> {
			std::fs::create_dir_all(destination.join("inner")).unwrap();
			std::fs::write(destination.join("inner/marker"), b"ok").unwrap();
			Ok(())
		}
	}

	#[test]
	fn archived_subrepos_are_extracted_once_and_source_dir_is_applied() {
		let workspace = std::env::temp_dir().join(format!("forge-subrepo-archive-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&workspace);
		std::fs::create_dir_all(&workspace).unwrap();

		let mut subrepos = BTreeMap::new();
		subrepos.insert(
			"codec".to_string(),
			Subrepo {
				name: "codec".to_string(),
				source: SubrepoSource::Archive {
					url: "https://example.invalid/codec.tar.gz".to_string(),
					sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
				},
				source_dir: Some("inner".to_string()),
				frontends: None,
				discover: true,
			},
		);

		let roots = materialize_with(&workspace, &subrepos, &FakeArchives).unwrap();
		assert_eq!(roots.len(), 1);
		assert!(roots[0].root.join("marker").is_file());

		let marker = workspace.join("forge-out/subrepos/codec/.forge-source");
		assert_eq!(
			std::fs::read_to_string(&marker).unwrap(),
			"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
		);

		let roots = materialize_with(&workspace, &subrepos, &FakeArchives).unwrap();
		assert!(roots[0].root.join("marker").is_file());

		std::fs::remove_dir_all(workspace).unwrap();
	}
}
