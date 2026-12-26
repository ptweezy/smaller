// wasi.mjs PROGRAM [ARG...] - runs a WebAssembly program for WASI in Node, also one with threads
//
// A program with threads imports its memory. When it wants a new thread, it calls thread-spawn, and expects that somebody loads the
// program a second time, with the same memory, and calls wasi_thread_start there.
import fs from 'node:fs';
import { WASI } from 'node:wasi';
import { Worker, isMainThread, workerData } from 'node:worker_threads';

const shared = workerData ?? {
	args: process.argv.slice(2),
	module: await WebAssembly.compile(fs.readFileSync(process.argv[2])),
	memory: new WebAssembly.Memory({ initial: 256, maximum: 16384, shared: true }), // rustc allows it at most 1 GiB.
	threads: new Int32Array(new SharedArrayBuffer(4)),
};

function spawn(argument) {
	const id = Atomics.add(shared.threads, 0, 1) + 1;
	new Worker(new URL(import.meta.url), { workerData: { ...shared, id, argument } });
	return id;
}

const wasi = new WASI({ version: 'preview1', args: shared.args, env: process.env, preopens: { '.': '.' } });
const instance = await WebAssembly.instantiate(shared.module, {
	...wasi.getImportObject(),
	env: { memory: shared.memory },
	wasi: { 'thread-spawn': spawn },
});
if (isMainThread) {
	process.exit(wasi.start(instance)); // Without this, Node would wait for threads that go on for ever.
} else {
	try {
		wasi.finalizeBindings(instance);
		instance.exports.wasi_thread_start(shared.id, shared.argument);
	} catch (error) {
		// The first thread probably waits for this one, so nothing else would end the program.
		fs.writeSync(2, `${error?.stack ?? String(error)}\n`);
		process.kill(process.pid, 'SIGKILL');
	}
}
