// WebLAV のウィンドウ (WebView2) の中のページを、開発者ツールのプロトコル (CDP) で読んで操作する。ポートは、VM の中だけで
// WebView2 のポリシーに書いて開ける (msix-vm/prepare.ps1)。アプリは、配る形のまま動かす
import { waitFor } from './common.mjs';

/** msix-vm/prepare.ps1 のポリシーと揃える */
const DEBUG_PORT = 18390;

/** 開いているページ (`{ title, url, webSocketDebuggerUrl }`)。まだ無ければ空 */
export async function pages() {
	const targets = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json`)
		.then((response) => response.json())
		.catch(() => []);
	return targets.filter((target) => target.type === 'page');
}

/** プロトコルの命令を順に送り、最後の答えを返す */
async function send(page, ...commands) {
	const socket = new WebSocket(page.webSocketDebuggerUrl);
	try {
		return await new Promise((resolve, reject) => {
			// ページが確かめの窓などで止まると答えが返らないので、待ち続けない
			const timer = setTimeout(() => reject(new Error('ページが応えない')), 10_000);
			const fail = (message) => {
				clearTimeout(timer);
				reject(new Error(message));
			};
			let next = 0;
			const sendNext = () => {
				const [method, params] = commands[next];
				next += 1;
				socket.send(JSON.stringify({ id: next, method, params }));
			};
			socket.onerror = () => fail('ページにつなげない');
			socket.onopen = sendNext;
			socket.onmessage = ({ data }) => {
				const { id, result, error } = JSON.parse(data);
				if (id !== next) return;
				if (error || result.exceptionDetails) {
					fail(JSON.stringify(error ?? result.exceptionDetails));
				} else if (next < commands.length) {
					sendNext();
				} else {
					clearTimeout(timer);
					resolve(result);
				}
			};
		});
	} finally {
		socket.close();
	}
}

/** ページの中で式を評価し、結果を返す */
async function evaluate(page, expression) {
	const { result } = await send(page, [
		'Runtime.evaluate',
		{ expression, awaitPromise: true, returnByValue: true }
	]);
	return result.value;
}

// `name` は、読み上げの名前か、文言の初め (リンクには、題の後に行き先なども入る)。見えているものだけを相手にする
const FIND = `(selector, name) => [...document.querySelectorAll(selector)].find(
	(e) => e.checkVisibility() && (e.ariaLabel === name || e.textContent.trim().startsWith(name)))`;

/** `selector` のうち名前が `name` の要素が、どれかのページに出るまで待ち、そのページを返す */
export function waitElement(selector, name) {
	const expression = `Boolean((${FIND})(${JSON.stringify(selector)}, ${JSON.stringify(name)}))`;
	return waitFor(
		async () => {
			for (const page of await pages())
				if (await evaluate(page, expression).catch(() => false)) return page;
			return null;
		},
		Boolean,
		{ label: `${selector}「${name}」が出る`, timeout: 30_000 }
	);
}

/** `selector` のうち名前が `name` の要素が、どのページからも消えるまで待つ */
export function waitGone(selector, name) {
	const expression = `Boolean((${FIND})(${JSON.stringify(selector)}, ${JSON.stringify(name)}))`;
	return waitFor(
		async () => Promise.all((await pages()).map((page) => evaluate(page, expression))),
		(shown) => shown.length > 0 && !shown.includes(true),
		{ label: `${selector}「${name}」が消える` }
	);
}

/** 要素の真ん中を、マウスで押す */
export async function press(selector, name) {
	const page = await waitElement(selector, name);
	const { x, y } = await evaluate(
		page,
		`{ const e = (${FIND})(${JSON.stringify(selector)}, ${JSON.stringify(name)});
		e.scrollIntoView({ block: 'center' });
		const { x, y, width, height } = e.getBoundingClientRect();
		({ x: x + width / 2, y: y + height / 2 }); }`
	);
	const at = { x, y, button: 'left', clickCount: 1 };
	await send(
		page,
		['Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }],
		['Input.dispatchMouseEvent', { type: 'mousePressed', ...at }],
		['Input.dispatchMouseEvent', { type: 'mouseReleased', ...at }]
	);
}

/** ラベルが `label` の入力欄に、値を入れる */
export async function fill(label, text) {
	const page = await waitElement('label', label);
	await evaluate(
		page,
		`{ const input = (${FIND})('label', ${JSON.stringify(label)}).control;
		input.focus();
		document.execCommand('insertText', false, ${JSON.stringify(text)}); }`
	);
}

export async function reload() {
	for (const page of await pages()) await evaluate(page, 'location.reload()');
}
