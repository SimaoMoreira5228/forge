use std::collections::HashMap;

use regex::Regex;

use crate::error::{CmakeError, Result};
use crate::expand::{join_list, split_list};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("list", list);
}

fn list(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(2)?;
	let subcommand = invocation.args[0].as_str();
	let variable = invocation.args[1].as_str();
	let rest = &invocation.args[2..];
	let mut items = split_list(interpreter.vars.get(variable).unwrap_or_default());

	match subcommand {
		"LENGTH" => {
			let target = rest.first().ok_or_else(|| missing("LENGTH"))?;
			interpreter.vars.set(target, items.len().to_string());
			return Ok(());
		}
		"GET" => {
			let (target, indexes) = rest.split_last().ok_or_else(|| missing("GET"))?;
			let mut picked = Vec::new();
			for index in indexes {
				picked.push(item_at(&items, index)?.clone());
			}
			interpreter.vars.set(target, join_list(&picked));
			return Ok(());
		}
		"JOIN" => {
			let [glue, target] = rest else {
				return Err(missing("JOIN"));
			};
			interpreter.vars.set(target, items.join(glue));
			return Ok(());
		}
		"FIND" => {
			let [needle, target] = rest else {
				return Err(missing("FIND"));
			};
			let position = items.iter().position(|item| item == needle);
			interpreter
				.vars
				.set(target, position.map_or("-1".to_string(), |p| p.to_string()));
			return Ok(());
		}
		"SUBLIST" => {
			let [begin, length, target] = rest else {
				return Err(missing("SUBLIST"));
			};
			let begin: usize = parse_index(begin)?;
			let length: i64 = length
				.parse()
				.map_err(|_| CmakeError::evaluation("SUBLIST length must be a number"))?;
			let end = if length < 0 {
				items.len()
			} else {
				(begin + length as usize).min(items.len())
			};
			let slice = items.get(begin..end).unwrap_or_default();
			interpreter.vars.set(target, join_list(slice));
			return Ok(());
		}
		_ => {}
	}

	match subcommand {
		"APPEND" => items.extend(rest.iter().flat_map(|value| split_list(value))),
		"PREPEND" => {
			let mut combined: Vec<String> = rest.iter().flat_map(|value| split_list(value)).collect();
			combined.extend(items);
			items = combined;
		}
		"INSERT" => {
			let (index, values) = rest.split_first().ok_or_else(|| missing("INSERT"))?;
			let position = parse_index(index)?.min(items.len());
			let inserted: Vec<String> = values.iter().flat_map(|value| split_list(value)).collect();
			items.splice(position..position, inserted);
		}
		"REMOVE_ITEM" => items.retain(|item| !rest.contains(item)),
		"REMOVE_AT" => {
			let mut positions: Vec<usize> = rest.iter().map(|index| resolve_index(&items, index)).collect::<Result<_>>()?;
			positions.sort_unstable();
			positions.dedup();
			for position in positions.into_iter().rev() {
				items.remove(position);
			}
		}
		"REMOVE_DUPLICATES" => {
			let mut seen = Vec::new();
			items.retain(|item| {
				if seen.contains(item) {
					return false;
				}
				seen.push(item.clone());
				true
			});
		}
		"REVERSE" => items.reverse(),
		"SORT" => items.sort(),
		"POP_BACK" => {
			let popped = items.pop();
			store_popped(interpreter, rest, popped);
		}
		"POP_FRONT" => {
			let popped = if items.is_empty() { None } else { Some(items.remove(0)) };
			store_popped(interpreter, rest, popped);
		}
		"FILTER" => filter(&mut items, rest)?,
		"TRANSFORM" => transform(&mut items, rest)?,
		other => {
			return Err(CmakeError::unsupported(format!("list({other}) is not supported")));
		}
	}

	interpreter.vars.set(variable, join_list(&items));
	Ok(())
}

fn missing(subcommand: &str) -> CmakeError {
	CmakeError::evaluation(format!("list({subcommand}) has the wrong number of arguments"))
}

fn parse_index(text: &str) -> Result<usize> {
	text.parse()
		.map_err(|_| CmakeError::evaluation(format!("`{text}` is not a valid list index")))
}

fn resolve_index(items: &[String], text: &str) -> Result<usize> {
	let index: i64 = text
		.parse()
		.map_err(|_| CmakeError::evaluation(format!("`{text}` is not a valid list index")))?;
	let length = items.len() as i64;
	let resolved = if index < 0 { length + index } else { index };
	if resolved < 0 || resolved >= length {
		return Err(CmakeError::evaluation(format!("list index {index} is out of range")));
	}
	Ok(resolved as usize)
}

fn item_at<'a>(items: &'a [String], text: &str) -> Result<&'a String> {
	Ok(&items[resolve_index(items, text)?])
}

fn store_popped(interpreter: &mut Interpreter, rest: &[String], popped: Option<String>) {
	for target in rest {
		interpreter.vars.set(target, popped.clone().unwrap_or_default());
	}
}

fn filter(items: &mut Vec<String>, rest: &[String]) -> Result<()> {
	let [mode, kind, pattern] = rest else {
		return Err(missing("FILTER"));
	};
	if kind != "REGEX" {
		return Err(CmakeError::unsupported(format!("list(FILTER ... {kind}) is not supported")));
	}
	let regex = Regex::new(pattern)
		.map_err(|error| CmakeError::evaluation(format!("invalid regular expression `{pattern}`: {error}")))?;
	let include = mode == "INCLUDE";
	items.retain(|item| regex.is_match(item) == include);
	Ok(())
}

fn transform(items: &mut [String], rest: &[String]) -> Result<()> {
	let (action, arguments) = rest.split_first().ok_or_else(|| missing("TRANSFORM"))?;
	let selector = arguments
		.iter()
		.position(|word| matches!(word.as_str(), "AT" | "FOR" | "REGEX" | "OUTPUT_VARIABLE"));
	if let Some(position) = selector
		&& (arguments[position] != "REGEX" || action != "REPLACE")
	{
		return Err(CmakeError::unsupported(format!(
			"list(TRANSFORM {action} {}) is not supported",
			arguments[position]
		)));
	}

	match action.as_str() {
		"APPEND" => apply(items, |item| {
			format!("{item}{}", arguments.first().map_or("", String::as_str))
		}),
		"PREPEND" => apply(items, |item| {
			format!("{}{item}", arguments.first().map_or("", String::as_str))
		}),
		"TOLOWER" => apply(items, |item| item.to_lowercase()),
		"TOUPPER" => apply(items, |item| item.to_uppercase()),
		"STRIP" => apply(items, |item| item.trim().to_string()),
		"REPLACE" => {
			let [pattern, replacement] = arguments else {
				return Err(missing("TRANSFORM REPLACE"));
			};
			let regex = Regex::new(pattern)
				.map_err(|error| CmakeError::evaluation(format!("invalid regular expression `{pattern}`: {error}")))?;
			let replacement = cmake_replacement(replacement);
			apply(items, |item| regex.replace_all(item, replacement.as_str()).into_owned());
		}
		other => {
			return Err(CmakeError::unsupported(format!("list(TRANSFORM {other}) is not supported")));
		}
	}
	Ok(())
}

fn apply(items: &mut [String], transform: impl Fn(&str) -> String) {
	for item in items.iter_mut() {
		*item = transform(item);
	}
}

pub(super) fn cmake_replacement(replacement: &str) -> String {
	let mut converted = String::new();
	let mut chars = replacement.chars().peekable();
	while let Some(ch) = chars.next() {
		if ch == '\\' {
			match chars.peek() {
				Some(digit) if digit.is_ascii_digit() => {
					converted.push_str("${");
					converted.push(*digit);
					converted.push('}');
					chars.next();
				}
				Some(&next) => {
					converted.push(next);
					chars.next();
				}
				None => converted.push('\\'),
			}
			continue;
		}
		if ch == '$' {
			converted.push_str("$$");
			continue;
		}
		converted.push(ch);
	}
	converted
}
