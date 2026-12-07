use std::collections::HashMap;

#[derive(Debug, Clone)]
enum Slot {
	Value(String),
	Unset,
}

#[derive(Debug, Clone, Default)]
pub struct Variables {
	frames: Vec<HashMap<String, Slot>>,
	cache: HashMap<String, String>,
}

impl Variables {
	pub fn new() -> Self {
		Self {
			frames: vec![HashMap::new()],
			cache: HashMap::new(),
		}
	}

	pub fn push_frame(&mut self) {
		self.frames.push(HashMap::new());
	}

	pub fn pop_frame(&mut self) {
		self.frames.pop();
	}

	pub fn depth(&self) -> usize {
		self.frames.len()
	}

	pub fn get(&self, name: &str) -> Option<&str> {
		for frame in self.frames.iter().rev() {
			match frame.get(name) {
				Some(Slot::Value(value)) => return Some(value.as_str()),
				Some(Slot::Unset) => break,
				None => continue,
			}
		}
		self.cache.get(name).map(String::as_str)
	}

	pub fn is_defined(&self, name: &str) -> bool {
		self.get(name).is_some()
	}

	pub fn set(&mut self, name: &str, value: impl Into<String>) {
		let frame = self.frames.last_mut().expect("variable frames are never empty");
		frame.insert(name.to_string(), Slot::Value(value.into()));
	}

	pub fn set_in_parent(&mut self, name: &str, value: impl Into<String>) {
		let index = self.frames.len().saturating_sub(2);
		self.frames[index].insert(name.to_string(), Slot::Value(value.into()));
	}

	pub fn unset(&mut self, name: &str) {
		let frame = self.frames.last_mut().expect("variable frames are never empty");
		frame.insert(name.to_string(), Slot::Unset);
	}

	pub fn unset_in_parent(&mut self, name: &str) {
		let index = self.frames.len().saturating_sub(2);
		self.frames[index].insert(name.to_string(), Slot::Unset);
	}

	pub fn cache_get(&self, name: &str) -> Option<&str> {
		self.cache.get(name).map(String::as_str)
	}

	pub fn cache_set(&mut self, name: &str, value: impl Into<String>) {
		self.cache.insert(name.to_string(), value.into());
	}

	pub fn cache_unset(&mut self, name: &str) {
		self.cache.remove(name);
	}

	pub fn names(&self) -> Vec<String> {
		let mut names: Vec<String> = Vec::new();
		for frame in &self.frames {
			for (name, slot) in frame {
				if matches!(slot, Slot::Value(_)) && !names.contains(name) {
					names.push(name.clone());
				}
			}
		}
		for name in self.cache.keys() {
			if !names.contains(name) {
				names.push(name.clone());
			}
		}
		names.sort();
		names
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn child_frames_see_parent_values_and_shadow_them_locally() {
		let mut vars = Variables::new();
		vars.set("A", "outer");
		vars.push_frame();
		assert_eq!(vars.get("A"), Some("outer"));
		vars.set("A", "inner");
		assert_eq!(vars.get("A"), Some("inner"));
		vars.pop_frame();
		assert_eq!(vars.get("A"), Some("outer"));
	}

	#[test]
	fn unset_in_a_child_hides_the_parent_value_until_the_frame_ends() {
		let mut vars = Variables::new();
		vars.set("A", "outer");
		vars.push_frame();
		vars.unset("A");
		assert_eq!(vars.get("A"), None);
		vars.pop_frame();
		assert_eq!(vars.get("A"), Some("outer"));
	}

	#[test]
	fn parent_scope_writes_land_in_the_calling_frame() {
		let mut vars = Variables::new();
		vars.push_frame();
		vars.set_in_parent("OUT", "value");
		assert_eq!(vars.get("OUT"), Some("value"));
		vars.pop_frame();
		assert_eq!(vars.get("OUT"), Some("value"));
	}

	#[test]
	fn cache_values_are_visible_but_lose_to_normal_variables() {
		let mut vars = Variables::new();
		vars.cache_set("OPT", "ON");
		assert_eq!(vars.get("OPT"), Some("ON"));
		vars.set("OPT", "OFF");
		assert_eq!(vars.get("OPT"), Some("OFF"));
		assert_eq!(vars.cache_get("OPT"), Some("ON"));
	}
}
