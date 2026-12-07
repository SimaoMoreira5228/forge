use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_cmake::{Downloader, Environment, evaluate};

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Debug, Default)]
struct FakeDownloader {
	downloads: AtomicUsize,
	scratch: PathBuf,
}

impl Downloader for FakeDownloader {
	fn download(&self, _url: &str, _sha256: &str) -> Result<PathBuf, String> {
		self.downloads.fetch_add(1, Ordering::SeqCst);
		let archive = self.scratch.join("archive.bin");
		std::fs::write(&archive, "payload").map_err(|error| error.to_string())?;
		Ok(archive)
	}

	fn extract(&self, _archive: &Path, destination: &Path) -> Result<(), String> {
		let top = destination.join("pkg-1.0");
		std::fs::create_dir_all(&top).map_err(|error| error.to_string())?;
		std::fs::write(top.join("CMakeLists.txt"), "add_library(pkgcore STATIC lib.c)\n")
			.map_err(|error| error.to_string())?;
		std::fs::write(top.join("lib.c"), "int pkg;\n").map_err(|error| error.to_string())
	}
}

struct Tree {
	root: PathBuf,
}

impl Tree {
	fn new(name: &str, cmake: &str) -> Self {
		let root = std::env::temp_dir().join(format!("forge-cmake-fetch-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(&root).unwrap();
		std::fs::write(root.join("CMakeLists.txt"), cmake).unwrap();
		Self { root }
	}

	fn environment(&self) -> (Environment, Arc<FakeDownloader>) {
		let downloader = Arc::new(FakeDownloader {
			downloads: AtomicUsize::new(0),
			scratch: self.root.clone(),
		});
		let mut environment = Environment::new(&self.root);
		environment.downloader = Some(downloader.clone());
		(environment, downloader)
	}
}

impl Drop for Tree {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.root);
	}
}

fn declare(hash_clause: &str) -> String {
	format!(
		"include(FetchContent)\nproject(f LANGUAGES C)\nFetchContent_Declare(pkg URL https://example.invalid/pkg.tar.gz {hash_clause})\nFetchContent_MakeAvailable(pkg)\n"
	)
}

#[test]
fn pinned_urls_are_downloaded_extracted_and_evaluated() {
	let tree = Tree::new("pinned", &declare(&format!("URL_HASH SHA256={HASH}")));
	let (environment, downloader) = tree.environment();

	let project = evaluate(&environment).unwrap();
	let target = project.target("pkgcore").expect("the fetched project defines its targets");
	assert_eq!(target.sources, vec!["forge-out/cmake/_deps/pkg-src/lib.c"]);
	assert_eq!(downloader.downloads.load(Ordering::SeqCst), 1);
}

#[test]
fn a_populated_source_tree_is_not_downloaded_again() {
	let tree = Tree::new("cached", &declare(&format!("URL_HASH SHA256={HASH}")));
	let (environment, downloader) = tree.environment();

	evaluate(&environment).unwrap();
	evaluate(&environment).unwrap();
	assert_eq!(downloader.downloads.load(Ordering::SeqCst), 1);
}

#[test]
fn unpinned_urls_are_refused_with_the_fix() {
	let tree = Tree::new("unpinned", &declare(""));
	let (environment, _) = tree.environment();

	let error = evaluate(&environment).unwrap_err();
	assert!(error.message.contains("no pinned source"), "{}", error.message);
	assert!(error.help.unwrap().contains("URL_HASH SHA256"));
}

#[test]
fn configured_directories_take_precedence_over_downloads() {
	let tree = Tree::new("mapped", &declare(&format!("URL_HASH SHA256={HASH}")));
	std::fs::create_dir_all(tree.root.join("vendor/pkg")).unwrap();
	std::fs::write(tree.root.join("vendor/pkg/CMakeLists.txt"), "add_library(local STATIC l.c)\n").unwrap();
	let (mut environment, downloader) = tree.environment();
	environment.fetch.insert("pkg".to_string(), "vendor/pkg".to_string());

	let project = evaluate(&environment).unwrap();
	assert!(project.target("local").is_some());
	assert_eq!(downloader.downloads.load(Ordering::SeqCst), 0);
}

#[test]
fn file_download_requires_a_hash_and_lands_in_the_build_directory() {
	let tree = Tree::new(
		"file-download",
		&format!(
			"project(d LANGUAGES C)\nfile(DOWNLOAD https://example.invalid/a.bin ${{CMAKE_BINARY_DIR}}/a.bin EXPECTED_HASH SHA256={HASH})\nfile(ARCHIVE_EXTRACT INPUT ${{CMAKE_BINARY_DIR}}/a.bin DESTINATION ${{CMAKE_BINARY_DIR}}/out)\nadd_subdirectory(${{CMAKE_BINARY_DIR}}/out/pkg-1.0 pkgbuild)\n"
		),
	);
	let (environment, _) = tree.environment();

	let project = evaluate(&environment).unwrap();
	assert!(project.target("pkgcore").is_some());
	assert!(tree.root.join("forge-out/cmake/a.bin").is_file());

	let tree = Tree::new(
		"file-unpinned",
		"project(d LANGUAGES C)\nfile(DOWNLOAD https://example.invalid/a.bin ${CMAKE_BINARY_DIR}/a.bin)\n",
	);
	let (environment, _) = tree.environment();
	let error = evaluate(&environment).unwrap_err();
	assert!(error.message.contains("is not pinned"), "{}", error.message);
}

#[test]
fn downloads_are_unavailable_without_a_downloader() {
	let tree = Tree::new("offline", &declare(&format!("URL_HASH SHA256={HASH}")));

	let error = evaluate(&Environment::new(&tree.root)).unwrap_err();
	assert!(error.message.contains("needs to download"), "{}", error.message);
	assert!(error.help.unwrap().contains("[frontend.cmake.fetch]"));
}
