// WebLAV のウィンドウ (WebView2) の中のページを、開発者ツールのプロトコル (CDP) で読んで操作する。ポートは、VM の中だけで
// WebView2 のポリシーに書いて開ける (msix-vm/prepare.ps1)。アプリは、配る形のまま動かす
import { waitFor } from './common.mjs';

/** msix-vm/prepare.ps1 のポリシーと揃える */
const DEBUG_PORT = 18390;

/** 開いているページ (`{ title, url, webSocketDebuggerUrl }`)。まだ無ければ空 */
async function pages() {
	const targets = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json`)
		.then((response) => response.json())
		.catch(() => []);
	return targets.filter((target) => target.type === 'page');
}

/**
 * プロトコルの命令を順に送り、最後の答えを返す。`mayClose` なら、最後の命令を送った後に接続が切れたときも成功にする。
 * 「終了」や「再起動」を押すと、答えが届く前にページが無くなることがあるため。
 */
async function send(page, commands, { mayClose = false } = {}) {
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
			socket.onerror = socket.onclose = () => {
				if (!mayClose || next < commands.length) return fail('ページとの接続が切れた');
				clearTimeout(timer);
				resolve();
			};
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
		['Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }]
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

/**
 * 要素の真ん中を、マウスで押す。メニューが閉じる途中などで、その位置を押しても届かない間は待つ。
 */
export async function press(selector, name) {
	const page = await waitElement(selector, name);
	const { x, y } = await waitFor(
		() =>
			evaluate(
				page,
				`{ const e = (${FIND})(${JSON.stringify(selector)}, ${JSON.stringify(name)});
				e.scrollIntoView({ block: 'center' });
				const box = e.getBoundingClientRect();
				const x = box.x + box.width / 2;
				const y = box.y + box.height / 2;
				e.contains(document.elementFromPoint(x, y)) ? { x, y } : null; }`
			).catch(() => null),
		Boolean,
		{ label: `${selector}「${name}」を押せる` }
	);
	const at = { x, y, button: 'left', clickCount: 1 };
	await send(
		page,
		[
			['Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }],
			['Input.dispatchMouseEvent', { type: 'mousePressed', ...at }],
			['Input.dispatchMouseEvent', { type: 'mouseReleased', ...at }]
		],
		{ mayClose: true }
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

/** 名前が `name` の要素のあるページの、CSS の1ピクセル当たりの画素の数 (拡大すると増える)。ページが移る途中で読めなければ null */
export async function pixelRatio(selector, name) {
	const page = await waitElement(selector, name);
	return evaluate(page, 'devicePixelRatio').catch(() => null);
}

export async function reload() {
	for (const page of await pages()) await evaluate(page, 'location.reload()');
}
