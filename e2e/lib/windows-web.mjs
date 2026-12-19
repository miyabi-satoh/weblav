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

/** ページの中で式を評価し、結果を返す */
async function evaluate(page, expression) {
	const socket = new WebSocket(page.webSocketDebuggerUrl);
	try {
		return await new Promise((resolve, reject) => {
			// ページが確かめの窓などで止まると答えが返らないので、待ち続けない
			const timer = setTimeout(() => reject(new Error('ページが応えない')), 10_000);
			socket.onerror = () => reject(new Error('ページにつなげない'));
			socket.onopen = () =>
				socket.send(
					JSON.stringify({
						id: 1,
						method: 'Runtime.evaluate',
						// 利用者の操作として扱わせる (離れる前の確かめは、操作したページでしか出ない)
						params: { expression, userGesture: true, awaitPromise: true, returnByValue: true }
					})
				);
			socket.onmessage = ({ data }) => {
				clearTimeout(timer);
				const { result, error } = JSON.parse(data);
				if (error || result.exceptionDetails)
					reject(new Error(JSON.stringify(error ?? result.exceptionDetails)));
				else resolve(result.result.value);
			};
		});
	} finally {
		socket.close();
	}
}

// `name` は、文言か読み上げの名前。見えているものだけを相手にする
const FIND = `(selector, name) => [...document.querySelectorAll(selector)].find(
	(e) => e.checkVisibility() && [e.ariaLabel, e.textContent.trim()].includes(name))`;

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

/** 要素を押す。メニューは pointerdown で開くので、マウスで押したときと同じ順に送る */
export async function press(selector, name) {
	const page = await waitElement(selector, name);
	await evaluate(
		page,
		`{ const e = (${FIND})(${JSON.stringify(selector)}, ${JSON.stringify(name)});
		for (const type of ['pointerdown', 'pointerup'])
			e.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, pointerType: 'mouse' }));
		e.click(); }`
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
