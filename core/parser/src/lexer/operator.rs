//! Boa's lexing for ECMAScript operators (+, - etc.).

use crate::lexer::{Cursor, Error};
use crate::source::ReadChar;
use boa_ast::{PositionGroup, Punctuator};

const CHAR_ASSIGN: u32 = '=' as u32;

/// `vop` tests the next token to see if we're on an assign operation of just a plain binary operation.
///
/// If the next value is not an assignment operation it will pattern match  the provided values and return the corresponding token.
macro_rules! vop {
    ($cursor:ident, $assign_op:expr, $op:expr) => ({
        match $cursor.peek_char()? {
            None => $op,
            Some(CHAR_ASSIGN) => {
                $cursor.next_char()?.expect("= token vanished");
                $assign_op
            }
            Some(_) => $op,
        }
    });
    ($cursor:ident, $assign_op:expr, $op:expr, {$($case:pat => $block:expr), +}) => ({
        match $cursor.peek_char()? {
            None => $op,
            Some(CHAR_ASSIGN) => {
                $cursor.next_char()?.expect("= token vanished");
                $assign_op
            },
            $($case => {
                $cursor.next_char()?.expect("Token vanished");
                $block
            })+,
            Some(_) => $op,
        }
    });
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Operator {
    init: u8,
}

/// Operator lexing.
///
/// Assumes that the cursor has already consumed the operator starting symbol (stored in init).
///
/// More information:
///  - [ECMAScript reference][spec]
///  - [MDN documentation][mdn]
///
/// [spec]: https://tc39.es/ecma262/#sec-ecmascript-language-expressions
/// [mdn]: https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators
impl Operator {
    /// Creates a new operator lexer.
    pub(super) const fn new(init: u8) -> Self {
        Self { init }
    }

    /// Takes the rest of the operator from the cursor.
    pub(super) fn lex<R>(
        self,
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
    ) -> Result<Punctuator, Error>
    where
        R: ReadChar,
    {
        Ok(match self.init {
            b'*' => vop!(cursor, Punctuator::AssignMul, Punctuator::Mul, {
                Some(0x2A /* * */) => vop!(cursor, Punctuator::AssignPow, Punctuator::Exp)
            }),
            b'+' => vop!(cursor, Punctuator::AssignAdd, Punctuator::Add, {
                Some(0x2B /* + */) => Punctuator::Inc
            }),
            b'-' => vop!(cursor, Punctuator::AssignSub, Punctuator::Sub, {
                Some(0x2D /* - */) => Punctuator::Dec
            }),
            b'%' => vop!(cursor, Punctuator::AssignMod, Punctuator::Mod),
            b'|' => vop!(cursor, Punctuator::AssignOr, Punctuator::Or, {
                Some(0x7C /* | */) => vop!(cursor, Punctuator::AssignBoolOr, Punctuator::BoolOr)
            }),
            b'&' => vop!(cursor, Punctuator::AssignAnd, Punctuator::And, {
                Some(0x26 /* & */) => vop!(cursor, Punctuator::AssignBoolAnd, Punctuator::BoolAnd)
            }),
            b'?' => {
                let (first, second) = (cursor.peek_char()?, cursor.peek_n(2)?[1]);
                match first {
                    Some(0x3F /* ? */) => {
                        cursor.next_char()?.expect("? vanished");
                        vop!(cursor, Punctuator::AssignCoalesce, Punctuator::Coalesce)
                    }
                    Some(0x2E /* . */) if !matches!(second, Some(second) if (0x30..=0x39 /* 0..=9 */).contains(&second)) =>
                    {
                        cursor.next_char()?.expect(". vanished");
                        Punctuator::Optional
                    }
                    _ => Punctuator::Question,
                }
            }
            b'^' => vop!(cursor, Punctuator::AssignXor, Punctuator::Xor),
            b'=' => vop!(cursor, if cursor.next_if(0x3D /* = */)? {
                Punctuator::StrictEq
            } else {
                Punctuator::Eq
            }, Punctuator::Assign, {
                Some(0x3E /* > */) => {
                    Punctuator::Arrow
                }
            }),
            b'<' => {
                vop!(cursor, Punctuator::LessThanOrEq, Punctuator::LessThan, {
                    Some(0x3C /* < */) => vop!(cursor, Punctuator::AssignLeftSh, Punctuator::LeftSh)
                })
            }
            b'>' => {
                vop!(cursor, Punctuator::GreaterThanOrEq, Punctuator::GreaterThan, {
                    Some(0x3E /* > */) => vop!(cursor, Punctuator::AssignRightSh, Punctuator::RightSh, {
                        Some(0x3E /* > */) => vop!(cursor, Punctuator::AssignURightSh, Punctuator::URightSh)
                    })
                })
            }
            b'!' => vop!(
                cursor,
                vop!(cursor, Punctuator::StrictNotEq, Punctuator::NotEq),
                Punctuator::Not
            ),
            b'~' => Punctuator::Neg,
            op => {
                return Err(Error::unexpected(
                    char::from(op),
                    "expected valid operator",
                    start_pos.position(),
                ));
            }
        })
    }
}
