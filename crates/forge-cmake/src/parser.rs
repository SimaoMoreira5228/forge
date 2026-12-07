use std::iter::Peekable;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::vec::IntoIter;

use crate::ast::{Argument, ArgumentKind, Command, Definition, IfClause, SourceFile, Statement};
use crate::error::{CmakeError, Result};
use crate::lexer::{Token, TokenKind, tokenize};

type Commands = Peekable<IntoIter<Command>>;

pub fn parse(text: &str, path: &Arc<PathBuf>) -> Result<SourceFile> {
	let tokens = tokenize(text, path)?;
	let commands = parse_commands(tokens)?;
	let mut stream = commands.into_iter().peekable();
	let (statements, terminator) = parse_block(&mut stream, &[])?;
	if let Some(extra) = terminator {
		return Err(CmakeError::syntax(format!("`{}` has no matching opener", extra.name)).at(&extra.span));
	}
	Ok(SourceFile {
		path: path.clone(),
		statements,
	})
}

fn parse_commands(tokens: Vec<Token>) -> Result<Vec<Command>> {
	let mut commands = Vec::new();
	let mut stream = tokens.into_iter().peekable();

	while let Some(token) = stream.next() {
		if token.kind != TokenKind::Word {
			return Err(CmakeError::syntax(format!("expected a command name, found `{}`", token.text)).at(&token.span));
		}

		let opener = stream.next();
		if opener.as_ref().map(|t| t.kind) != Some(TokenKind::LeftParen) {
			return Err(CmakeError::syntax(format!("expected `(` after command `{}`", token.text)).at(&token.span));
		}

		let mut depth = 1;
		let mut arguments = Vec::new();
		let mut closed = false;
		for current in stream.by_ref() {
			match current.kind {
				TokenKind::LeftParen => {
					depth += 1;
					arguments.push(argument(current, ArgumentKind::Unquoted));
				}
				TokenKind::RightParen => {
					depth -= 1;
					if depth == 0 {
						closed = true;
						break;
					}
					arguments.push(argument(current, ArgumentKind::Unquoted));
				}
				TokenKind::Word => arguments.push(argument(current, ArgumentKind::Unquoted)),
				TokenKind::Quoted => arguments.push(argument(current, ArgumentKind::Quoted)),
				TokenKind::Bracket => arguments.push(argument(current, ArgumentKind::Bracket)),
			}
		}
		if !closed {
			return Err(CmakeError::syntax(format!("unterminated argument list for `{}`", token.text)).at(&token.span));
		}

		commands.push(Command {
			key: token.text.to_ascii_lowercase(),
			name: token.text,
			arguments,
			span: token.span,
		});
	}

	Ok(commands)
}

fn argument(token: Token, kind: ArgumentKind) -> Argument {
	Argument {
		text: token.text,
		kind,
		span: token.span,
	}
}

fn closer_of(key: &str) -> Option<&'static str> {
	match key {
		"if" => Some("endif"),
		"foreach" => Some("endforeach"),
		"while" => Some("endwhile"),
		"function" => Some("endfunction"),
		"macro" => Some("endmacro"),
		"block" => Some("endblock"),
		_ => None,
	}
}

fn parse_block(commands: &mut Commands, terminators: &[&str]) -> Result<(Vec<Statement>, Option<Command>)> {
	let mut statements = Vec::new();

	while let Some(command) = commands.next() {
		if terminators.contains(&command.key.as_str()) {
			return Ok((statements, Some(command)));
		}
		if command.key.starts_with("end") && closer_of(&command.key[3..]).is_some() {
			return Err(
				CmakeError::syntax(format!("`{}` does not close any open block here", command.name)).at(&command.span),
			);
		}
		let statement = match command.key.as_str() {
			"if" => parse_if(command, commands)?,
			"foreach" => {
				let body = parse_body(&command, commands)?;
				Statement::Foreach { header: command, body }
			}
			"while" => {
				let body = parse_body(&command, commands)?;
				Statement::While { header: command, body }
			}
			"block" => {
				let body = parse_body(&command, commands)?;
				Statement::Block { header: command, body }
			}
			"function" => {
				let body = parse_body(&command, commands)?;
				Statement::Function(Definition {
					header: command,
					body: Rc::new(body),
				})
			}
			"macro" => {
				let body = parse_body(&command, commands)?;
				Statement::Macro(Definition {
					header: command,
					body: Rc::new(body),
				})
			}
			_ => Statement::Command(command),
		};
		statements.push(statement);
	}

	Ok((statements, None))
}

fn parse_body(opener: &Command, commands: &mut Commands) -> Result<Vec<Statement>> {
	let closer = closer_of(&opener.key).expect("block openers have closers");
	let (body, terminator) = parse_block(commands, &[closer])?;
	if terminator.is_none() {
		return Err(CmakeError::syntax(format!("`{}` is never closed", opener.name))
			.with_help(format!("add a matching `{closer}()`"))
			.at(&opener.span));
	}
	Ok(body)
}

fn parse_if(first: Command, commands: &mut Commands) -> Result<Statement> {
	let mut clauses = Vec::new();
	let mut otherwise = None;
	let mut pending = first.clone();

	loop {
		let (body, terminator) = parse_block(commands, &["elseif", "else", "endif"])?;
		let Some(terminator) = terminator else {
			return Err(CmakeError::syntax("`if` is never closed")
				.with_help("add a matching `endif()`")
				.at(&first.span));
		};

		clauses.push(IfClause {
			condition: pending,
			body,
		});

		match terminator.key.as_str() {
			"elseif" => pending = terminator,
			"else" => {
				let (body, closer) = parse_block(commands, &["endif"])?;
				if closer.is_none() {
					return Err(CmakeError::syntax("`if` is never closed")
						.with_help("add a matching `endif()`")
						.at(&first.span));
				}
				otherwise = Some(body);
				break;
			}
			_ => break,
		}
	}

	Ok(Statement::If { clauses, otherwise })
}

#[cfg(test)]
mod tests {
	use super::*;

	fn parse_text(text: &str) -> Result<SourceFile> {
		parse(text, &Arc::new(PathBuf::from("CMakeLists.txt")))
	}

	#[test]
	fn nested_blocks_become_a_statement_tree() {
		let file = parse_text(
			"if(A)\n set(X 1)\nelseif(B)\n foreach(i a b)\n message(${i})\n endforeach()\nelse()\n set(X 2)\nendif()\n",
		)
		.unwrap();
		let Statement::If { clauses, otherwise } = &file.statements[0] else {
			panic!("expected an if statement");
		};
		assert_eq!(clauses.len(), 2);
		assert_eq!(clauses[1].condition.key, "elseif");
		assert!(matches!(clauses[1].body[0], Statement::Foreach { .. }));
		assert_eq!(otherwise.as_ref().unwrap().len(), 1);
	}

	#[test]
	fn functions_and_macros_keep_their_bodies() {
		let file = parse_text("function(f a)\n set(x ${a})\nendfunction()\nmacro(m)\nendmacro()\n").unwrap();
		let Statement::Function(definition) = &file.statements[0] else {
			panic!("expected a function");
		};
		assert_eq!(definition.body.len(), 1);
		assert!(matches!(file.statements[1], Statement::Macro(_)));
	}

	#[test]
	fn nested_parentheses_stay_inside_the_argument_list() {
		let file = parse_text("if((A AND B) OR C)\nendif()\n").unwrap();
		let Statement::If { clauses, .. } = &file.statements[0] else {
			panic!("expected an if statement");
		};
		let texts: Vec<_> = clauses[0].condition.arguments.iter().map(|a| a.text.as_str()).collect();
		assert_eq!(texts, vec!["(", "A", "AND", "B", ")", "OR", "C"]);
	}

	#[test]
	fn mismatched_and_unclosed_blocks_are_reported_where_they_open() {
		let error = parse_text("if(A)\nset(X 1)\n").unwrap_err();
		assert!(
			error.located().contains("CMakeLists.txt:1:1: `if` is never closed"),
			"{error}"
		);

		let error = parse_text("foreach(i a)\nendif()\n").unwrap_err();
		assert!(error.located().contains("CMakeLists.txt:2:1"), "{error}");

		let error = parse_text("endwhile()\n").unwrap_err();
		assert!(error.message.contains("does not close any open block"));
	}

	#[test]
	fn a_command_without_parentheses_is_a_syntax_error() {
		let error = parse_text("project\n").unwrap_err();
		assert!(error.message.contains("expected `(`"));
	}
}
