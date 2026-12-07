use crate::ast::{Argument, ArgumentKind};
use crate::error::{CmakeError, Result};

pub trait Lookup {
	fn variable(&self, name: &str) -> Option<String>;

	fn environment(&self, name: &str) -> Option<String>;

	fn cache(&self, name: &str) -> Option<String>;
}

pub fn expand_argument(argument: &Argument, lookup: &dyn Lookup) -> Result<Vec<String>> {
	match argument.kind {
		ArgumentKind::Bracket => Ok(vec![argument.text.clone()]),
		ArgumentKind::Quoted => {
			let expanded = expand(&argument.text, lookup).map_err(|e| e.at(&argument.span))?;
			Ok(vec![expanded])
		}
		ArgumentKind::Unquoted => {
			let expanded = expand(&argument.text, lookup).map_err(|e| e.at(&argument.span))?;
			Ok(split_list(&expanded))
		}
	}
}

pub fn expand_arguments(arguments: &[Argument], lookup: &dyn Lookup) -> Result<Vec<String>> {
	let mut expanded = Vec::new();
	for argument in arguments {
		expanded.extend(expand_argument(argument, lookup)?);
	}
	Ok(expanded)
}

pub fn expand(text: &str, lookup: &dyn Lookup) -> Result<String> {
	if !text.contains('$') && !text.contains('\\') {
		return Ok(text.to_string());
	}
	let chars: Vec<char> = text.chars().collect();
	let mut output = String::new();
	let mut index = 0;
	expand_into(&chars, &mut index, lookup, &mut output, false)?;
	Ok(output)
}

fn expand_into(
	chars: &[char],
	index: &mut usize,
	lookup: &dyn Lookup,
	output: &mut String,
	inside_reference: bool,
) -> Result<()> {
	while *index < chars.len() {
		let ch = chars[*index];

		if ch == '}' && inside_reference {
			return Ok(());
		}

		if ch == '\\' {
			*index += 1;
			let Some(&escaped) = chars.get(*index) else {
				output.push('\\');
				break;
			};
			*index += 1;
			push_escape(escaped, output)?;
			continue;
		}

		if ch == '$'
			&& let Some(kind) = reference_kind(chars, *index)
		{
			*index += kind.prefix_length();
			let mut name = String::new();
			expand_into(chars, index, lookup, &mut name, true)?;
			if chars.get(*index) != Some(&'}') {
				return Err(CmakeError::syntax(format!("unterminated variable reference `${{{name}`")));
			}
			*index += 1;
			output.push_str(&resolve(kind, &name, lookup));
			continue;
		}

		output.push(ch);
		*index += 1;
	}

	if inside_reference {
		return Err(CmakeError::syntax("unterminated variable reference"));
	}
	Ok(())
}

#[derive(Clone, Copy)]
enum ReferenceKind {
	Variable,
	Environment,
	Cache,
}

impl ReferenceKind {
	fn prefix_length(self) -> usize {
		match self {
			ReferenceKind::Variable => 2,
			ReferenceKind::Environment => 5,
			ReferenceKind::Cache => 7,
		}
	}
}

fn reference_kind(chars: &[char], index: usize) -> Option<ReferenceKind> {
	let starts_with = |prefix: &str| {
		prefix
			.chars()
			.enumerate()
			.all(|(offset, expected)| chars.get(index + offset) == Some(&expected))
	};
	if starts_with("${") {
		return Some(ReferenceKind::Variable);
	}
	if starts_with("$ENV{") {
		return Some(ReferenceKind::Environment);
	}
	if starts_with("$CACHE{") {
		return Some(ReferenceKind::Cache);
	}
	None
}

fn resolve(kind: ReferenceKind, name: &str, lookup: &dyn Lookup) -> String {
	let value = match kind {
		ReferenceKind::Variable => lookup.variable(name),
		ReferenceKind::Environment => lookup.environment(name),
		ReferenceKind::Cache => lookup.cache(name),
	};
	value.unwrap_or_default()
}

fn push_escape(escaped: char, output: &mut String) -> Result<()> {
	match escaped {
		'n' => output.push('\n'),
		't' => output.push('\t'),
		'r' => output.push('\r'),
		';' => output.push_str("\\;"),
		'\n' => {}
		other if other.is_ascii_alphanumeric() => {
			return Err(CmakeError::syntax(format!("invalid escape sequence `\\{other}`")));
		}
		other => output.push(other),
	}
	Ok(())
}

pub fn split_list(text: &str) -> Vec<String> {
	let mut items = Vec::new();
	let mut current = String::new();
	let mut chars = text.chars().peekable();
	let mut bracket_depth = 0usize;

	while let Some(ch) = chars.next() {
		match ch {
			'\\' if chars.peek() == Some(&';') => {
				chars.next();
				current.push(';');
			}
			'[' => {
				bracket_depth += 1;
				current.push(ch);
			}
			']' => {
				bracket_depth = bracket_depth.saturating_sub(1);
				current.push(ch);
			}
			';' if bracket_depth == 0 => {
				if !current.is_empty() {
					items.push(std::mem::take(&mut current));
				}
			}
			other => current.push(other),
		}
	}
	if !current.is_empty() {
		items.push(current);
	}
	items
}

pub fn join_list(items: &[String]) -> String {
	items.join(";")
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;

	use super::*;

	struct Fixed(HashMap<&'static str, &'static str>);

	impl Lookup for Fixed {
		fn variable(&self, name: &str) -> Option<String> {
			self.0.get(name).map(|value| value.to_string())
		}

		fn environment(&self, name: &str) -> Option<String> {
			self.0.get(format!("ENV:{name}").as_str()).map(|value| value.to_string())
		}

		fn cache(&self, name: &str) -> Option<String> {
			self.0.get(format!("CACHE:{name}").as_str()).map(|value| value.to_string())
		}
	}

	fn fixed(pairs: &[(&'static str, &'static str)]) -> Fixed {
		Fixed(pairs.iter().copied().collect())
	}

	#[test]
	fn plain_and_nested_references_resolve() {
		let lookup = fixed(&[("A", "x"), ("B_x", "deep"), ("EMPTY", "")]);
		assert_eq!(expand("${A}", &lookup).unwrap(), "x");
		assert_eq!(expand("pre-${B_${A}}-post", &lookup).unwrap(), "pre-deep-post");
		assert_eq!(expand("${MISSING}|${EMPTY}", &lookup).unwrap(), "|");
	}

	#[test]
	fn environment_and_cache_references_use_their_own_namespaces() {
		let lookup = fixed(&[("ENV:HOME", "/h"), ("CACHE:OPT", "ON"), ("OPT", "OFF")]);
		assert_eq!(expand("$ENV{HOME} $CACHE{OPT} ${OPT}", &lookup).unwrap(), "/h ON OFF");
	}

	#[test]
	fn escapes_follow_cmake_rules() {
		let lookup = fixed(&[("A", "x")]);
		assert_eq!(expand(r"a\tb\\c\$\{A}", &lookup).unwrap(), "a\tb\\c${A}");
		assert_eq!(expand(r"\;", &lookup).unwrap(), "\\;");
		assert!(expand(r"\q", &lookup).is_err());
	}

	#[test]
	fn generator_expressions_pass_through_untouched() {
		let lookup = fixed(&[("W", "ON")]);
		assert_eq!(expand("$<$<BOOL:${W}>:-Werror>", &lookup).unwrap(), "$<$<BOOL:ON>:-Werror>");
	}

	#[test]
	fn unterminated_references_are_errors() {
		assert!(expand("${A", &fixed(&[])).is_err());
	}

	#[test]
	fn unquoted_expansion_splits_lists_and_drops_empty_items() {
		let lookup = fixed(&[("L", "a;b;;c"), ("E", "")]);
		let argument = |text: &str, kind| Argument {
			text: text.to_string(),
			kind,
			span: crate::error::Span {
				file: std::sync::Arc::new("f".into()),
				offset: 0,
				length: 0,
				line: 1,
				column: 1,
			},
		};
		let unquoted = expand_argument(&argument("${L}", ArgumentKind::Unquoted), &lookup).unwrap();
		assert_eq!(unquoted, vec!["a", "b", "c"]);
		let quoted = expand_argument(&argument("${L}", ArgumentKind::Quoted), &lookup).unwrap();
		assert_eq!(quoted, vec!["a;b;;c"]);
		let empty = expand_argument(&argument("${E}", ArgumentKind::Unquoted), &lookup).unwrap();
		assert!(empty.is_empty());
		let kept = expand_argument(&argument("${E}", ArgumentKind::Quoted), &lookup).unwrap();
		assert_eq!(kept, vec![""]);
	}

	#[test]
	fn escaped_semicolons_do_not_split() {
		assert_eq!(split_list(r"a\;b;c"), vec!["a;b", "c"]);
		assert_eq!(split_list("[x;y];z"), vec!["[x;y]", "z"]);
	}
}
