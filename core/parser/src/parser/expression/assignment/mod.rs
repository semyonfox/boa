//! Assignment operator parsing.
//!
//! More information:
//!  - [MDN documentation][mdn]
//!  - [ECMAScript specification][spec]
//!
//! [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
//! [spec]: https://tc39.es/ecma262/#sec-assignment-operators

mod arrow_function;
mod async_arrow_function;
mod conditional;
mod exponentiation;
mod r#yield;

use crate::{
    Error,
    lexer::{Error as LexError, InputElement, TokenKind},
    parser::{
        AllowAwait, AllowIn, AllowYield, Cursor, OrAbrupt, ParseResult, TokenParser, descend,
        expression::{
            FormalParameterListOrExpression,
            assignment::{
                arrow_function::{ArrowFunction, ConciseBody},
                async_arrow_function::AsyncArrowFunction,
                conditional::ConditionalExpression,
                r#yield::YieldExpression,
            },
            primary::parse_lone_operand,
        },
        name_in_lexically_declared_names,
    },
    source::ReadChar,
};
use boa_ast::{
    Expression, Keyword, LinearSpan, Position, Punctuator, Span, Spanned,
    expression::{
        Identifier,
        operator::assign::{Assign, AssignOp, AssignTarget},
    },
    function::FormalParameterList,
    operations::{ContainsSymbol, bound_names, contains, lexically_declared_names},
};
use boa_interner::Interner;

pub(super) use exponentiation::ExponentiationExpression;

/// Assignment expression parsing.
///
/// This can be one of the following:
///
///  - [`ConditionalExpression`](../conditional_operator/struct.ConditionalExpression.html)
///  - `YieldExpression`
///  - [`ArrowFunction`](../../function/arrow_function/struct.ArrowFunction.html)
///  - `AsyncArrowFunction`
///  - [`LeftHandSideExpression`][lhs] `=` `AssignmentExpression`
///  - [`LeftHandSideExpression`][lhs] `AssignmentOperator` `AssignmentExpression`
///
/// More information:
///  - [MDN documentation][mdn]
///  - [ECMAScript specification][spec]
///
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Assignment_Operators#Assignment
/// [spec]: https://tc39.es/ecma262/#prod-AssignmentExpression
/// [lhs]: ../lhs_expression/struct.LeftHandSideExpression.html
#[derive(Debug, Clone, Copy)]
pub(in crate::parser) struct AssignmentExpression {
    allow_in: AllowIn,
    allow_yield: AllowYield,
    allow_await: AllowAwait,
}

impl AssignmentExpression {
    /// Creates a new `AssignmentExpression` parser.
    pub(in crate::parser) fn new<I, Y, A>(allow_in: I, allow_yield: Y, allow_await: A) -> Self
    where
        I: Into<AllowIn>,
        Y: Into<AllowYield>,
        A: Into<AllowAwait>,
    {
        Self {
            allow_in: allow_in.into(),
            allow_yield: allow_yield.into(),
            allow_await: allow_await.into(),
        }
    }
}

impl<R> TokenParser<R> for AssignmentExpression
where
    R: ReadChar,
{
    type Output = Expression;

    fn parse(self, cursor: &mut Cursor<R>, interner: &mut Interner) -> ParseResult<Self::Output> {
        cursor.set_goal(InputElement::RegExp);

        let ends_expression = |punctuator| {
            matches!(
                punctuator,
                Punctuator::CloseParen
                    | Punctuator::Comma
                    | Punctuator::Semicolon
                    | Punctuator::CloseBracket
                    | Punctuator::CloseBlock
                    | Punctuator::Colon
            )
        };
        if let Some(operand) = parse_lone_operand(
            self.allow_yield,
            self.allow_await,
            ends_expression,
            cursor,
            interner,
        )? {
            return operand.try_into_expression();
        }

        descend(cursor, interner, |cursor, interner| {
            self.parse_inner(cursor, interner)
        })
    }
}

impl AssignmentExpression {
    fn parse_inner<R: ReadChar>(
        self,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<Expression> {
        match cursor.peek(0, interner).or_abrupt()?.kind() {
            // [+Yield]YieldExpression[?In, ?Await]
            TokenKind::Keyword((Keyword::Yield, _)) if self.allow_yield.0 => {
                return YieldExpression::new(self.allow_in, self.allow_await)
                    .parse(cursor, interner);
            }
            // ArrowFunction[?In, ?Yield, ?Await] -> ArrowParameters[?Yield, ?Await] -> BindingIdentifier[?Yield, ?Await]
            TokenKind::IdentifierName(_)
            | TokenKind::Keyword((Keyword::Yield | Keyword::Await, _)) => {
                cursor.set_goal(InputElement::Div);

                // Because we already peeked the identifier token, there may be a line terminator before the identifier token.
                // In that case we have to skip an additional token on the next peek.
                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };
                if let Some(tok) = cursor.peek_no_skip_line_term(skip_n, interner)?
                    && tok.kind() == &TokenKind::Punctuator(Punctuator::Arrow)
                {
                    return ArrowFunction::new(self.allow_in, self.allow_yield, self.allow_await)
                        .parse(cursor, interner)
                        .map(Expression::from);
                }
            }
            //  AsyncArrowFunction[?In, ?Yield, ?Await]
            TokenKind::Keyword((Keyword::Async, false)) => {
                let skip_n = if cursor.peek_is_line_terminator(0, interner).or_abrupt()? {
                    2
                } else {
                    1
                };

                let (is_paren, is_name) = match cursor.peek(1, interner).or_abrupt()?.kind() {
                    TokenKind::Punctuator(Punctuator::OpenParen) => (true, false),
                    TokenKind::IdentifierName(_)
                    | TokenKind::Keyword((Keyword::Yield | Keyword::Await | Keyword::Of, _)) => {
                        (false, true)
                    }
                    _ => (false, false),
                };
                if !cursor
                    .peek_is_line_terminator(skip_n, interner)
                    .or_abrupt()?
                    && (is_paren
                        || (is_name
                            && matches!(
                                cursor.peek(2, interner).or_abrupt()?.kind(),
                                TokenKind::Punctuator(Punctuator::Arrow)
                            )))
                {
                    return Ok(AsyncArrowFunction::new(self.allow_in, self.allow_yield)
                        .parse(cursor, interner)?
                        .into());
                }
            }
            _ => {}
        }

        cursor.set_goal(InputElement::Div);

        let peek_token = cursor.peek(0, interner).or_abrupt()?;
        let position = peek_token.span().start();
        let start_linear_span = peek_token.linear_span();
        let lhs = ConditionalExpression::new(self.allow_in, self.allow_yield, self.allow_await)
            .parse(cursor, interner)?;

        // If the left hand side is a parameter list, we must parse an arrow function.
        let lhs = match lhs {
            FormalParameterListOrExpression::FormalParameterList {
                fpl: parameters, ..
            } => {
                return self.parse_arrow_body(
                    parameters,
                    position,
                    start_linear_span,
                    cursor,
                    interner,
                );
            }
            FormalParameterListOrExpression::Expression(expression) => expression,
        };

        let Some(tok) = cursor.peek(0, interner)? else {
            return Ok(lhs);
        };
        let tok_start = tok.span().start();
        let TokenKind::Punctuator(punctuator) = *tok.kind() else {
            return Ok(lhs);
        };
        let Some(op) = punctuator.as_assign_op() else {
            return Ok(lhs);
        };
        cursor.advance(interner);

        let (target, name) = assign_target(lhs, op, cursor.strict(), tok_start)?;
        let mut rhs = self.parse(cursor, interner)?;
        if let Some(name) = name {
            rhs.set_anonymous_function_definition_name(&name);
        }
        Ok(Assign::new(op, target, rhs).into())
    }

    /// Parses the rest of an arrow function whose parameters were read as a parenthesised expression.
    ///
    /// Not inlined, to keep it out of the stack frame of every nested assignment.
    #[inline(never)]
    fn parse_arrow_body<R: ReadChar>(
        self,
        parameters: FormalParameterList,
        position: Position,
        start_linear_span: LinearSpan,
        cursor: &mut Cursor<R>,
        interner: &mut Interner,
    ) -> ParseResult<Expression> {
        cursor.peek_expect_no_lineterminator(0, "arrow function", interner)?;

        cursor.expect(
            TokenKind::Punctuator(Punctuator::Arrow),
            "arrow function",
            interner,
        )?;
        let arrow = cursor.arrow();
        cursor.set_arrow(true);
        let body = ConciseBody::new(self.allow_in).parse(cursor, interner)?;
        cursor.set_arrow(arrow);

        // Early Error: ArrowFormalParameters are UniqueFormalParameters.
        if parameters.has_duplicates() {
            return Err(Error::lex(LexError::Syntax(
                "Duplicate parameter name not allowed in this context".into(),
                position,
            )));
        }

        // Early Error: It is a Syntax Error if ArrowParameters Contains YieldExpression is true.
        if contains(&parameters, ContainsSymbol::YieldExpression) {
            return Err(Error::lex(LexError::Syntax(
                "Yield expression not allowed in this context".into(),
                position,
            )));
        }

        // Early Error: It is a Syntax Error if ArrowParameters Contains AwaitExpression is true.
        if contains(&parameters, ContainsSymbol::AwaitExpression) {
            return Err(Error::lex(LexError::Syntax(
                "Await expression not allowed in this context".into(),
                position,
            )));
        }

        // Early Error: It is a Syntax Error if ConciseBodyContainsUseStrict of ConciseBody is true
        // and IsSimpleParameterList of ArrowParameters is false.
        if body.strict() && !parameters.is_simple() {
            return Err(Error::lex(LexError::Syntax(
                "Illegal 'use strict' directive in function with non-simple parameter list".into(),
                position,
            )));
        }

        // It is a Syntax Error if any element of the BoundNames of ArrowParameters
        // also occurs in the LexicallyDeclaredNames of ConciseBody.
        // https://tc39.es/ecma262/#sec-arrow-function-definitions-static-semantics-early-errors
        name_in_lexically_declared_names(
            &bound_names(&parameters),
            &lexically_declared_names(&body),
            position,
            interner,
        )?;

        let linear_pos_end = body.linear_pos_end();
        let linear_span = start_linear_span.union(linear_pos_end);

        let body_span_end = body.span().end();
        Ok(boa_ast::function::ArrowFunction::new(
            None,
            parameters,
            body,
            linear_span,
            Span::new(position, body_span_end),
        )
        .into())
    }
}

/// Gets the target of an assignment, and the name it gives to an anonymous function.
///
/// Not inlined, to keep it out of the stack frame of every nested assignment.
#[inline(never)]
fn assign_target(
    lhs: Expression,
    op: AssignOp,
    strict: bool,
    position: Position,
) -> ParseResult<(AssignTarget, Option<Identifier>)> {
    let lhs_name = if let Expression::Identifier(ident) = lhs {
        Some(ident)
    } else {
        None
    };
    let target = if op == AssignOp::Assign {
        AssignTarget::from_expression(lhs, strict)
    } else {
        AssignTarget::from_expression_simple(lhs, strict)
    };
    let Some(target) = target else {
        return Err(Error::lex(LexError::Syntax(
            "Invalid left-hand side in assignment".into(),
            position,
        )));
    };

    let name = match (op, &target) {
        (AssignOp::Assign, _) => lhs_name,
        (
            AssignOp::BoolAnd | AssignOp::BoolOr | AssignOp::Coalesce,
            AssignTarget::Identifier(ident),
        ) => Some(*ident),
        _ => None,
    };
    Ok((target, name))
}
