use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use miette::{Diagnostic, LabeledSpan, NamedSource, SourceCode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
	pub file: Arc<PathBuf>,
	pub offset: usize,
	pub length: usize,
	pub line: usize,
	pub column: usize,
}

impl fmt::Display for Span {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}:{}:{}", self.file.display(), self.line, self.column)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
	Syntax,
	Unsupported,
	Evaluation,
	Fatal,
}

impl ErrorKind {
	fn code(self) -> &'static str {
		match self {
			ErrorKind::Syntax => "cmake::syntax",
			ErrorKind::Unsupported => "cmake::unsupported",
			ErrorKind::Evaluation => "cmake::evaluation",
			ErrorKind::Fatal => "cmake::fatal",
		}
	}
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct CmakeError {
	pub kind: ErrorKind,
	pub message: String,
	pub help: Option<String>,
	pub span: Option<Span>,
	pub source_code: Option<Arc<NamedSource<String>>>,
}

impl CmakeError {
	pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
		Self {
			kind,
			message: message.into(),
			help: None,
			span: None,
			source_code: None,
		}
	}

	pub fn syntax(message: impl Into<String>) -> Self {
		Self::new(ErrorKind::Syntax, message)
	}

	pub fn unsupported(message: impl Into<String>) -> Self {
		Self::new(ErrorKind::Unsupported, message)
	}

	pub fn evaluation(message: impl Into<String>) -> Self {
		Self::new(ErrorKind::Evaluation, message)
	}

	pub fn fatal(message: impl Into<String>) -> Self {
		Self::new(ErrorKind::Fatal, message)
	}

	pub fn with_help(mut self, help: impl Into<String>) -> Self {
		self.help = Some(help.into());
		self
	}

	pub fn at(mut self, span: &Span) -> Self {
		if self.span.is_none() {
			self.span = Some(span.clone());
		}
		self
	}

	pub fn with_source_text(mut self, file: &PathBuf, text: &str) -> Self {
		let belongs_here = self.span.as_ref().is_some_and(|span| span.file.as_ref() == file);
		if self.source_code.is_none() && belongs_here {
			let name = file.display().to_string();
			self.source_code = Some(Arc::new(NamedSource::new(name, text.to_string())));
		}
		self
	}

	pub fn with_source_from(mut self, read: impl Fn(&PathBuf) -> Option<String>) -> Self {
		if self.source_code.is_some() {
			return self;
		}
		let Some(span) = &self.span else {
			return self;
		};
		if let Some(text) = read(span.file.as_ref()) {
			let name = span.file.display().to_string();
			self.source_code = Some(Arc::new(NamedSource::new(name, text)));
		}
		self
	}

	pub fn located(&self) -> String {
		match &self.span {
			Some(span) => format!("{span}: {}", self.message),
			None => self.message.clone(),
		}
	}
}

impl Diagnostic for CmakeError {
	fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
		Some(Box::new(self.kind.code()))
	}

	fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
		self.help.as_ref().map(|help| Box::new(help) as Box<dyn fmt::Display>)
	}

	fn source_code(&self) -> Option<&dyn SourceCode> {
		self.source_code.as_ref().map(|source| source.as_ref() as &dyn SourceCode)
	}

	fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
		let span = self.span.as_ref()?;
		self.source_code.as_ref()?;
		let label = LabeledSpan::new(Some("here".to_string()), span.offset, span.length.max(1));
		Some(Box::new(std::iter::once(label)))
	}
}

pub type Result<T> = std::result::Result<T, CmakeError>;
