use regex::Regex;

use crate::error::{CmakeError, Result};

#[derive(Debug, Clone)]
pub struct Operand {
	pub text: String,
	pub quoted: bool,
}

pub trait ConditionHost {
	fn variable(&self, name: &str) -> Option<String>;

	fn is_target(&self, name: &str) -> bool;

	fn is_command(&self, name: &str) -> bool;

	fn path_exists(&self, path: &str) -> bool;

	fn is_directory(&self, path: &str) -> bool;

	fn record_match(&mut self, groups: &[String]);
}

pub fn is_true_constant(text: &str) -> bool {
	let upper = text.to_ascii_uppercase();
	if matches!(upper.as_str(), "ON" | "YES" | "TRUE" | "Y") {
		return true;
	}
	text.parse::<f64>().is_ok_and(|number| number != 0.0)
}

pub fn is_false_constant(text: &str) -> bool {
	let upper = text.to_ascii_uppercase();
	if matches!(upper.as_str(), "" | "OFF" | "NO" | "FALSE" | "N" | "IGNORE" | "NOTFOUND") {
		return true;
	}
	if upper.ends_with("-NOTFOUND") {
		return true;
	}
	text.parse::<f64>().is_ok_and(|number| number == 0.0)
}

pub fn evaluate(operands: &[Operand], host: &mut dyn ConditionHost) -> Result<bool> {
	let mut parser = Parser {
		operands,
		position: 0,
		host,
	};
	let value = parser.or()?;
	if parser.position != operands.len() {
		let stray = &operands[parser.position].text;
		return Err(CmakeError::evaluation(format!("unexpected `{stray}` in condition")));
	}
	Ok(value)
}

struct Parser<'a> {
	operands: &'a [Operand],
	position: usize,
	host: &'a mut dyn ConditionHost,
}

impl Parser<'_> {
	fn peek_keyword(&self) -> Option<&str> {
		let operand = self.operands.get(self.position)?;
		if operand.quoted {
			return None;
		}
		Some(operand.text.as_str())
	}

	fn is_keyword(&self, keyword: &str) -> bool {
		self.peek_keyword() == Some(keyword)
	}

	fn next(&mut self) -> Result<&Operand> {
		let operand = self
			.operands
			.get(self.position)
			.ok_or_else(|| CmakeError::evaluation("condition ended unexpectedly"))?;
		self.position += 1;
		Ok(operand)
	}

	fn or(&mut self) -> Result<bool> {
		let mut value = self.and()?;
		while self.is_keyword("OR") {
			self.position += 1;
			let right = self.and()?;
			value = value || right;
		}
		Ok(value)
	}

	fn and(&mut self) -> Result<bool> {
		let mut value = self.not()?;
		while self.is_keyword("AND") {
			self.position += 1;
			let right = self.not()?;
			value = value && right;
		}
		Ok(value)
	}

	fn not(&mut self) -> Result<bool> {
		if self.is_keyword("NOT") {
			self.position += 1;
			return Ok(!self.not()?);
		}
		self.primary()
	}

	fn primary(&mut self) -> Result<bool> {
		if self.is_keyword("(") {
			self.position += 1;
			let value = self.or()?;
			if !self.is_keyword(")") {
				return Err(CmakeError::evaluation("missing `)` in condition"));
			}
			self.position += 1;
			return Ok(value);
		}

		if let Some(keyword) = self.peek_keyword().map(str::to_string)
			&& let Some(result) = self.unary(&keyword)?
		{
			return Ok(result);
		}

		let left = self.next()?.clone();
		if let Some(keyword) = self.peek_keyword().map(str::to_string)
			&& is_binary(&keyword)
		{
			self.position += 1;
			return self.binary(&keyword, &left);
		}
		Ok(self.truthy(&left))
	}

	fn unary(&mut self, keyword: &str) -> Result<Option<bool>> {
		let takes_operand = matches!(
			keyword,
			"EXISTS" | "IS_DIRECTORY" | "IS_ABSOLUTE" | "IS_SYMLINK" | "COMMAND" | "DEFINED" | "TARGET" | "POLICY" | "TEST"
		);
		if !takes_operand || self.operands.get(self.position + 1).is_none() {
			return Ok(None);
		}
		let is_operator_position = self
			.operands
			.get(self.position + 1)
			.is_some_and(|next| !next.quoted && is_binary(&next.text));
		if is_operator_position {
			return Ok(None);
		}

		self.position += 1;
		let operand = self.next()?.text.clone();
		let result = match keyword {
			"EXISTS" => self.host.path_exists(&operand),
			"IS_DIRECTORY" => self.host.is_directory(&operand),
			"IS_ABSOLUTE" => operand.starts_with('/'),
			"IS_SYMLINK" => false,
			"COMMAND" => self.host.is_command(&operand),
			"TARGET" => self.host.is_target(&operand),
			"DEFINED" => self.defined(&operand),
			"POLICY" => operand.starts_with("CMP"),
			_ => false,
		};
		Ok(Some(result))
	}

	fn defined(&self, name: &str) -> bool {
		if let Some(inner) = name.strip_prefix("ENV{").and_then(|rest| rest.strip_suffix('}')) {
			return self.host.variable(&format!("ENV:{inner}")).is_some();
		}
		if let Some(inner) = name.strip_prefix("CACHE{").and_then(|rest| rest.strip_suffix('}')) {
			return self.host.variable(&format!("CACHE:{inner}")).is_some();
		}
		self.host.variable(name).is_some()
	}

	fn value_of(&self, operand: &Operand) -> String {
		if operand.quoted {
			return operand.text.clone();
		}
		self.host.variable(&operand.text).unwrap_or_else(|| operand.text.clone())
	}

	fn truthy(&self, operand: &Operand) -> bool {
		if is_true_constant(&operand.text) {
			return true;
		}
		if is_false_constant(&operand.text) {
			return false;
		}
		if operand.quoted {
			return false;
		}
		match self.host.variable(&operand.text) {
			Some(value) => !is_false_constant(&value),
			None => false,
		}
	}

	fn binary(&mut self, keyword: &str, left: &Operand) -> Result<bool> {
		let right = self.next()?.clone();

		if keyword == "MATCHES" {
			let subject = self.value_of(left);
			return self.matches(&subject, &right.text);
		}

		if keyword == "IN_LIST" {
			let item = self.value_of(left);
			let list = self.host.variable(&right.text).unwrap_or_default();
			return Ok(crate::expand::split_list(&list).contains(&item));
		}

		let a = self.value_of(left);
		let b = self.value_of(&right);
		compare(keyword, &a, &b)
	}

	fn matches(&mut self, subject: &str, pattern: &str) -> Result<bool> {
		let regex = Regex::new(pattern)
			.map_err(|error| CmakeError::evaluation(format!("invalid regular expression `{pattern}`: {error}")))?;
		let Some(captures) = regex.captures(subject) else {
			return Ok(false);
		};
		let groups: Vec<String> = captures
			.iter()
			.map(|group| group.map(|m| m.as_str().to_string()).unwrap_or_default())
			.collect();
		self.host.record_match(&groups);
		Ok(true)
	}
}

fn is_binary(keyword: &str) -> bool {
	matches!(
		keyword,
		"MATCHES"
			| "LESS" | "GREATER"
			| "EQUAL" | "LESS_EQUAL"
			| "GREATER_EQUAL"
			| "STRLESS"
			| "STRGREATER"
			| "STREQUAL"
			| "STRLESS_EQUAL"
			| "STRGREATER_EQUAL"
			| "VERSION_LESS"
			| "VERSION_GREATER"
			| "VERSION_EQUAL"
			| "VERSION_LESS_EQUAL"
			| "VERSION_GREATER_EQUAL"
			| "IN_LIST"
			| "PATH_EQUAL"
	)
}

fn compare(keyword: &str, a: &str, b: &str) -> Result<bool> {
	use std::cmp::Ordering;

	let numeric = |text: &str| -> Result<f64> {
		text.parse::<f64>()
			.map_err(|_| CmakeError::evaluation(format!("`{text}` is not a number")))
	};

	let ordering = match keyword {
		"LESS" | "GREATER" | "EQUAL" | "LESS_EQUAL" | "GREATER_EQUAL" => {
			let (left, right) = match (numeric(a), numeric(b)) {
				(Ok(left), Ok(right)) => (left, right),
				_ => return Ok(false),
			};
			left.partial_cmp(&right).unwrap_or(Ordering::Equal)
		}
		"STRLESS" | "STRGREATER" | "STREQUAL" | "STRLESS_EQUAL" | "STRGREATER_EQUAL" => a.cmp(b),
		"PATH_EQUAL" => a.trim_end_matches('/').cmp(b.trim_end_matches('/')),
		_ => compare_versions(a, b),
	};

	Ok(match keyword {
		"LESS" | "STRLESS" | "VERSION_LESS" => ordering == Ordering::Less,
		"GREATER" | "STRGREATER" | "VERSION_GREATER" => ordering == Ordering::Greater,
		"EQUAL" | "STREQUAL" | "VERSION_EQUAL" | "PATH_EQUAL" => ordering == Ordering::Equal,
		"LESS_EQUAL" | "STRLESS_EQUAL" | "VERSION_LESS_EQUAL" => ordering != Ordering::Greater,
		_ => ordering != Ordering::Less,
	})
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
	let parse = |text: &str| -> Vec<u64> {
		text.split('.')
			.map(|part| {
				let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
				digits.parse().unwrap_or(0)
			})
			.collect()
	};
	let left = parse(a);
	let right = parse(b);
	let length = left.len().max(right.len());
	for index in 0..length {
		let l = left.get(index).copied().unwrap_or(0);
		let r = right.get(index).copied().unwrap_or(0);
		if l != r {
			return l.cmp(&r);
		}
	}
	std::cmp::Ordering::Equal
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;

	use super::*;

	#[derive(Default)]
	struct Host {
		variables: HashMap<String, String>,
		targets: Vec<String>,
		matched: Vec<String>,
	}

	impl ConditionHost for Host {
		fn variable(&self, name: &str) -> Option<String> {
			self.variables.get(name).cloned()
		}

		fn is_target(&self, name: &str) -> bool {
			self.targets.iter().any(|target| target == name)
		}

		fn is_command(&self, name: &str) -> bool {
			name == "message"
		}

		fn path_exists(&self, path: &str) -> bool {
			path == "/exists"
		}

		fn is_directory(&self, path: &str) -> bool {
			path == "/dir"
		}

		fn record_match(&mut self, groups: &[String]) {
			self.matched = groups.to_vec();
		}
	}

	fn operands(text: &str) -> Vec<Operand> {
		text.split_whitespace()
			.map(|word| match word.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
				Some(inner) => Operand {
					text: inner.to_string(),
					quoted: true,
				},
				None => Operand {
					text: word.to_string(),
					quoted: false,
				},
			})
			.collect()
	}

	fn check(text: &str, host: &mut Host) -> bool {
		evaluate(&operands(text), host).unwrap()
	}

	#[test]
	fn constants_and_variables_follow_cmake_truthiness() {
		let mut host = Host::default();
		host.variables.insert("ON_VAR".into(), "ON".into());
		host.variables.insert("OFF_VAR".into(), "0".into());
		host.variables.insert("PATHISH".into(), "foo-NOTFOUND".into());
		assert!(check("ON", &mut host));
		assert!(check("ON_VAR", &mut host));
		assert!(!check("OFF_VAR", &mut host));
		assert!(!check("PATHISH", &mut host));
		assert!(!check("UNDEFINED_VAR", &mut host));
		assert!(check("2", &mut host));
	}

	#[test]
	fn logical_operators_respect_precedence_and_parentheses() {
		let mut host = Host::default();
		assert!(check("ON OR OFF AND OFF", &mut host));
		assert!(!check("( ON OR OFF ) AND OFF", &mut host));
		assert!(check("NOT OFF AND NOT OFF", &mut host));
		assert!(!check("NOT ( ON AND ON )", &mut host));
	}

	#[test]
	fn unary_tests_consult_the_host() {
		let mut host = Host::default();
		host.variables.insert("X".into(), "1".into());
		host.targets.push("core".into());
		assert!(check("DEFINED X", &mut host));
		assert!(!check("DEFINED Y", &mut host));
		assert!(check("TARGET core", &mut host));
		assert!(!check("TARGET other", &mut host));
		assert!(check("COMMAND message", &mut host));
		assert!(check("EXISTS /exists", &mut host));
		assert!(check("IS_DIRECTORY /dir", &mut host));
	}

	#[test]
	fn comparisons_dereference_unquoted_variables_only() {
		let mut host = Host::default();
		host.variables.insert("ID".into(), "GNU".into());
		assert!(check("ID STREQUAL GNU", &mut host));
		assert!(!check("\"ID\" STREQUAL GNU", &mut host));
		assert!(check("ID MATCHES ^(GNU|Clang)$", &mut host));
		assert!(check("3 LESS 10", &mut host));
		assert!(check("3.10 VERSION_GREATER 3.9", &mut host));
		assert!(check("1.5.0 VERSION_EQUAL 1.5", &mut host));
	}

	#[test]
	fn matches_records_capture_groups_and_in_list_reads_the_variable() {
		let mut host = Host::default();
		host.variables.insert("LIST".into(), "a;b;c".into());
		assert!(check("v1.22 MATCHES ^v([0-9]+)\\.([0-9]+)$", &mut host));
		assert_eq!(host.matched, vec!["v1.22", "1", "22"]);
		assert!(check("b IN_LIST LIST", &mut host));
		assert!(!check("z IN_LIST LIST", &mut host));
	}

	#[test]
	fn malformed_conditions_are_errors() {
		let mut host = Host::default();
		assert!(evaluate(&operands("( ON"), &mut host).is_err());
		assert!(evaluate(&operands("ON OFF"), &mut host).is_err());
		assert!(evaluate(&operands("a MATCHES ("), &mut host).is_err());
	}
}
