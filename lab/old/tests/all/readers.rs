//! Tests of the reader on top of the decompression in pieces, which needs the standard library
use crate::util::check::FORMATS;
use crate::util::data;
use crate::util::harness::random_cases;
use crate::util::random;
use crate::util::rng::Rng;
use crate::util::stream::wrap;
use crate::util::subject;
use std::io::{BufRead, BufReader, ErrorKind, Read, Result};
use zmash::{DecompressReader, Format};

/// Gives out a bit at a time, and sometimes says that it was interrupted.
struct Slow<'a> {
    data: &'a [u8],
    most: usize,
    rng: Rng,
}
impl Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        if self.rng.one_in(10) {
            return Err(ErrorKind::Interrupted.into());
        }
        let n = (1 + self.rng.skewed(self.most)).min(buffer.len());
        (&mut self.data).take(n as u64).read(buffer)
    }
}
fn slow<'a>(r: &mut Rng, data: &'a [u8]) -> BufReader<Slow<'a>> {
    let (most, buffer) = (1 + r.skewed(100_000), 1 + r.skewed(10_000));
    BufReader::with_capacity(buffer, Slow { data, most, rng: Rng::new(r.next64()) })
}

#[test]
fn members_and_ends() {
    if !subject::is_crate() {
        return;
    }
    random_cases(200, |t| {
        let r = &mut t.rng;
        let format = r.pick(&FORMATS);
        let (mut file, mut plain, mut ends) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..if format == Format::Gzip { r.range(1, 5) } else { 1 } {
            let max = r.pick(&[0, 10, 300, 3000, 100_000, 300_000]);
            let s = random::valid(r, max);
            file.extend(wrap(format, &s.bytes, &s.out));
            plain.extend(s.out);
            ends.push(file.len());
        }
        let (size, count) = (file.len(), r.skewed(1000));
        // There can be zeros behind gzip members, and anything behind other streams.
        let behind = if format == Format::Gzip { vec![0; count] } else { data::any(r, count) };
        file.extend(&behind);

        let mut reader = DecompressReader::new(format, slow(r, &file));
        let mut out = Vec::new();
        loop {
            let mut buffer = vec![0; r.skewed(300_000)];
            let before = out.len();
            // The end is where there is room, but nothing more comes.
            let end = if r.one_in(2) {
                let end = !buffer.is_empty();
                reader.read(&mut buffer).map(|n| {
                    out.extend(&buffer[..n]);
                    end && n == 0
                })
            } else {
                let chunk = reader.fill_buf().map(|chunk| {
                    out.extend(&chunk[..r.below(chunk.len() + 1)]);
                    chunk.is_empty()
                });
                reader.consume(out.len() - before);
                chunk
            };
            match end {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => assert_eq!(e.kind(), ErrorKind::Interrupted),
            }
        }
        assert!(out == plain, "wrong output");
        let is_behind = |mut from: BufReader<Slow>| {
            let mut rest = Vec::new();
            from.read_to_end(&mut rest).unwrap();
            let right = if format == Format::Gzip { &[] } else { &behind[..] };
            assert!(rest == right, "the other reader isn't behind the end");
        };
        is_behind(reader.replace(slow(r, &file)));

        // The same reader once more, and one with a file that has been cut off
        out.clear();
        reader.read_to_end(&mut out).unwrap();
        assert!(out == plain, "wrong output from a reader that isn't new");
        is_behind(reader.into_inner());
        out.clear();
        let n = r.below(size);
        match DecompressReader::new(format, slow(r, &file[..n])).read_to_end(&mut out) {
            Ok(_) => assert!(ends.contains(&n), "it doesn't notice that the end is missing"),
            Err(e) => assert_eq!(e.kind(), ErrorKind::UnexpectedEof),
        }
        assert!(plain.starts_with(&out));
        if format == Format::Gzip {
            file.push(1);
            file.extend([0; 10]);
            out.clear();
            let e = DecompressReader::new(format, slow(r, &file)).read_to_end(&mut out).unwrap_err();
            assert!(e.kind() == ErrorKind::InvalidData && out == plain);
        }
    });
}
