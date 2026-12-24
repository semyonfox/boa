use super::ReadChar;
use std::io::{self, ErrorKind, Read};

/// How many bytes to ask the reader for at a time.
const CHUNK_SIZE: usize = 1024;

/// Input for UTF-8 encoded sources.
#[derive(Debug)]
pub struct UTF8Input<R> {
    input: R,
    /// Bytes that were read from `input`, of which `chunk[pos..len]` are still to be used.
    chunk: Box<[u8]>,
    pos: usize,
    len: usize,
}

impl<R: Read> UTF8Input<R> {
    /// Creates a new `UTF8Input` from a UTF-8 encoded source.
    pub(crate) fn new(iter: R) -> Self {
        Self {
            input: iter,
            chunk: vec![0; CHUNK_SIZE].into_boxed_slice(),
            pos: 0,
            len: 0,
        }
    }
}

impl<R: Read> UTF8Input<R> {
    /// Retrieves the next byte
    #[inline]
    fn next_byte(&mut self) -> io::Result<Option<u8>> {
        if self.pos == self.len {
            self.fill()?;
        }
        let byte = self.chunk[..self.len].get(self.pos).copied();
        self.pos += usize::from(byte.is_some());
        Ok(byte)
    }

    /// Replaces the used up chunk with the next one, which is empty at the end of the input.
    #[cold]
    fn fill(&mut self) -> io::Result<()> {
        self.pos = 0;
        self.len = 0;
        self.len = loop {
            match self.input.read(&mut self.chunk) {
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                result => break result?.min(self.chunk.len()),
            }
        };
        Ok(())
    }

    /// Reads the rest of a character that starts with the non ASCII byte `x`.
    #[inline(never)]
    fn finish_char(&mut self, x: u8) -> io::Result<u32> {
        // Decode from a byte combination out of: [[[x y] z] w]
        // NOTE: Performance is sensitive to the exact formulation here
        let init = utf8_first_byte(x, 2);
        let y = self.next_byte()?.unwrap_or(0);
        let mut ch = utf8_acc_cont_byte(init, y);
        if x >= 0xE0 {
            // [[x y z] w] case
            // 5th bit in 0xE0 .. 0xEF is always clear, so `init` is still valid
            let z = self.next_byte()?.unwrap_or(0);
            let y_z = utf8_acc_cont_byte(u32::from(y & CONT_MASK), z);
            ch = (init << 12) | y_z;
            if x >= 0xF0 {
                // [x y z w] case
                // use only the lower 3 bits of `init`
                let w = self.next_byte()?.unwrap_or(0);
                ch = ((init & 7) << 18) | utf8_acc_cont_byte(y_z, w);
            }
        }

        Ok(ch)
    }
}

impl<R: Read> ReadChar for UTF8Input<R> {
    /// Retrieves the next unchecked char in u32 code point.
    #[inline]
    fn next_char(&mut self) -> io::Result<Option<u32>> {
        // Decode UTF-8
        let x = match self.next_byte()? {
            Some(b) if b >= 128 => b,         // UTF-8 codepoint
            b => return Ok(b.map(u32::from)), // ASCII or None
        };

        self.finish_char(x).map(Some)
    }

    #[inline]
    fn peek_ascii(&self) -> Option<u8> {
        self.chunk[..self.len]
            .get(self.pos)
            .copied()
            .filter(u8::is_ascii)
    }

    #[inline]
    fn take_ascii_while<F>(&mut self, pred: F, out: &mut Vec<u16>)
    where
        F: Fn(u8) -> bool,
    {
        let rest = &self.chunk[self.pos..self.len];
        let len = rest
            .iter()
            .position(|&b| !(b.is_ascii() && pred(b)))
            .unwrap_or(rest.len());

        out.extend(rest[..len].iter().copied().map(u16::from));
        self.pos += len;
    }
}

/// Mask of the value bits of a continuation byte.
const CONT_MASK: u8 = 0b0011_1111;

/// Returns the initial codepoint accumulator for the first byte.
/// The first byte is special, only want bottom 5 bits for width 2, 4 bits
/// for width 3, and 3 bits for width 4.
fn utf8_first_byte(byte: u8, width: u32) -> u32 {
    u32::from(byte & (0x7F >> width))
}

/// Returns the value of `ch` updated with continuation byte `byte`.
fn utf8_acc_cont_byte(ch: u32, byte: u8) -> u32 {
    (ch << 6) | u32::from(byte & CONT_MASK)
}
