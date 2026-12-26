// wasm.mjs PROGRAM - runs a WebAssembly program that only needs a way to print something and to stop
import fs from 'node:fs';
const { instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[2]), {
	env: {
		machine_print(text) {
			const bytes = new Uint8Array(instance.exports.memory.buffer, Number(text));
			process.stdout.write(Buffer.from(bytes.subarray(0, bytes.indexOf(0))));
		},
		machine_stop: process.exit,
	},
});
instance.exports.bare_main();
