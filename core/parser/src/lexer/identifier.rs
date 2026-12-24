//! This module implements lexing for identifiers (foo, myvar, etc.) used in ECMAScript.

use crate::lexer::{Cursor, Error, StringLiteral, TokenKind, token::ContainsEscapeSequence};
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

impl Identifier {
    /// Takes the rest of the identifier, keyword or literal from the cursor.
    pub(super) fn lex<R>(
        self,
        cursor: &mut Cursor<R>,
        start_pos: PositionGroup,
        interner: &mut Interner,
    ) -> Result<TokenKind, Error>
    where
        R: ReadChar,
    {
        // Nearly all names are plain ASCII, and those can be looked up right in the source text.
        if self.init != '\\' {
            loop {
                cursor.take_ascii_while(Self::is_ascii_identifier_part);
                match cursor.peek_char()?.map(u8::try_from) {
                    // the bulk version stopped early
                    Some(Ok(b)) if Self::is_ascii_identifier_part(b) => {
                        cursor.next_char()?;
                    }
                    Some(Ok(b'\\' | 0x80..) | Err(_)) => break,
                    _ => {
                        let name = cursor.source_from(start_pos.linear_position());
                        return Ok(Self::keyword_or_literal(name, false).unwrap_or_else(|| {
                            let name = interner.get_or_intern(name);
                            TokenKind::IdentifierName((name, ContainsEscapeSequence(false)))
                        }));
                    }
                }
            }
        }

        let mut name = std::mem::take(&mut cursor.name_buffer);
        name.clear();
        let escaped = if self.init == '\\' {
            Self::take_identifier_name(cursor, start_pos, self.init, &mut name)?
        } else {
            let taken = cursor.source_from(start_pos.linear_position());
            name.extend(String::from_utf16_lossy(taken).bytes());
            Self::take_rest_of_name(cursor, &mut name)?
        };
        let units: Vec<u16> = name_as_str(&name).encode_utf16().collect();
        let kind = Self::keyword_or_literal(&units, escaped).unwrap_or_else(|| {
            let name = interner.get_or_intern(&units[..]);
            TokenKind::IdentifierName((name, ContainsEscapeSequence(escaped)))
        });
        cursor.name_buffer = name;

        Ok(kind)
    }

    /// Gets the token for a name that is not an identifier.
    fn keyword_or_literal(name: &[u16], escaped: bool) -> Option<TokenKind> {
        const MAX_LEN: usize = 10;
        const A: u16 = b'a' as u16;
        const Z: u16 = b'z' as u16;

        // Rules out most names before comparing them with all the keywords.
        if name.len() > MAX_LEN || !matches!(name, [A..=Z, A..=Z, ..]) {
            return None;
        }

        let mut ascii = [0; MAX_LEN];
        for (byte, &unit) in ascii.iter_mut().zip(name) {
            *byte = u8::try_from(unit).ok()?;
        }
        let name = std::str::from_utf8(&ascii[..name.len()]).ok()?;

        Some(match name {
            "true" => TokenKind::BooleanLiteral((true, ContainsEscapeSequence(escaped))),
            "false" => TokenKind::BooleanLiteral((false, ContainsEscapeSequence(escaped))),
            "null" => TokenKind::NullLiteral(ContainsEscapeSequence(escaped)),
            _ => TokenKind::Keyword((name.parse().ok()?, escaped)),
        })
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
        let mut init_escaped = false;
        let init = if init == '\\' && cursor.next_if(0x75 /* u */)? {
            let ch = StringLiteral::take_unicode_escape_sequence(cursor, start_pos.position())?;

            if Self::is_identifier_start(ch) {
                init_escaped = true;
                char::try_from(ch).expect("all identifier starts must be convertible to strings")
            } else {
                return Err(Error::syntax("invalid identifier start", start_pos));
            }
        } else {
            // The caller guarantees that `init` is a valid identifier start
            init
        };
        name.extend_from_slice(init.encode_utf8(&mut [0; 4]).as_bytes());

        Ok(Self::take_rest_of_name(cursor, name)? || init_escaped)
    }

    /// Adds the part of the name that is still in the cursor to `name`, and returns if that part
    /// had any escape sequence.
    fn take_rest_of_name<R>(cursor: &mut Cursor<R>, name: &mut Vec<u8>) -> Result<bool, Error>
    where
        R: ReadChar,
    {
        let mut contains_escaped_chars = false;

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
