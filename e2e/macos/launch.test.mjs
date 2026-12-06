import test from 'node:test';
import assert from 'node:assert/strict';
import {
	launch,
	menuBarIconCount,
	openApp,
	quit,
	readLog,
	sleep,
	waitFor,
	weblavPids
} from '../lib/macos.mjs';

// 動いている間にもう一度起動したとき (src/single_instance.rs・src/main.rs)。`open -n` で別のプロセスとして起動した2つ目は、
// 何も開かずにすぐ終わる。ブラウザーではサインインさせないため (docs/access.md「このコンピューターのユーザー (macOS)」)。
// ふだんの開き直しは、macOS が動いているほうに Reopen で知らせ、ウィンドウを開く (window.test.mjs の「開く・終わる経路」)

const ALREADY_RUNNING = 'another instance is already running';
const OPENED = 'opened the running instance in the browser';
const count = (text, needle) => text.split(needle).length - 1;

test.describe('macOS: 多重起動', () => {
	let running;

	test.after(async () => {
		await quit(running);
	});

	test('動いている間にもう一度起動すると、2つ目はブラウザーを開かずにすぐ終わり、プロセスもメニューバーのアイコンも増えない', async () => {
		running = await launch();
		const pidsBefore = await weblavPids();
		const logBefore = await readLog();
		const noticedBefore = count(logBefore, ALREADY_RUNNING);
		const openedBefore = count(logBefore, OPENED);

		await openApp();
		await waitFor(
			async () => count(await readLog(), ALREADY_RUNNING),
			(n) => n > noticedBefore,
			{ label: '2つ目が、動いているほうがあると気づく' }
		);
		// 常用の WebLAV が同じ間に起動・終了しても左右されないよう、新しく増えたプロセスだけを見る
		await waitFor(
			async () => (await weblavPids()).filter((pid) => !pidsBefore.includes(pid)),
			(added) => added.length === 0,
			{ label: '2つ目が終わる' }
		);
		assert.ok((await weblavPids()).includes(running.pid), '動いているほうは止まらない');
		assert.equal(count(await readLog(), OPENED), openedBefore, 'ブラウザーは開かない');
		// 終わったあとにアイコンが残らないことも見る
		await sleep(1000);
		assert.equal(await menuBarIconCount(running.pid), 1);
	});
});
