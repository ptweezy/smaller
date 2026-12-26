import InC
import zmash

/// Compresses something with every level and format, and decompresses it again. Returns what is wrong, or nil.
public func problem() -> String? {
	if in_c() != 0xcbf4_3926 { return "zmash_crc32 in C" }

	let data = (0..<100_000).map { UInt8(truncatingIfNeeded: ($0 &* $0) >> 9) }
	var crc = ~UInt32(0), a = UInt32(1), b = UInt32(0)
	for byte in data {
		crc ^= UInt32(byte)
		for _ in 0..<8 { crc = crc >> 1 ^ (crc & 1) * 0xedb8_8320 }
		a = (a + UInt32(byte)) % 65521
		b = (b + a) % 65521
	}
	if zmash_crc32(0, data, data.count) != ~crc { return "zmash_crc32" }
	if zmash_adler32(1, data, data.count) != b << 16 | a { return "zmash_adler32" }

	guard let decompressor = zmash_decompressor_new() else { return "zmash_decompressor_new" }
	defer { zmash_decompressor_free(decompressor) }
	for level in ZMASH_MIN_LEVEL...ZMASH_MAX_LEVEL {
		guard let compressor = zmash_compressor_new(level) else { return "zmash_compressor_new, level \(level)" }
		defer { zmash_compressor_free(compressor) }
		for format in [ZMASH_RAW, ZMASH_ZLIB, ZMASH_GZIP] {
			var packed = [UInt8](repeating: 0, count: zmash_compress_bound(format, data.count))
			let size = zmash_compress(compressor, format, data, data.count, &packed, packed.count)
			var out = [UInt8](repeating: 0, count: data.count), read = 0, written = 0
			let status = zmash_decompress(decompressor, format, packed, size, &out, out.count, &read, &written)
			if status != ZMASH_OK || read != size || written != data.count || out != data { return "level \(level), \(format)" }
		}
	}
	return nil
}
