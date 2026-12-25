//! A small zip writer: deflated files in memory, for archives well below the 4 GiB limits.

use std::io::Write;

use flate2::write::DeflateEncoder;
use flate2::Compression;

use crate::error::Result;
use crate::sevenz::crc::crc32;

const LOCAL_HEADER: u32 = 0x0403_4B50;
const CENTRAL_HEADER: u32 = 0x0201_4B50;
const END_OF_CENTRAL: u32 = 0x0605_4B50;
const VERSION: u16 = 20;
const UTF8_NAMES: u16 = 1 << 11;
const DEFLATED: u16 = 8;

/// DOS date and time of 1980-01-01; the report names its own times.
const DOS_TIME: u32 = 0x0021_0000;

#[derive(Default)]
pub struct ZipWriter {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl ZipWriter {
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(9));
        encoder.write_all(data)?;
        let packed = encoder.finish()?;

        let offset = self.out.len() as u32;
        let mut fields = Vec::new();
        for value in [VERSION, UTF8_NAMES, DEFLATED] {
            fields.extend(value.to_le_bytes());
        }
        for value in [DOS_TIME, crc32(data), packed.len() as u32, data.len() as u32] {
            fields.extend(value.to_le_bytes());
        }
        fields.extend((name.len() as u16).to_le_bytes());
        fields.extend(0u16.to_le_bytes());

        self.out.extend(LOCAL_HEADER.to_le_bytes());
        self.out.extend(&fields);
        self.out.extend(name.as_bytes());
        self.out.extend(&packed);

        self.central.extend(CENTRAL_HEADER.to_le_bytes());
        self.central.extend(VERSION.to_le_bytes());
        self.central.extend(&fields);
        self.central.extend([0; 10]);
        self.central.extend(offset.to_le_bytes());
        self.central.extend(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Vec<u8> {
        let start = self.out.len() as u32;
        self.out.extend(&self.central);
        self.out.extend(END_OF_CENTRAL.to_le_bytes());
        self.out.extend([0; 4]);
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(self.count.to_le_bytes());
        self.out.extend((self.central.len() as u32).to_le_bytes());
        self.out.extend(start.to_le_bytes());
        self.out.extend([0; 2]);
        self.out
    }
}

/// The files of an archive written by [`ZipWriter`].
#[cfg(test)]
pub(crate) fn read_back(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;

    let num = |at: usize, len: usize| zip[at..at + len].iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
    let end = zip.len() - 22;
    assert_eq!(num(end, 4), END_OF_CENTRAL as usize);
    let mut at = num(end + 16, 4);
    let mut files = Vec::new();
    for _ in 0..num(end + 10, 2) {
        assert_eq!(num(at, 4), CENTRAL_HEADER as usize);
        let (crc, packed, size, name_len, local) = (num(at + 16, 4), num(at + 20, 4), num(at + 24, 4), num(at + 28, 2), num(at + 42, 4));
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(num(local, 4), LOCAL_HEADER as usize);
        let from = local + 30 + name_len;
        let mut data = Vec::new();
        flate2::read::DeflateDecoder::new(&zip[from..from + packed]).read_to_end(&mut data).unwrap();
        assert_eq!((data.len(), crc32(&data) as usize), (size, crc));
        files.push((name, data));
        at += 46 + name_len;
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back_as_they_went_in() {
        let mut zip = ZipWriter::default();
        zip.add("a.txt", b"hello hello hello hello").unwrap();
        zip.add("empty.log", b"").unwrap();
        let files = read_back(&zip.finish());
        assert_eq!(files, vec![("a.txt".to_string(), b"hello hello hello hello".to_vec()), ("empty.log".to_string(), Vec::new())]);
    }
}
