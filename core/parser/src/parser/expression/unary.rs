//! Unary operator parsing.
//!
//! More information:
//!  - [MDN documentation][mdn]
//!  - [ECMAScript specification][spec]
//!
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Guide/Expressions_and_Operators#Unary
//! [spec]: https://tc39.es/ecma262/#sec-unary-operators

use crate::{
    Error,
    lexer::{Error as LexError, TokenKind},
    parser::{
        AllowAwait, AllowYield, Cursor, OrAbrupt, ParseResult, TokenParser, descend,
        expression::{
            FormalParameterListOrExpression, await_expr::AwaitExpression, update::UpdateExpression,
        },
    },
    source::ReadChar,
};
use boa_ast::{
    Expression, Keyword, Punctuator, Span, Spanned,
    expression::{
        access::PropertyAccess,
        operator::{Unary, unary::UnaryOp},
    },
};
use boa_interner::Interner;

/// Parses a unary expression.
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Guide/Expressions_and_Operators#Unary
/// [spec]: https://tc39.es/ecma262/#prod-UnaryExpression
#[derive(Debug, Clone, Copy)]
pub(in crate::parser) struct UnaryExpression {
    allow_yield: AllowYield,
    allow_await: AllowAwait,
}

impl UnaryExpression {
    /// Creates a new `UnaryExpression` parser.
    pub(in crate::parser) fn new<Y, A>(allow_yield: Y, allow_await: A) -> Self
    where
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
        }
    }
}

impl<R> TokenParser<R> for UnaryExpression
where
    R: ReadChar,
{
    type Output = FormalParameterListOrExpression;

    #[inline]
    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Self::Output> {
        descend(cursor, interner, |cursor, interner| {
            self.parse_inner(cursor, interner)
        })
    }
}

impl UnaryExpression {
    fn parse_inner<R: ReadChar>(
        self,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<FormalParameterListOrExpression> {
        let tok = cursor.peek(0, interner).or_abrupt()?;
        let token_start = tok.span().start();
        let op = match tok.kind() {
            TokenKind::Keyword((Keyword::Delete | Keyword::Void | Keyword::TypeOf, true)) => {
                return Err(Error::general(
                    "Keyword must not contain escaped characters",
                    token_start,
                ));
            }
            TokenKind::Keyword((Keyword::Await, true)) if self.allow_await.0 => {
                return Err(Error::general(
                    "Keyword 'await' must not contain escaped characters",
                    token_start,
                ));
            }
            TokenKind::Keyword((Keyword::Await, false)) if self.allow_await.0 => {
                return Ok(AwaitExpression::new(self.allow_yield)
                    .parse(cursor, interner)?
                    .into());
            }
            TokenKind::Keyword((Keyword::Delete, false)) => UnaryOp::Delete,
            TokenKind::Keyword((Keyword::Void, false)) => UnaryOp::Void,
            TokenKind::Keyword((Keyword::TypeOf, false)) => UnaryOp::TypeOf,
            TokenKind::Punctuator(Punctuator::Add) => UnaryOp::Plus,
            TokenKind::Punctuator(Punctuator::Sub) => UnaryOp::Minus,
            TokenKind::Punctuator(Punctuator::Neg) => UnaryOp::Tilde,
            TokenKind::Punctuator(Punctuator::Not) => UnaryOp::Not,
            _ => {
                return UpdateExpression::new(self.allow_yield, self.allow_await)
                    .parse(cursor, interner);
            }
        };

        cursor.advance(interner);
        let target_start = cursor.peek(0, interner).or_abrupt()?.span().start();
        let target = self.parse(cursor, interner)?.try_into_expression()?;

        if op == UnaryOp::Delete {
            match target.flatten() {
                Expression::Identifier(_) if cursor.strict() => {
                    return Err(Error::lex(LexError::Syntax(
                        "cannot delete variables in strict mode".into(),
                        token_start,
                    )));
                }
                Expression::PropertyAccess(PropertyAccess::Private(_)) => {
                    return Err(Error::lex(LexError::Syntax(
                        "cannot delete private fields".into(),
                        target_start,
                    )));
                }
                _ => {}
            }
        }

        let span = Span::new(token_start, target.span().end());
        Ok(Unary::new(op, target, span).into())
    }
}
