// Compares the speed of zmash.js with the CompressionStream of the browser or Node.js, and with other libraries in JavaScript:
//	node wasm/test/run.mjs here bench.mjs FOLDER FILE... [pako/dist/pako.mjs] [fflate/esm/browser.js]
// The table has the size of the output in percent, and MB of data per second for compression and decompression. Each number is the
// median of several runs, and all libraries take turns.

const RUNS = 9;
const through = async (stream, data) => new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(stream)).arrayBuffer());

export async function main({ load, args, log, url, read }) {
	const zmash = await load();
	const others = args.filter((a) => /\.m?js$/.test(a)), files = args.filter((a) => !others.includes(a));
	const libraries = [];
	for (let level = zmash.minLevel + 1; level <= zmash.maxLevel; level++)
		libraries.push({ name: `zmash ${level}`, pack: (data) => zmash.compress(data, { level }), unpack: (data) => zmash.decompress(data) });
	libraries.push({
		name: 'CompressionStream',
		pack: (data) => through(new CompressionStream('gzip'), data),
		unpack: (data) => through(new DecompressionStream('gzip'), data),
	});
	for (const other of others) {
		const library = await import(url(other)), { gzip, ungzip, gzipSync, gunzipSync } = { ...library.default, ...library };
		for (const level of [1, 6, 9])
			libraries.push(ungzip
				? { name: `pako ${level}`, pack: (data) => gzip(data, { level }), unpack: ungzip }
				: { name: `fflate ${level}`, pack: (data) => gzipSync(data, { level }), unpack: gunzipSync });
	}

	// MB per second. Small files are done many times in a row.
	async function speed(f, input, size) {
		const times = Math.ceil(1e6 / size), start = performance.now();
		for (let i = 0; i < times; i++) await f(input);
		return (size * times) / 1e3 / (performance.now() - start);
	}
	const median = (values) => values.sort((a, b) => a - b)[values.length >> 1];

	for (const file of files) {
		const data = await read(file), rows = libraries.map((library) => ({ ...library, packSpeeds: [], unpackSpeeds: [] }));
		for (const row of rows) row.packed = await row.pack(data);
		for (let run = 0; run <= RUNS; run++) {
			for (const row of rows) {
				const packSpeed = await speed(row.pack, data, data.length), unpackSpeed = await speed(row.unpack, row.packed, data.length);
				if (run > 0) row.packSpeeds.push(packSpeed), row.unpackSpeeds.push(unpackSpeed); // The first one lets the engine warm up.
			}
		}
		log(`\n| ${file.split('/').pop()}, ${data.length} bytes | % | compression, MB/s | decompression, MB/s |\n|---|---|---|---|`);
		for (const { name, packed, packSpeeds, unpackSpeeds } of rows)
			log(`| ${name} | ${((packed.length / data.length) * 100).toFixed(2)} | ${median(packSpeeds).toFixed(1)} | ${median(unpackSpeeds).toFixed(1)} |`);
	}
	return true;
}
