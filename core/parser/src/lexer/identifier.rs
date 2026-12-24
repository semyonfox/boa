//! This module implements lexing for identifiers (foo, myvar, etc.) used in ECMAScript.

use crate::lexer::{
    Cursor, Error, StringLiteral, Token, TokenKind, Tokenizer, token::ContainsEscapeSequence,
};
use crate::source::ReadChar;
use boa_ast::PositionGroup;
use boa_interner::Interner;
use icu_properties::props::{IdContinue, IdStart};
use icu_properties::{CodePointSetData, CodePointSetDataBorrowed};
/// Identifier lexing.
///
/// More information:
///  - [ECMAScript reference][spec]
///  - [MDN documentation][mdn]
///
/// [spec]: https://tc39.es/ecma262/#prod-Identifier
/// [mdn]: https://developer.mozilla.org/en-US/docs/Glossary/Identifier
#[derive(Debug, Clone, Copy)]
pub(super) struct Identifier {
    init: char,
}

impl Identifier {
    /// Creates a new identifier/keyword lexer.
    pub(super) const fn new(init: char) -> Self {
        Self { init }
    }

    /// Checks if a character is `IdentifierStart` as per ECMAScript standards.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-names-and-keywords
    pub(super) fn is_identifier_start(ch: u32) -> bool {
        const ID_START: CodePointSetDataBorrowed<'static> = CodePointSetData::new::<IdStart>();
        if let Ok(ch @ 0..=0x7F) = u8::try_from(ch) {
            return ch.is_ascii_alphabetic() || matches!(ch, b'$' | b'_');
        }
        ID_START.contains32(ch)
    }

    /// Checks if a character is `IdentifierPart` as per ECMAScript standards.
    ///
    /// More information:
    ///  - [ECMAScript reference][spec]
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-names-and-keywords
    fn is_identifier_part(ch: u32) -> bool {
        const ID_CONTINUE: CodePointSetDataBorrowed<'static> =
            CodePointSetData::new::<IdContinue>();
        if let Ok(ch @ 0..=0x7F) = u8::try_from(ch) {
            return Self::is_ascii_identifier_part(ch);
        }
        matches!(ch, 0x200C /* <ZWNJ> */ | 0x200D /* <ZWJ> */) || ID_CONTINUE.contains32(ch)
    }

    const fn is_ascii_identifier_part(b: u8) -> bool {
        const TABLE: [bool; 256] = {
            let mut table = [false; 256];
            let mut b = 0;
            while b < 128 {
                #[allow(clippy::cast_possible_truncation)]
                let c = b as u8;
                table[b] = c.is_ascii_alphanumeric() || c == b'$' || c == b'_';
                b += 1;
            }
            table
        };
        TABLE[b as usize]
    }
}

impl<R> Tokenizer<R> for Identifier {
    fn lex(
        &mut self,
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
        interner: &mut Interner,
    ) -> Result<Token, Error>
    where
        R: ReadChar,
    {
        let mut buffer = std::mem::take(&mut cursor.name_buffer);
        buffer.clear();
        let contains_escaped_chars =
            Self::take_identifier_name(cursor, start_pos, self.init, &mut buffer)?;
        let identifier_name = name_as_str(&buffer);

        // Rules out most names before comparing them with all the keywords.
        let may_be_keyword =
            matches!(buffer[..], [b'a'..=b'y', b'a'..=b'z', ..]) && buffer.len() <= 10;

        let keyword = may_be_keyword.then(|| identifier_name.parse().ok());

        let token_kind = match keyword.flatten() {
            Some(keyword) => TokenKind::Keyword((keyword, contains_escaped_chars)),
            None if identifier_name == "true" => {
                TokenKind::BooleanLiteral((true, ContainsEscapeSequence(contains_escaped_chars)))
            }
            None if identifier_name == "false" => {
                TokenKind::BooleanLiteral((false, ContainsEscapeSequence(contains_escaped_chars)))
            }
            None if identifier_name == "null" => {
                TokenKind::NullLiteral(ContainsEscapeSequence(contains_escaped_chars))
            }
            None => TokenKind::IdentifierName((
                interner.get_or_intern(identifier_name),
                ContainsEscapeSequence(contains_escaped_chars),
            )),
        };
        cursor.name_buffer = buffer;

        Ok(Token::new_by_position_group(
            token_kind,
            start_pos,
            cursor.pos_group(),
        ))
    }
}

/// Gets the name that [`Identifier::take_identifier_name`] put in `name`.
pub(super) fn name_as_str(name: &[u8]) -> &str {
    std::str::from_utf8(name).expect("only whole characters are added")
}

impl Identifier {
    /// Adds the name of the identifier to `name`, and returns if it had any escape sequence.
    pub(super) fn take_identifier_name<R>(
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
        init: char,
        name: &mut Vec<u8>,
    ) -> Result<bool, Error>
    where
        R: ReadChar,
    {
        let mut contains_escaped_chars = false;
        let init = if init == '\\' && cursor.next_if(0x75 /* u */)? {
            let ch = StringLiteral::take_unicode_escape_sequence(cursor, start_pos.position())?;

            if Self::is_identifier_start(ch) {
                contains_escaped_chars = true;
                char::try_from(ch).expect("all identifier starts must be convertible to strings")
            } else {
                return Err(Error::syntax("invalid identifier start", start_pos));
            }
        } else {
            // The caller guarantees that `init` is a valid identifier start
            init
        };
        name.extend_from_slice(init.encode_utf8(&mut [0; 4]).as_bytes());

        loop {
            #[allow(clippy::cast_possible_truncation)]
            name.extend(
                cursor
                    .take_ascii_while(Self::is_ascii_identifier_part)
                    .iter()
                    .map(|&unit| unit as u8),
            );

            let ch = match cursor.peek_char()? {
                Some(0x005C /* \ */) if cursor.peek_n(2)?[1] == Some(0x75) /* u */ => {
                    let pos = cursor.pos();
                    let _next = cursor.next_char();
                    let _next = cursor.next_char();
                    let ch = StringLiteral::take_unicode_escape_sequence(cursor, pos)?;

                    if Self::is_identifier_part(ch) {
                        contains_escaped_chars = true;
                        ch
                    } else {
                        return Err(Error::Syntax("invalid identifier part".into(), pos));
                    }
                }
                Some(ch) if Self::is_identifier_part(ch) => {
                    cursor.next_char()?;
                    ch
                },
                _ => break,
            };

            let ch = char::try_from(ch).expect("checked character value");
            name.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        }

        Ok(contains_escaped_chars)
    }
}
