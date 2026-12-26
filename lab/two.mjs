// two.mjs OLD NEW FILE... - levels 1 to 3 of two versions of the module in the same process, in turns: less time than OLD in percent
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
const [a, b, ...files] = process.argv.slice(2);
const libraries = [];
for (const folder of [a, b]) {
	const { load } = await import(pathToFileURL(resolve(folder, 'zmash.js')));
	libraries.push(await load(readFileSync(resolve(folder, 'zmash.wasm'))));
}
for (const level of [1, 2, 3]) {
	const changes = [];
	let same = 0;
	for (const file of files) {
		const data = new Uint8Array(readFileSync(file)).subarray(0, 1 << 20), best = [Infinity, Infinity], packed = [];
		for (let round = 0; round < 60; round++) {
			for (const i of round % 2 ? [1, 0] : [0, 1]) {
				const start = performance.now();
				packed[i] = libraries[i].compress(data, { level });
				const time = performance.now() - start;
				if (round > 9) best[i] = Math.min(best[i], time);
			}
		}
		same += Buffer.compare(packed[0], packed[1]) === 0;
		const back = libraries[1].decompress(packed[1]);
		if (Buffer.compare(back, data) !== 0) throw new Error(`${file}, level ${level}: wrong result`);
		changes.push((best[1] / best[0] - 1) * 100);
	}
	const mean = changes.reduce((x, y) => x + y, 0) / changes.length;
	console.log(`level ${level}: ${mean.toFixed(1)}% time; ${same} of ${files.length} outputs are the same;`, changes.map((x) => x.toFixed(1)).join(' '));
}
