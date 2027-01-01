// ウィンドウのリンクと既定のブラウザーとの連携を確認する。
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { callWithLimit } from '../lib/macos-call.mjs';
import {
	click,
	describeMenus,
	pressMenu,
	hasElement,
	panelShown,
	press,
	pressKey,
	waitElement
} from '../lib/macos-web.mjs';
import { logCount, logLines, platform, sleep, waitFor } from '../lib/macos.mjs';
import { addHtmlPages, serveOutsidePage } from '../lib/common.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

const jxaEscape = () =>
	callWithLimit('osascript', ['-e', 'tell application "System Events" to key code 53']);

const { scenario } = defineScenarios(platform);

scenario(
	'ビューアーの「新しいタブで開く」は、アプリの2つ目のウィンドウで開き、閉じられる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
		await press(running.pid, { role: 'AXLink', name: '新しいタブで開く' });
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await waitElement(running.pid, {
			role: 'AXStaticText',
			name: 'hello from weblav e2e',
			contains: true
		});
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
	}
);

scenario(
	'⌘クリックと中ボタンのクリックは、今のページを残して2つ目のウィンドウで開く',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		for (const options of [{ command: true }, { button: 'middle' }]) {
			await click(running.pid, { role: 'AXLink', name: 'note.txt', contains: true }, options);
			await waitFor(windowCount, (n) => n === 2, {
				label: `2つ目のウィンドウが出る ${JSON.stringify(options)}`
			});
			await closeFront();
			await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
			assert.ok(
				await hasElement(running.pid, { role: 'AXHeading', name: shareName }),
				'元のウィンドウは共有のページのまま'
			);
		}
	}
);

scenario(
	'右クリックの「リンクを新規ウインドウで開く」は、アプリの2つ目のウィンドウで開く',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		await click(
			running.pid,
			{ role: 'AXLink', name: 'note.txt', contains: true },
			{ button: 'right' }
		);
		await pressMenu(running.pid, 'リンクを新規ウインドウで開く');
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
	}
);

scenario('右クリックのメニューに、動かない「ダウンロード」の項目が無い', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await withShareWindow(ctx, { photo: true });

	await click(
		running.pid,
		{ role: 'AXLink', name: 'photo.png', contains: true },
		{ button: 'right' }
	);
	const items = await waitFor(
		() => describeMenus(running.pid),
		(lines) => lines.some((line) => line.includes('リンクをコピー')),
		{
			label: '右クリックのメニューが出る'
		}
	);
	await jxaEscape();
	assert.ok(!items.some((line) => line.includes('ダウンロード')), `メニュー: ${items.join(' / ')}`);
});

scenario(
	'埋め込みの動画 (YouTube) は、ウィンドウの中で読み込んで再生し、既定のブラウザーを開かない',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		await withShareWindow(ctx);

		const opened = () => logLines('opening in the default browser');
		const before = (await opened()).length;
		await running.api.json('POST', '/contents', {
			json: { type: 'link', title: 'e2e-video', url: 'https://www.youtube.com/watch?v=jNQXAC9IVRw' }
		});
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: 'e2e-video' });
		await press(
			running.pid,
			{ role: 'AXButton', name: '動画を再生' },
			{ label: '埋め込みのプレイヤーが出る', timeout: 30_000 }
		);
		// ブラウザーを開く処理が遅れて起きないことを一定時間見る。
		await sleep(8000);
		assert.deepEqual((await opened()).slice(before), [], '既定のブラウザーに渡したものが無い');
		await press(running.pid, { role: 'AXButton', name: '閉じる' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
	}
);

scenario(
	'ウィンドウの中の外へのリンクは、既定のブラウザーで開き、ウィンドウは移らない',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount } = windowActions(running, shareName);
		const { port, requests } = await serveOutsidePage(ctx);
		const url = `http://127.0.0.1:${port}/weblav-e2e-outside`;
		const opened = () => logCount('opening in the default browser', url);
		const before = await opened();
		await running.api.json('POST', '/contents', {
			json: { type: 'link', title: 'e2e-outside', url }
		});
		const windows = await windowCount();
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: 'e2e-outside', contains: true });
		await waitFor(
			() => requests,
			(list) => list.includes('/weblav-e2e-outside'),
			{ label: '既定のブラウザーが開く', timeout: 30_000 }
		);
		assert.equal(await opened(), before + 1, '既定のブラウザーに渡したと記録する');
		assert.equal(await windowCount(), windows, 'アプリのウィンドウは増えない');
		await waitElement(
			running.pid,
			{ role: 'AXHeading', name: 'ホーム' },
			{
				label: 'ウィンドウはホームのまま'
			}
		);
	}
);

scenario(
	'HTML ページは、アプリの2つ目のウィンドウで開き、スクリプトが動き、中のリンクで移れる',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { folder, shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront } = windowActions(running, shareName);
		await addHtmlPages(running.api, folder, 'e2e-pages');
		await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
		await press(running.pid, { role: 'AXLink', name: 'e2e-pages', contains: true });
		await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'e2e スクリプトが動いた' });
		await press(running.pid, { role: 'AXLink', name: 'e2e 次へ' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'e2e 次のページ' });
		await waitFor(windowCount, (n) => n === 2, { label: '同じウィンドウの中で移る' });
		await closeFront();
		await waitFor(windowCount, (n) => n === 1, { label: '2つ目のウィンドウが閉じる' });
		await waitElement(running.pid, { role: 'AXHeading', name: 'ホーム' });
	}
);

scenario('HTML ページの alert・confirm・prompt はシートで出て、答えがページに返る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { folder } = await withShareWindow(ctx);
	await addHtmlPages(running.api, folder, 'e2e-pages');
	await fs.writeFile(
		path.join(folder, 'index.html'),
		`<!doctype html><meta charset="utf-8"><title>e2e クイズ</title><h1>e2e 窓</h1>
<button onclick="alert('e2e 正解'); show('知らせた')">e2e alert</button>
<button onclick="show(confirm('e2e 続けますか'))">e2e confirm</button>
<button onclick="show(prompt('e2e 名前', 'e2e 初めの名前'))">e2e prompt</button>
<script>const show = (text) => (document.querySelector('h1').textContent = 'e2e 答え ' + text);</script>`
	);
	await press(running.pid, { role: 'AXLink', name: 'WebLAV' });
	await press(running.pid, { role: 'AXLink', name: 'e2e-pages', contains: true });
	const sheetShown = () => panelShown(running.pid);
	for (const { button, message, key, answer } of [
		{ button: 'e2e alert', message: 'e2e 正解', key: 'return', answer: '知らせた' },
		{ button: 'e2e confirm', message: 'e2e 続けますか', key: 'return', answer: 'true' },
		{ button: 'e2e confirm', message: 'e2e 続けますか', key: 'escape', answer: 'false' },
		{ button: 'e2e prompt', message: 'e2e 名前', key: 'return', answer: 'e2e 初めの名前' },
		{ button: 'e2e prompt', message: 'e2e 名前', key: 'escape', answer: 'null' }
	]) {
		await press(running.pid, { role: 'AXButton', name: button });
		await waitFor(sheetShown, Boolean, { label: `${button} の窓が出る` });
		await waitElement(running.pid, { role: 'AXStaticText', name: message, contains: true });
		await waitElement(running.pid, {
			role: 'AXStaticText',
			name: 'e2e クイズ',
			contains: true
		});
		await pressKey(running.pid, key);
		await waitFor(sheetShown, (shown) => !shown, { label: `${button} の窓が閉じる` });
		await waitElement(running.pid, { role: 'AXHeading', name: `e2e 答え ${answer}` });
	}
});
