use std::collections::HashMap;

use crate::error::{CmakeError, Result};

use super::{Handler, Invocation};
use crate::interpreter::Interpreter;

pub fn register(table: &mut HashMap<&'static str, Handler>) {
	table.insert("math", math);
}

fn math(interpreter: &mut Interpreter, invocation: &Invocation) -> Result<()> {
	invocation.require(3)?;
	if invocation.args[0] != "EXPR" {
		return Err(CmakeError::unsupported(format!(
			"math({}) is not supported",
			invocation.args[0]
		)));
	}
	let output = &invocation.args[1];
	let value = evaluate(&invocation.args[2])?;
	let rendered = match invocation.args.get(3).map(String::as_str) {
		Some("OUTPUT_FORMAT") => match invocation.args.get(4).map(String::as_str) {
			Some("HEXADECIMAL") => format!("0x{value:x}"),
			_ => value.to_string(),
		},
		_ => value.to_string(),
	};
	interpreter.vars.set(output, rendered);
	Ok(())
}

pub fn evaluate(expression: &str) -> Result<i64> {
	let mut parser = Expression {
		chars: expression.chars().filter(|ch| !ch.is_whitespace()).collect(),
		position: 0,
	};
	let value = parser.or()?;
	if parser.position != parser.chars.len() {
		return Err(CmakeError::evaluation(format!("cannot parse math expression `{expression}`")));
	}
	Ok(value)
}

struct Expression {
	chars: Vec<char>,
	position: usize,
}

impl Expression {
	fn eat(&mut self, text: &str) -> bool {
		let wanted: Vec<char> = text.chars().collect();
		if self.chars[self.position..].starts_with(&wanted) {
			self.position += wanted.len();
			return true;
		}
		false
	}

	fn peek_is(&self, text: &str) -> bool {
		let wanted: Vec<char> = text.chars().collect();
		self.chars[self.position..].starts_with(&wanted)
	}

	fn or(&mut self) -> Result<i64> {
		let mut value = self.xor()?;
		while self.peek_is("|") {
			self.position += 1;
			value |= self.xor()?;
		}
		Ok(value)
	}

	fn xor(&mut self) -> Result<i64> {
		let mut value = self.and()?;
		while self.peek_is("^") {
			self.position += 1;
			value ^= self.and()?;
		}
		Ok(value)
	}

	fn and(&mut self) -> Result<i64> {
		let mut value = self.shift()?;
		while self.peek_is("&") {
			self.position += 1;
			value &= self.shift()?;
		}
		Ok(value)
	}

	fn shift(&mut self) -> Result<i64> {
		let mut value = self.additive()?;
		loop {
			if self.eat("<<") {
				value <<= self.additive()?;
			} else if self.eat(">>") {
				value >>= self.additive()?;
			} else {
				return Ok(value);
			}
		}
	}

	fn additive(&mut self) -> Result<i64> {
		let mut value = self.multiplicative()?;
		loop {
			if self.eat("+") {
				value = value.wrapping_add(self.multiplicative()?);
			} else if self.eat("-") {
				value = value.wrapping_sub(self.multiplicative()?);
			} else {
				return Ok(value);
			}
		}
	}

	fn multiplicative(&mut self) -> Result<i64> {
		let mut value = self.unary()?;
		loop {
			if self.eat("*") {
				value = value.wrapping_mul(self.unary()?);
			} else if self.eat("/") {
				let divisor = self.unary()?;
				if divisor == 0 {
					return Err(CmakeError::evaluation("division by zero in math expression"));
				}
				value /= divisor;
			} else if self.eat("%") {
				let divisor = self.unary()?;
				if divisor == 0 {
					return Err(CmakeError::evaluation("division by zero in math expression"));
				}
				value %= divisor;
			} else {
				return Ok(value);
			}
		}
	}

	fn unary(&mut self) -> Result<i64> {
		if self.eat("-") {
			return Ok(-self.unary()?);
		}
		if self.eat("+") {
			return self.unary();
		}
		if self.eat("~") {
			return Ok(!self.unary()?);
		}
		self.primary()
	}

	fn primary(&mut self) -> Result<i64> {
		if self.eat("(") {
			let value = self.or()?;
			if !self.eat(")") {
				return Err(CmakeError::evaluation("missing `)` in math expression"));
			}
			return Ok(value);
		}

		let start = self.position;
		if self.eat("0x") || self.eat("0X") {
			let digits_start = self.position;
			while self.chars.get(self.position).is_some_and(char::is_ascii_hexdigit) {
				self.position += 1;
			}
			let digits: String = self.chars[digits_start..self.position].iter().collect();
			return i64::from_str_radix(&digits, 16)
				.map_err(|_| CmakeError::evaluation("invalid hexadecimal number in math expression"));
		}

		while self.chars.get(self.position).is_some_and(char::is_ascii_digit) {
			self.position += 1;
		}
		let digits: String = self.chars[start..self.position].iter().collect();
		digits
			.parse()
			.map_err(|_| CmakeError::evaluation("expected a number in math expression"))
	}
}

#[cfg(test)]
mod tests {
	use super::evaluate;

	#[test]
	fn arithmetic_follows_c_precedence() {
		assert_eq!(evaluate("1 + 2 * 3").unwrap(), 7);
		assert_eq!(evaluate("(1 + 2) * 3").unwrap(), 9);
		assert_eq!(evaluate("10 / 3 + 10 % 3").unwrap(), 4);
		assert_eq!(evaluate("-4 + 1").unwrap(), -3);
	}

	#[test]
	fn bit_operations_and_hex_literals_work() {
		assert_eq!(evaluate("1 << 4 | 3").unwrap(), 19);
		assert_eq!(evaluate("0xff & 0x0f").unwrap(), 15);
		assert_eq!(evaluate("6 ^ 3").unwrap(), 5);
	}

	#[test]
	fn malformed_expressions_are_errors() {
		assert!(evaluate("1 +").is_err());
		assert!(evaluate("(1").is_err());
		assert!(evaluate("4 / 0").is_err());
		assert!(evaluate("abc").is_err());
	}
}
