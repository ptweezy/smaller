// Runs one of the scripts beside this one, here (with Node.js, Deno or Bun) or in a browser:
//	node wasm/test/run.mjs here|chrome|firefox|safari SCRIPT FOLDER [ARGUMENT...]
// SCRIPT is test.mjs or bench.mjs: they say what their arguments are. FOLDER has the unpacked package. The first line of the
// output says which browser or program it is. A browser is started and controlled by its WebDriver (chromedriver, geckodriver or
// safaridriver), which has to be on the PATH.
import { spawn } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { basename, extname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const PORT = 4445; // of the WebDriver
const TIME = 15 * 60e3;
const BROWSERS = {
	chrome: { driver: ['chromedriver', `--port=${PORT}`], options: { 'goog:chromeOptions': { args: ['--headless=new'] } } },
	firefox: { driver: ['geckodriver', '--port', `${PORT}`], options: { 'moz:firefoxOptions': { args: ['-headless'] } } },
	safari: { driver: ['safaridriver', '--port', `${PORT}`], options: {} },
};
const TYPES = { '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm' };

const [where, script, folder, ...args] = process.argv.slice(2);
if (!folder || (where !== 'here' && !Object.hasOwn(BROWSERS, where))) {
	console.error('usage: node run.mjs here|chrome|firefox|safari SCRIPT FOLDER [ARGUMENT...]');
	process.exit(2);
}
const here = fileURLToPath(new URL('.', import.meta.url));
let ok = false;

// Every script has a function main, which gets: load from zmash.js, the arguments, log, and for arguments that are files: url,
// which makes an address out of one, and read. It returns whether all is well.
async function runHere() {
	const { Deno, Bun } = globalThis;
	console.log(Deno ? `Deno ${Deno.version.deno}` : Bun ? `Bun ${Bun.version}` : `Node.js ${process.versions.node}`);
	const { load } = await import(pathToFileURL(resolve(folder, 'zmash.js')));
	const { main } = await import(pathToFileURL(join(here, script)));
	return main({ load, args, log: console.log, url: (file) => pathToFileURL(resolve(file)).href, read: async (file) => new Uint8Array(await readFile(file)) });
}

async function runInBrowser() {
	const page = `<!doctype html><title>${script}</title><script type="module">
		const url = (file) => '/file/' + encodeURIComponent(file);
		const read = async (file) => new Uint8Array(await (await fetch(url(file))).arrayBuffer());
		let said = Promise.resolve();
		const say = (what, text) => (said = said.then(() => fetch('/' + what, { method: 'POST', body: text })));
		try {
			const { load } = await import('/package/zmash.js');
			const { main } = await import('/test/${script}');
			const ok = await main({ load, args: ${JSON.stringify(args)}, log: (line) => say('log', line), url, read });
			say('end', ok ? 'ok' : 'failed');
		} catch (e) {
			say('log', e + '\\n' + e.stack);
			say('end', 'failed');
		}
	</script>`;
	let end;
	const ended = new Promise((resolve) => (end = resolve));
	const server = createServer(async (request, response) => {
		const [kind, name = ''] = request.url.slice(1).split('/').map(decodeURIComponent);
		if (request.method === 'POST') {
			let text = '';
			for await (const piece of request) text += piece;
			if (kind === 'log') console.log(text);
			if (kind === 'end') end(text === 'ok');
			return response.end();
		}
		const path = { package: join(folder, basename(name)), test: join(here, basename(name)), file: args.find((a) => a === name) }[kind];
		const content = kind === '' ? page : await readFile(path ?? '').catch(() => undefined);
		if (content === undefined) response.statusCode = 404;
		response.setHeader('content-type', kind === '' ? 'text/html' : (TYPES[extname(name)] ?? 'application/octet-stream'));
		response.end(content);
	});
	await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));

	const { driver, options } = BROWSERS[where];
	const child = spawn(driver[0], driver.slice(1), { stdio: 'ignore' });
	let session;
	async function webdriver(method, path, body) {
		const headers = body && { 'content-type': 'application/json' };
		const response = await fetch(`http://127.0.0.1:${PORT}${path}`, { method, headers, body: body && JSON.stringify(body) });
		const { value } = await response.json();
		if (!response.ok) throw new Error(`${driver[0]}: ${value.error}: ${value.message}`);
		return value;
	}
	try {
		await new Promise((resolve, reject) => child.on('error', reject).on('spawn', resolve));
		for (let tries = 0; !(await webdriver('GET', '/status').catch(() => ({}))).ready; tries++) {
			if (tries === 60) throw new Error(`${driver[0]} doesn't get ready`);
			await new Promise((resolve) => setTimeout(resolve, 500));
		}
		session = await webdriver('POST', '/session', { capabilities: { alwaysMatch: options } });
		const { browserName, browserVersion } = session.capabilities;
		console.log(`${browserName[0].toUpperCase()}${browserName.slice(1)} ${browserVersion}`);
		await webdriver('POST', `/session/${session.sessionId}/url`, { url: `http://127.0.0.1:${server.address().port}/` });
		const late = new Promise((_, reject) => setTimeout(() => reject(new Error(`the page isn't done after ${TIME / 60e3} minutes`)), TIME));
		return await Promise.race([ended, late]);
	} finally {
		if (session) await webdriver('DELETE', `/session/${session.sessionId}`).catch(() => {});
		child.kill();
	}
}

try {
	ok = await (where === 'here' ? runHere() : runInBrowser());
} catch (e) {
	console.error(e);
}
process.exit(ok ? 0 : 1);
