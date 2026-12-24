//! Boa's lexing for ECMAScript spread (...) literals.

use crate::lexer::{Cursor, Error};
use crate::source::ReadChar;
use boa_ast::Punctuator;

/// Spread literal lexing.
///
/// Note: expects for the initializer `'` or `"` to already be consumed from the cursor.
///
/// More information:
///  - [ECMAScript reference][spec]
///  - [MDN documentation][mdn]
///
/// [spec]: https://tc39.es/ecma262/#prod-SpreadElement
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Spread_syntax
#[derive(Debug, Clone, Copy)]
pub(super) struct SpreadLiteral;

impl SpreadLiteral {
    /// Creates a new string literal lexer.
    pub(super) const fn new() -> Self {
        Self
    }

    /// Takes the rest of the dots from the cursor.
    pub(super) fn lex<R>(self, cursor: &mut Cursor<R>) -> Result<Punctuator, Error>
    where
        R: ReadChar,
    {
        // . or ...
        if cursor.next_if(0x2E /* . */)? {
            if cursor.next_if(0x2E /* . */)? {
                Ok(Punctuator::Spread)
            } else {
                Err(Error::syntax(
                    "Expecting Token '.' as part of spread",
                    cursor.pos(),
                ))
            }
        } else {
            Ok(Punctuator::Dot)
        }
    }
}
