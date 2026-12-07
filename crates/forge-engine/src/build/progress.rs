use std::fmt;
use std::io::IsTerminal;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use super::planner::ActionDag;

pub struct Progress {
	total: usize,
	current: AtomicUsize,
	profile: String,
	start: Instant,
	output: Mutex<()>,
	interactive: bool,
}

impl Progress {
	pub fn new(total: usize, profile: &str) -> Self {
		Self {
			total,
			current: AtomicUsize::new(0),
			profile: profile.to_string(),
			start: Instant::now(),
			output: Mutex::new(()),
			interactive: std::io::stderr().is_terminal(),
		}
	}

	pub fn set_total(&mut self, total: usize) {
		self.total = total;
	}

	pub fn phase(&self, message: &str) {
		self.print(format_args!("\x1b[2m{message}\x1b[0m"));
	}

	pub fn started(&self, name: &str) {
		self.print(format_args!(
			"\x1b[32m Compiling\x1b[0m {name} \x1b[2m({})\x1b[0m",
			self.profile
		));
	}

	pub fn action_finished(&self, name: &str, cached: bool, duration_ms: Option<u128>) {
		let n = self.current.fetch_add(1, Ordering::SeqCst) + 1;
		let status = if cached { "Fresh" } else { "Finished" };
		let color = if cached { "\x1b[33m" } else { "\x1b[32m" };
		let reset = "\x1b[0m";
		let dim = "\x1b[2m";
		let duration = duration_ms
			.map(|ms| format!(" in {:.2}s", ms as f64 / 1000.0))
			.unwrap_or_default();
		self.print(format_args!(
			"{color} {status:<8}{reset} [{n:>3}/{total}] {name}{duration} {dim}({profile}){reset}",
			total = self.total,
			profile = self.profile
		));
	}

	pub fn header(&self, version: &str) {
		self.print(format_args!("\x1b[1mForge\x1b[0m {version}"));
	}

	pub fn analyzing(&self, count: usize) {
		self.print(format_args!("\x1b[2mAnalyzing {count} packages...\x1b[0m"));
	}

	pub fn planned(&self, count: usize) {
		self.print(format_args!("\x1b[2m  Found {count} actions\x1b[0m"));
	}

	pub fn finished(&self, executed: usize, cached: usize) {
		let elapsed = self.start.elapsed().as_secs_f64();
		self.print(format_args!(
			"\x1b[32m  Finished\x1b[0m `{}` profile target(s) in {elapsed:.2}s — {executed} executed, {cached} cached",
			self.profile
		));
	}

	fn print(&self, message: fmt::Arguments<'_>) {
		if self.interactive {
			let _output = self.output.lock().unwrap();
			eprintln!("{message}");
		}
	}
}

pub(crate) fn report_plan_stats(dag: &ActionDag) {
	let action_count = dag.specs.len();
	let mut total_inputs = 0;
	let mut largest = ("", 0);

	for spec in &dag.specs {
		let inputs = spec.inputs.len() + spec.execution_deps.len() + spec.staged_inputs.len();
		total_inputs += inputs;

		if inputs > largest.1 {
			largest = (spec.name.as_str(), inputs);
		}
	}

	let average_inputs = total_inputs as f64 / action_count.max(1) as f64;
	let (largest_name, largest_inputs) = largest;

	let mut levels = vec![0usize; action_count];
	for index in 0..action_count {
		let depth = dag.deps[index]
			.iter()
			.map(|dependency| levels[*dependency] + 1)
			.max()
			.unwrap_or(0);
		levels[index] = depth;
	}

	let depth = levels.iter().copied().max().unwrap_or(0);
	let mut widths = vec![0usize; depth + 1];
	for level in &levels {
		widths[*level] += 1;
	}

	let widest_level = widths.iter().copied().max().unwrap_or(0);
	eprintln!(
		"plan stats: {action_count} actions, {total_inputs} declared inputs, \
		 average {average_inputs:.1}, largest {largest_name} ({largest_inputs}), \
		 depth {depth}, widest level {widest_level}"
	);
}
