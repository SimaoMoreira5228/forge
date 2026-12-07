pub mod ast;
pub mod condition;
pub mod environment;
pub mod error;
pub mod expand;
pub mod interpreter;
pub mod lexer;
pub mod model;
pub mod parser;
pub mod paths;
pub mod variables;

pub use environment::{Environment, ImportedTarget, Package};
pub use error::{CmakeError, ErrorKind, Result, Span};
pub use interpreter::evaluate;
pub use model::{Project, Target, TargetKind};
