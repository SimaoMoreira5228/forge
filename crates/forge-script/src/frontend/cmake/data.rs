use std::path::Path;

pub fn expand(workspace: &Path, entry: &str) -> Vec<String> {
	let mut files = Vec::new();
	let mut pending = vec![entry.trim_end_matches('/').to_string()];
	while let Some(current) = pending.pop() {
		let path = workspace.join(&current);
		if path.is_file() {
			files.push(current);
			continue;
		}

		let Ok(entries) = std::fs::read_dir(&path) else {
			continue;
		};
		for child in entries.flatten() {
			let name = child.file_name().to_string_lossy().into_owned();
			if name.starts_with('.') || name == "forge-out" {
				continue;
			}
			pending.push(format!("{current}/{name}"));
		}
	}
	files.sort();
	files
}
