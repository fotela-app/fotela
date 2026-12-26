//! What a picture is made from.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The bytes of an original and, when a decoder that wants a file may read it itself, where it lies
/// or the open file. With neither the decoder gets a copy.
pub trait Source: BufRead + Seek {
    fn file(&self) -> Option<&Path> {
        None
    }
    /// Shares its position with this reader.
    fn opened(&self) -> Option<&File> {
        None
    }
}

impl<R: Read + Seek> Source for BufReader<R> {}
impl<T: AsRef<[u8]>> Source for Cursor<T> {}
impl<S: Source + ?Sized> Source for &mut S {
    fn file(&self) -> Option<&Path> {
        (**self).file()
    }
    fn opened(&self) -> Option<&File> {
        (**self).opened()
    }
}

/// An original that a decoder may read where it lies, if `file` says where or `opened` is that file.
pub struct InPlace<R> {
    reader: BufReader<R>,
    file: Option<PathBuf>,
    opened: Option<File>,
}

impl<R: Read> InPlace<R> {
    pub fn new(reader: R, file: Option<PathBuf>) -> Self {
        let reader = BufReader::new(reader);
        Self {
            reader,
            file,
            opened: None,
        }
    }

    /// `opened` is the file that `reader` reads, and holds nothing but the original.
    pub fn with_opened(self, opened: Option<File>) -> Self {
        Self { opened, ..self }
    }
}

impl<R: Read> Read for InPlace<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buf)
    }
}

impl<R: Read> BufRead for InPlace<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.reader.fill_buf()
    }
    fn consume(&mut self, amount: usize) {
        self.reader.consume(amount)
    }
}

impl<R: Seek> Seek for InPlace<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.reader.seek(to)
    }
}

impl<R: Read + Seek> Source for InPlace<R> {
    fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }
    fn opened(&self) -> Option<&File> {
        self.opened.as_ref()
    }
}
