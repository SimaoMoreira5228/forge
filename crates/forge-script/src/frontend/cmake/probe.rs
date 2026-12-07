use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_cmake::{ProbeLanguage, ProbeOutcome, ProbeRequest, ProbeRunner};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug)]
pub struct HostProbeRunner {
	c_compiler: String,
	cxx_compiler: String,
}

impl HostProbeRunner {
	pub fn new(c_compiler: String, cxx_compiler: String) -> Self {
		Self {
			c_compiler,
			cxx_compiler,
		}
	}

	fn scratch_directory() -> std::io::Result<PathBuf> {
		let index = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
		let directory = std::env::temp_dir().join(format!("forge-cmake-probe-{}-{index}", std::process::id()));
		std::fs::create_dir_all(&directory)?;
		Ok(directory)
	}
}

impl ProbeRunner for HostProbeRunner {
	fn probe(&self, request: &ProbeRequest) -> std::io::Result<ProbeOutcome> {
		let directory = Self::scratch_directory()?;
		let (compiler, extension) = match request.language {
			ProbeLanguage::C => (&self.c_compiler, "c"),
			ProbeLanguage::Cxx => (&self.cxx_compiler, "cpp"),
		};
		let source = directory.join(format!("probe.{extension}"));
		let executable = directory.join("probe.out");
		std::fs::write(&source, &request.source)?;

		let mut command = Command::new(compiler);
		command.args(&request.flags);
		for definition in &request.definitions {
			command.arg(format!("-D{definition}"));
		}
		for include in &request.include_dirs {
			command.arg(format!("-I{include}"));
		}
		command.arg(&source).arg("-o").arg(&executable);
		for library in &request.libraries {
			match library.starts_with('-') || library.contains('/') {
				true => command.arg(library),
				false => command.arg(format!("-l{library}")),
			};
		}

		let built = command.output()?;
		let compiled = built.status.success();
		let mut compile_output = String::from_utf8_lossy(&built.stdout).into_owned();
		compile_output.push_str(&String::from_utf8_lossy(&built.stderr));
		let mut outcome = ProbeOutcome {
			compiled,
			ran: false,
			output: String::new(),
			compile_output,
		};
		if compiled && request.run {
			let result = Command::new(&executable).output()?;
			outcome.ran = result.status.success();
			outcome.output = String::from_utf8_lossy(&result.stdout).into_owned();
		}

		let _ = std::fs::remove_dir_all(&directory);
		Ok(outcome)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn runner() -> HostProbeRunner {
		HostProbeRunner::new("cc".to_string(), "c++".to_string())
	}

	fn request(source: &str, run: bool) -> ProbeRequest {
		ProbeRequest {
			language: ProbeLanguage::C,
			source: source.to_string(),
			flags: Vec::new(),
			definitions: Vec::new(),
			include_dirs: Vec::new(),
			libraries: Vec::new(),
			run,
		}
	}

	fn have_compiler() -> bool {
		Command::new("cc")
			.arg("--version")
			.output()
			.is_ok_and(|out| out.status.success())
	}

	#[test]
	fn compiling_and_running_a_probe_reports_each_stage() {
		if !have_compiler() {
			return;
		}
		let good = runner()
			.probe(&request(
				"#include <stdio.h>\nint main(void){printf(\"7\");return 0;}\n",
				true,
			))
			.unwrap();
		assert!(good.compiled && good.ran);
		assert_eq!(good.output, "7");

		let broken = runner()
			.probe(&request("int main(void){ return missing; }\n", false))
			.unwrap();
		assert!(!broken.compiled);

		let failing = runner().probe(&request("int main(void){ return 3; }\n", true)).unwrap();
		assert!(failing.compiled && !failing.ran);
	}

	#[test]
	fn compile_errors_are_captured_for_probes_that_read_them() {
		if !have_compiler() {
			return;
		}
		let result = runner().probe(&request("#error archfound x86_64\n", false)).unwrap();
		assert!(!result.compiled);
		assert!(
			result.compile_output.contains("archfound x86_64"),
			"{}",
			result.compile_output
		);
	}

	#[test]
	fn definitions_and_libraries_reach_the_compiler() {
		if !have_compiler() {
			return;
		}
		let mut probe = request("int main(void){ return WANTED; }\n", false);
		probe.definitions.push("WANTED=0".to_string());
		probe.libraries.push("m".to_string());
		assert!(runner().probe(&probe).unwrap().compiled);
	}
}
