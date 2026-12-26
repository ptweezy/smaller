// Tests zmash.js with random data, beside the zlib that the browser, Node.js, Deno or Bun has:
//	node wasm/test/run.mjs here test.mjs FOLDER [ROUNDS [SEED]]

const WEB = { raw: 'deflate-raw', zlib: 'deflate', gzip: 'gzip' };
const FORMATS = Object.keys(WEB);

async function through(stream, data) {
	return new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(stream)).arrayBuffer());
}
const theirCompress = (format, data) => through(new CompressionStream(WEB[format]), data);
const theirDecompress = (format, data) => through(new DecompressionStream(WEB[format]), data);

export async function main({ load, args, log }) {
	const rounds = Number(args[0] ?? 500), seed = Number(args[1] ?? 1);
	const zlib = globalThis.process?.getBuiltinModule?.('node:zlib'); // It can make more kinds of streams than CompressionStream.
	let state = Math.imul(seed, 0x9e3779b9) | 1, failures = 0, where = '';
	// A random number below n
	const rnd = (n) => {
		state ^= state << 13;
		state ^= state >>> 17;
		state ^= state << 5;
		return Math.floor(((state >>> 0) / 2 ** 32) * n);
	};
	const check = (ok, what) => {
		if (!ok && ++failures <= 20) log(`wrong: ${what} (${where})`);
	};
	const equal = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
	const join = (...parts) => {
		const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
		let at = 0;
		for (const p of parts) all.set(p, at), (at += p.length);
		return all;
	};
	// The code of the error that this throws, or its class if it has no code
	const error = (f) => {
		try {
			f();
		} catch (e) {
			return e.code ?? e.name;
		}
		return 'none';
	};

	function randomData(size) {
		const kind = rnd(7), period = 1 + rnd(rnd(2) ? 40000 : 40), letters = 1 + rnd(256);
		// It is somewhere in a larger buffer.
		const at = rnd(9), data = new Uint8Array(size + at + rnd(9)).subarray(at, at + size);
		if (kind === 5) return data;
		for (let i = 0; i < size; i++) {
			const back = kind === 4 ? 1 + rnd(Math.min(i, 32768)) : period;
			if (kind >= 3 && i >= back && rnd(kind === 3 ? 1000 : 9)) {
				for (let n = 3 + rnd(kind === 3 ? 3000 : 30); n && i < size; n--, i++) data[i] = data[i - back];
				i--;
			} else {
				data[i] = kind === 0 ? rnd(256) : kind === 1 ? rnd(letters) : 97 + rnd(1 + rnd(26));
			}
		}
		return data;
	}
	const randomSize = () => [() => rnd(20), () => rnd(300), () => rnd(5000), () => rnd(200000)][rnd(4)]();

	const zmash = await load();
	const { compress, decompress, crc32, adler32, minLevel, maxLevel } = zmash;
	const text = new TextEncoder().encode('123456789');

	where = 'fixed tests';
	check(minLevel === 0 && maxLevel >= 1, 'the levels');
	check(crc32(text) === 0xcbf43926 && crc32(new Uint8Array(0)) === 0 && crc32(new Uint8Array(0), 5) === 5, 'crc32');
	check(adler32(text) === 0x91e01de && adler32(new Uint8Array(0)) === 1 && adler32(new Uint8Array(0), 5) === 5, 'adler32');
	for (const wrong of ['text', text.buffer, null, undefined, 5, [1, 2], new Uint16Array(2)]) {
		for (const f of [compress, decompress, crc32, adler32]) check(error(() => f(wrong)) === 'TypeError', `an error for ${wrong}`);
	}
	for (const format of ['deflate', 'toString', '', 0, null]) {
		check(error(() => compress(text, { format })) === 'TypeError', `an error for the format ${format}`);
		check(error(() => decompress(text, { format })) === 'TypeError', `an error for the format ${format}`);
	}
	for (const level of [minLevel - 1, maxLevel + 1, 0.5, '1', NaN, null])
		check(error(() => compress(text, { level })) === 'RangeError', `an error for level ${level}`);
	for (const maxSize of [-1, NaN]) check(error(() => decompress(text, { maxSize })) === 'RangeError', `an error for maxSize ${maxSize}`);
	check(equal(decompress(compress(text)), text), 'the default settings');
	check(compress(text)[0] === 0x1f, 'gzip is the default');

	for (let round = 0; round < rounds && failures < 20; round++) {
		const format = FORMATS[rnd(3)], level = minLevel + (round % (maxLevel - minLevel + 1));
		const data = randomData(randomSize()), n = data.length;
		where = `seed ${seed}, round ${round}: ${n} bytes, ${format}, level ${level}`;

		const packed = compress(data, { level, format });
		check(packed.byteOffset === 0 && packed.buffer.byteLength === packed.length, 'the output has its own memory');
		check(equal(compress(data, { level, format }), packed), 'the same output again');
		check(equal(await theirDecompress(format, packed), data), 'they decompress our data');
		check(equal(decompress(packed, { format }), data), 'we decompress our data');

		const theirs = zlib && rnd(2)
			? zlib[{ raw: 'deflateRawSync', zlib: 'deflateSync', gzip: 'gzipSync' }[format]](data, { level: rnd(10), strategy: rnd(5), memLevel: 1 + rnd(9), windowBits: 9 + rnd(7) })
			: await theirCompress(format, data);
		check(equal(decompress(theirs, { format }), data), 'we decompress their data');
		check(equal(decompress(theirs, { format, maxSize: n + rnd(3) }), data), 'maxSize is just enough');
		if (n) check(error(() => decompress(theirs, { format, maxSize: rnd(n) })) === 'TOO_LARGE', 'maxSize is too small');
		check(error(() => decompress(theirs.subarray(0, rnd(theirs.length)), { format })) === 'TRUNCATED', 'the end is missing');
		for (const tail of [[0], [0, 0, 0], new Uint8Array(9), [97], [0x1f, 0]])
			check(error(() => decompress(join(theirs, tail), { format })) === 'BAD_DATA', `${tail} behind the stream`);
		// This is how another member of a gzip file begins.
		for (const tail of [[0x1f], [0x1f, 0x8b, 8]])
			check(error(() => decompress(join(theirs, tail), { format })) === (format === 'gzip' ? 'TRUNCATED' : 'BAD_DATA'), `${tail} behind the stream`);
		if (format !== 'raw') {
			// Some bits don't matter, but then the data has to be the same.
			const damaged = Uint8Array.from(theirs), header = format === 'zlib' ? 2 : 10;
			damaged[header + rnd(damaged.length - header)] ^= 1 << rnd(8);
			let out;
			const problem = error(() => (out = decompress(damaged, { format })));
			check(['BAD_DATA', 'TRUNCATED'].includes(problem) || (problem === 'none' && equal(out, data)), `a wrong bit (${problem})`);
		}
		const both = join(packed, theirs);
		if (format === 'gzip') {
			const out = decompress(both);
			check(out.length === 2 * n && equal(out.subarray(0, n), data) && equal(out.subarray(n), data), 'two members');
		} else check(error(() => decompress(both, { format })) === 'BAD_DATA', 'only gzip can have two members');

		const part = rnd(n + 1), [first, second] = [data.subarray(0, part), data.subarray(part)];
		check(crc32(second, crc32(first)) === crc32(data), 'crc32 in two parts');
		check(adler32(second, adler32(first)) === adler32(data), 'adler32 in two parts');
		if (format === 'gzip') check(new DataView(theirs.buffer, theirs.byteOffset + theirs.length - 8).getUint32(0, true) === crc32(data), 'crc32');
		if (format === 'zlib') check(new DataView(theirs.buffer, theirs.byteOffset + theirs.length - 4).getUint32(0) === adler32(data), 'adler32');
	}

	// Much more than the module keeps in memory, again and again
	where = 'large data';
	const large = new Uint8Array(150e6);
	for (let i = 0; i < large.length; i += 1 + rnd(5000)) large[i] = rnd(256);
	for (let i = 0; i < 4 && !failures; i++) {
		const format = FORMATS[i % 3], packed = compress(large, { level: 1, format });
		const out = decompress(packed, { format });
		check(out.length === large.length && crc32(out) === crc32(large), format);
	}
	// The most that a buffer can have is 2 GB - 1. These need more than half of that, and nothing says so at the beginning: only the
	// size of a gzip file's last member is known, and nothing at all for the other formats.
	if (!failures) {
		const zeros = new Uint8Array(1_050_000), member = compress(zeros), count = 1030;
		const part = zlib?.deflateRawSync(zeros, { finishFlush: zlib.constants.Z_SYNC_FLUSH }); // It has no last block.
		let sum = 0;
		for (let i = 0; i < count; i++) sum = crc32(zeros, sum);
		for (const [format, data] of [['gzip', join(...Array(count).fill(member))], ['raw', part && join(...Array(count).fill(part), [3, 0])]]) {
			if (!data) continue;
			const out = decompress(data, { format });
			check(out.length === count * zeros.length && crc32(out) === sum, `1.08 GB, ${format}`);
			if (format === 'raw') check(error(() => decompress(data, { format, maxSize: out.length - 1 })) === 'TOO_LARGE', '1.08 GB and maxSize');
		}
	}
	// The last bytes of a gzip file say how large the data is. If the end is missing, others are there, such as these: 4 GB.
	const cut = compress(new Uint8Array(5e6).map(() => rnd(256))).subarray(0, -1000).fill(0xee, -4);
	check(error(() => decompress(cut)) === 'TRUNCATED', 'the end of a large file is missing');

	// The compressor of each level gets memory that something else has used, and makes the same as with new memory.
	where = 'memory in use';
	const used = await load(), some = randomData(50000);
	used.compress(new Uint8Array(3e6).map(() => rnd(256)), { level: 0 });
	for (let level = minLevel; level <= maxLevel; level++)
		check(equal(used.compress(some, { level }), (await load()).compress(some, { level })), `level ${level}`);
	// Those of all levels fit into the memory that a module may keep, together with the decompressor and 300 KB of data. So such data
	// never starts another one.
	const { Instance } = WebAssembly;
	let started = 0;
	WebAssembly.Instance = class extends Instance {
		constructor(...a) {
			super(...a);
			started++;
		}
	};
	const kept = await load(), part = new Uint8Array(3e5).map((_, i) => rnd(i < 2e5 ? 256 : 4));
	for (let i = 0; i < 2; i++)
		for (let level = minLevel; level <= maxLevel; level++) check(equal(kept.decompress(kept.compress(part, { level })), part), `level ${level}`);
	WebAssembly.Instance = Instance;
	check(!started, `${started} new modules for 300 KB`);
	log(failures ? `${failures} checks failed.` : `All fine: ${rounds} rounds with seed ${seed}, levels ${minLevel} to ${maxLevel}.`);
	return !failures;
}
