// JXA の台本を、立ち上げたままの osascript で流す。呼ぶたびに osascript を起動すると、起動と AppKit などの読み込みだけで
// 0.5 秒前後かかり、状態を読み直す待ちのように何度も呼ぶ所で積み重なるため (Windows の powershell.mjs と同じ形)。
//
// 台本は標準入力へ1行ずつ流し、結果を標準出力の1行で受け取る。台本は関数の本体として動くので、`const` で定めたものは次の
// 呼び出しに残らない。返事を待つ間にほかの呼び出しが来たら、もう1つ立ち上げて並べて流す (塞がった台本が、ほかを待たせないように)。
// 標準入力が閉じると終わるので、台本を流していなければ、テストのプロセスが強制終了されても残らない。
import { spawn } from 'node:child_process';

// ObjC.import は、読み込んだものでも呼ぶたびに 0.2 秒かかるので、2回目からは飛ばす。
// 前面のアプリは、始めに一度読んでおき、変わった通知を受けられるようにする (読み方は macos-jxa.mjs の FRONT_APP)
const HOST_SCRIPT = `
const done = new Set();
const once = (name) => (...args) => {
	const key = name + JSON.stringify(args);
	if (done.has(key)) return;
	ObjC[name](...args);
	done.add(key);
};
const bridge = { import: once('import'), bindFunction: once('bindFunction') };
for (const name of ['unwrap', 'deepUnwrap', 'wrap', 'castRefToObject', 'castObjectToRef', 'registerSubclass', 'block', 'super', 'interactWithUser'])
	if (typeof ObjC[name] === 'function') bridge[name] = (...args) => ObjC[name](...args);
bridge.import('AppKit');
bridge.import('ApplicationServices');
const input = $.NSFileHandle.fileHandleWithStandardInput;
const output = $.NSFileHandle.fileHandleWithStandardOutput;
const ascii = (s) => s.replace(/[^\\x20-\\x7e]/g, (c) => '\\\\u' + c.charCodeAt(0).toString(16).padStart(4, '0'));
let buffered = '';
$.NSWorkspace.sharedWorkspace.frontmostApplication;
for (;;) {
	const data = input.availableData;
	if (Number(data.length) === 0) break;
	buffered += $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding).js;
	for (let end = buffered.indexOf('\\n'); end >= 0; end = buffered.indexOf('\\n')) {
		const line = buffered.slice(0, end);
		buffered = buffered.slice(end + 1);
		let reply;
		try {
			const { body, args } = JSON.parse(line);
			const value = new Function('args', 'ObjC', body)(args, bridge);
			reply = JSON.stringify({ value: value === undefined ? null : value });
		} catch (error) {
			reply = JSON.stringify({ error: String(error) });
		}
		output.writeData($(ascii(reply) + '\\n').dataUsingEncoding($.NSUTF8StringEncoding));
	}
}
`;

const ascii = (text) =>
	text.replace(/[^\x20-\x7e]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);

function startHost(command, args, idle) {
	const child = spawn(command, args, {
		stdio: ['pipe', 'pipe', 'pipe'],
		// Ctrl+C はテストのプロセスにだけ届ける。同じグループだと先に止まり、シナリオの後片付けが使えない
		detached: true
	});
	const host = { child, pending: null, dead: false };
	let out = '';
	let err = '';
	child.stdout.setEncoding('utf8').on('data', (chunk) => {
		out += chunk;
		const end = out.indexOf('\n');
		if (end < 0) return;
		const line = out.slice(0, end);
		out = out.slice(end + 1);
		const { pending } = host;
		host.pending = null;
		release(host, idle);
		const reply = JSON.parse(line);
		if ('error' in reply) pending?.reject(new Error(`JXA の台本が失敗しました: ${reply.error}`));
		else pending?.resolve(reply.value);
	});
	child.stderr.setEncoding('utf8').on('data', (chunk) => {
		err = (err + chunk).slice(-4000);
	});
	const fail = (error) => {
		host.dead = true;
		const index = idle.indexOf(host);
		if (index >= 0) idle.splice(index, 1);
		host.pending?.reject(error);
		host.pending = null;
	};
	child.once('error', fail);
	child.once('close', (code, signal) =>
		fail(new Error(`${command} が終わりました (code=${code}, signal=${signal}): ${err.trim()}`))
	);
	// 終わった後に書き込んで落ちないようにする。終わったことは close で返す
	child.stdin.on('error', () => {});
	return host;
}

const streams = ({ child }) => [child, child.stdin, child.stdout, child.stderr];

/** 返事を待っていない間は、テストのプロセスが終わるのを妨げない */
function release(host, idle) {
	if (host.dead) return;
	for (const stream of streams(host)) stream.unref();
	idle.push(host);
}

/**
 * 台本を流す関数を作る。`command` は、1行の `{ body, args }` を読み、1行の `{ value }` か `{ error }` を返すプロセス。
 * 流す関数は、`body` を関数の本体として流し、返した値 (JSON にできるもの) を返す。`timeout` を過ぎたら止めて `onTimeout()` を投げる
 */
export function jxaRunner(command, commandArgs) {
	/** 返事を待っていないプロセス */
	const idle = [];
	return function run(body, args, { timeout, onTimeout }) {
		const host = idle.pop() ?? startHost(command, commandArgs, idle);
		for (const stream of streams(host)) stream.ref();
		let timer;
		return new Promise((resolve, reject) => {
			host.pending = { resolve, reject };
			timer = setTimeout(() => {
				host.pending = null;
				host.dead = true;
				host.child.kill('SIGKILL');
				reject(onTimeout());
			}, timeout);
			host.child.stdin.write(`${ascii(JSON.stringify({ body, args }))}\n`);
		}).finally(() => clearTimeout(timer));
	};
}

export const runJxa = jxaRunner('osascript', ['-l', 'JavaScript', '-e', HOST_SCRIPT]);
