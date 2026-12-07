use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::error::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentKind {
	Unquoted,
	Quoted,
	Bracket,
}

#[derive(Debug, Clone)]
pub struct Argument {
	pub text: String,
	pub kind: ArgumentKind,
	pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Command {
	pub name: String,
	pub key: String,
	pub arguments: Vec<Argument>,
	pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IfClause {
	pub condition: Command,
	pub body: Vec<Statement>,
}

#[derive(Debug, Clone)]
pub struct Definition {
	pub header: Command,
	pub body: Rc<Vec<Statement>>,
}

#[derive(Debug, Clone)]
pub enum Statement {
	Command(Command),
	If { clauses: Vec<IfClause>, otherwise: Option<Vec<Statement>> },
	Foreach { header: Command, body: Vec<Statement> },
	While { header: Command, body: Vec<Statement> },
	Function(Definition),
	Macro(Definition),
	Block { header: Command, body: Vec<Statement> },
}

#[derive(Debug, Clone)]
pub struct SourceFile {
	pub path: Arc<PathBuf>,
	pub statements: Vec<Statement>,
}
