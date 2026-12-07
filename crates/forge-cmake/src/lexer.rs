use std::path::PathBuf;
use std::sync::Arc;

use crate::error::{CmakeError, Result, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
	Word,
	Quoted,
	Bracket,
	LeftParen,
	RightParen,
}

#[derive(Debug, Clone)]
pub struct Token {
	pub kind: TokenKind,
	pub text: String,
	pub span: Span,
}

struct Cursor<'a> {
	text: &'a str,
	file: &'a Arc<PathBuf>,
	offset: usize,
	line: usize,
	column: usize,
}

impl<'a> Cursor<'a> {
	fn new(text: &'a str, file: &'a Arc<PathBuf>) -> Self {
		Self {
			text,
			file,
			offset: 0,
			line: 1,
			column: 1,
		}
	}

	fn peek(&self) -> Option<char> {
		self.text[self.offset..].chars().next()
	}

	fn rest(&self) -> &'a str {
		&self.text[self.offset..]
	}

	fn bump(&mut self) -> Option<char> {
		let ch = self.peek()?;
		self.offset += ch.len_utf8();
		if ch == '\n' {
			self.line += 1;
			self.column = 1;
		} else {
			self.column += 1;
		}
		Some(ch)
	}

	fn bump_bytes(&mut self, length: usize) {
		let target = self.offset + length;
		while self.offset < target {
			self.bump();
		}
	}

	fn mark(&self) -> Mark {
		Mark {
			offset: self.offset,
			line: self.line,
			column: self.column,
		}
	}

	fn span_from(&self, mark: Mark) -> Span {
		Span {
			file: self.file.clone(),
			offset: mark.offset,
			length: self.offset - mark.offset,
			line: mark.line,
			column: mark.column,
		}
	}
}

#[derive(Clone, Copy)]
struct Mark {
	offset: usize,
	line: usize,
	column: usize,
}

fn bracket_open_length(text: &str) -> Option<(usize, usize)> {
	let rest = text.strip_prefix('[')?;
	let equals = rest.chars().take_while(|ch| *ch == '=').count();
	if rest[equals..].starts_with('[') {
		return Some((equals, equals + 2));
	}
	None
}

fn is_word_boundary(ch: char) -> bool {
	ch.is_whitespace() || matches!(ch, '(' | ')' | '#')
}

pub fn tokenize(text: &str, file: &Arc<PathBuf>) -> Result<Vec<Token>> {
	let mut cursor = Cursor::new(text, file);
	let mut tokens = Vec::new();

	while let Some(ch) = cursor.peek() {
		if ch.is_whitespace() {
			cursor.bump();
			continue;
		}

		if ch == '#' {
			skip_comment(&mut cursor)?;
			continue;
		}

		let mark = cursor.mark();

		if ch == '(' || ch == ')' {
			cursor.bump();
			let kind = if ch == '(' {
				TokenKind::LeftParen
			} else {
				TokenKind::RightParen
			};
			tokens.push(Token {
				kind,
				text: ch.to_string(),
				span: cursor.span_from(mark),
			});
			continue;
		}

		if ch == '"' {
			let inner = read_quoted(&mut cursor)?;
			tokens.push(Token {
				kind: TokenKind::Quoted,
				text: inner,
				span: cursor.span_from(mark),
			});
			continue;
		}

		if let Some((equals, open_length)) = bracket_open_length(cursor.rest()) {
			let content = read_bracket(&mut cursor, equals, open_length, "argument")?;
			tokens.push(Token {
				kind: TokenKind::Bracket,
				text: content,
				span: cursor.span_from(mark),
			});
			continue;
		}

		let word = read_word(&mut cursor)?;
		tokens.push(Token {
			kind: TokenKind::Word,
			text: word,
			span: cursor.span_from(mark),
		});
	}

	Ok(tokens)
}

fn skip_comment(cursor: &mut Cursor) -> Result<()> {
	cursor.bump();
	if let Some((equals, open_length)) = bracket_open_length(cursor.rest()) {
		read_bracket(cursor, equals, open_length, "comment")?;
		return Ok(());
	}
	while let Some(ch) = cursor.peek() {
		if ch == '\n' {
			break;
		}
		cursor.bump();
	}
	Ok(())
}

fn read_bracket(cursor: &mut Cursor, equals: usize, open_length: usize, what: &str) -> Result<String> {
	let mark = cursor.mark();
	cursor.bump_bytes(open_length);
	if cursor.peek() == Some('\n') {
		cursor.bump();
	}
	let closing = format!("]{}]", "=".repeat(equals));
	let rest = cursor.rest();
	let Some(end) = rest.find(&closing) else {
		let span = cursor.span_from(mark);
		return Err(CmakeError::syntax(format!("unterminated bracket {what}")).at(&span));
	};
	let content = rest[..end].to_string();
	cursor.bump_bytes(end + closing.len());
	Ok(content)
}

fn read_quoted(cursor: &mut Cursor) -> Result<String> {
	let mark = cursor.mark();
	cursor.bump();
	let start = cursor.offset;
	while let Some(ch) = cursor.peek() {
		if ch == '\\' {
			cursor.bump();
			cursor.bump();
			continue;
		}
		if ch == '"' {
			let inner = cursor.text[start..cursor.offset].to_string();
			cursor.bump();
			return Ok(inner);
		}
		cursor.bump();
	}
	let span = cursor.span_from(mark);
	Err(CmakeError::syntax("unterminated quoted argument").at(&span))
}

fn read_word(cursor: &mut Cursor) -> Result<String> {
	let mut word = String::new();
	while let Some(ch) = cursor.peek() {
		if is_word_boundary(ch) {
			break;
		}
		if ch == '\\' {
			cursor.bump();
			word.push('\\');
			if let Some(escaped) = cursor.bump() {
				word.push(escaped);
			}
			continue;
		}
		if ch == '"' {
			let mark = cursor.mark();
			cursor.bump();
			word.push('"');
			let mut closed = false;
			while let Some(inner) = cursor.bump() {
				word.push(inner);
				if inner == '\\' {
					if let Some(escaped) = cursor.bump() {
						word.push(escaped);
					}
					continue;
				}
				if inner == '"' {
					closed = true;
					break;
				}
			}
			if !closed {
				let span = cursor.span_from(mark);
				return Err(CmakeError::syntax("unterminated quote inside an unquoted argument").at(&span));
			}
			continue;
		}
		cursor.bump();
		word.push(ch);
	}
	Ok(word)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn lex(text: &str) -> Result<Vec<Token>> {
		tokenize(text, &Arc::new(PathBuf::from("CMakeLists.txt")))
	}

	fn kinds(text: &str) -> Vec<(TokenKind, String)> {
		lex(text).unwrap().into_iter().map(|t| (t.kind, t.text)).collect()
	}

	#[test]
	fn command_invocation_splits_into_name_parens_and_arguments() {
		assert_eq!(
			kinds("add_library(core STATIC a.cpp)"),
			vec![
				(TokenKind::Word, "add_library".into()),
				(TokenKind::LeftParen, "(".into()),
				(TokenKind::Word, "core".into()),
				(TokenKind::Word, "STATIC".into()),
				(TokenKind::Word, "a.cpp".into()),
				(TokenKind::RightParen, ")".into()),
			]
		);
	}

	#[test]
	fn comments_are_discarded_including_bracket_comments() {
		let tokens = kinds("# line\nset(A #[[ inner\nspan ]] 1) # tail");
		let words: Vec<_> = tokens.iter().map(|(_, text)| text.as_str()).collect();
		assert_eq!(words, vec!["set", "(", "A", "1", ")"]);
	}

	#[test]
	fn quoted_arguments_keep_escapes_and_embedded_newlines() {
		let tokens = kinds("message(\"a \\\"b\\\"\nc\")");
		assert_eq!(tokens[2], (TokenKind::Quoted, "a \\\"b\\\"\nc".into()));
	}

	#[test]
	fn bracket_arguments_drop_the_first_newline_and_stay_literal() {
		let tokens = kinds("set(X [==[\nraw ]] ${not} text]==])");
		assert_eq!(tokens[3], (TokenKind::Bracket, "raw ]] ${not} text".into()));
	}

	#[test]
	fn legacy_quotes_inside_a_word_stay_in_the_word() {
		let tokens = kinds("add_definitions(-DNAME=\"a b\")");
		assert_eq!(tokens[2], (TokenKind::Word, "-DNAME=\"a b\"".into()));
	}

	#[test]
	fn spans_report_one_based_line_and_column() {
		let tokens = lex("\n  set(A 1)").unwrap();
		assert_eq!((tokens[0].span.line, tokens[0].span.column), (2, 3));
		assert_eq!(tokens[0].span.length, 3);
	}

	#[test]
	fn unterminated_constructs_are_syntax_errors_with_a_location() {
		let error = lex("set(A \"oops)").unwrap_err();
		assert!(error.located().contains("CMakeLists.txt:1:7: unterminated quoted argument"));
		assert!(lex("#[[ never closed").is_err());
		assert!(lex("set(A [[x)").is_err());
	}
}
