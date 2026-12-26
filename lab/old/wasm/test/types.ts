// Uses everything in zmash.d.ts. TypeScript has to accept it, and to find something wrong where that is expected.
import { type Bytes, type ErrorCode, type Format, load, type Zmash } from 'zmash';

const zmash: Zmash = await load();
const { compress, decompress, crc32, adler32, minLevel, maxLevel } = zmash;
const formats: Format[] = ['raw', 'zlib', 'gzip'];
const data = new TextEncoder().encode('Hello, hello, hello!');

for (const format of formats) {
	for (let level = minLevel; level <= maxLevel; level++) {
		const packed: Bytes = compress(data, { level, format });
		const out: Uint8Array = decompress(packed, { format, maxSize: data.length });
		if (crc32(out) !== crc32(data) || adler32(out, 1) !== adler32(data)) throw new Error(`${format}, level ${level}`);
	}
}
new Blob([compress(data), decompress(compress(data))]); // This doesn't take an array that could be in shared memory.
try {
	decompress(data);
	throw new Error('this should have failed');
} catch (e) {
	const code: ErrorCode = (e as { code: ErrorCode }).code;
	if (code !== 'BAD_DATA') throw e;
}

// Only for TypeScript: this is never called.
export function wrong() {
	// @ts-expect-error
	compress('text');
	// @ts-expect-error
	compress(data, { format: 'deflate' });
	// @ts-expect-error
	decompress(data, { level: 1 });
	// @ts-expect-error
	crc32();
	// @ts-expect-error
	zmash.maxLevel = 5;
}
console.log('TypeScript: all fine');
