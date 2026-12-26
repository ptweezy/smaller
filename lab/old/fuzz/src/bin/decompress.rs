//! Decompresses anything, with all variants of the code, and compares the results with zlib's.
#![no_main]
use zmash_fuzz::util::check::Tester;

zmash_fuzz::target!(fuzz);

/// With plenty of room, and then with just enough, or with a bit less or more
fn fuzz(t: &mut Tester, data: &[u8]) {
    let Some((format, stream, more)) = zmash_fuzz::stream(data) else { return };
    t.choose_places(data);
    let n = t.check(format, &stream, 1 << 20).output.len();
    let room = [n, n.saturating_sub(more), n + 12 * more][more % 3];
    t.check(format, &stream, room);
}
