// ウィンドウのリンクと既定のブラウザーとの連携を確認する。
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import http from 'node:http';
import { promisify } from 'node:util';
import {
	click,
	closeBackWindow,
	describeMenus,
	pressMenu,
	hasElement,
	press,
	pressKey,
	sheetImageCount,
	waitElement
} from '../lib/macos-web.mjs';
import { platform, readLog, sleep, waitFor, weblavPids } from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

const execFileAsync = promisify(execFile);
const jxaEscape = () =>
	execFileAsync('osascript', ['-e', 'tell application "System Events" to key code 53']);

const logCount = async (...texts) =>
	(await readLog()).split('\n').filter((line) => texts.every((text) => line.includes(text))).length;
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

scenario('ファイルだけを開いたウィンドウを閉じるときは OS の窓で聞き、取り消せる', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true, onClose: 'ask' });
	const { shareName } = await withShareWindow(ctx);
	const { windowCount, closeFront } = windowActions(running, shareName);
	const keep = { role: 'AXButton', name: '実行を続ける' };
	const text = { role: 'AXStaticText', name: 'hello from weblav e2e', contains: true };
	const viewerLink = { role: 'AXLink', name: '新しいタブで開く' };
	await press(running.pid, { role: 'AXLink', name: 'note.txt', contains: true });
	await press(running.pid, { role: 'AXLink', name: '新しいタブで開く' });
	await waitFor(windowCount, (n) => n === 2, { label: '2つ目のウィンドウが出る' });
	// ファイルのウィンドウが前に出るまで待つ。ビューアーにも同じ本文が出ているので、ビューアーのリンクが無いことも見る
	await waitFor(
		async () =>
			(await hasElement(running.pid, text)) && !(await hasElement(running.pid, viewerLink)),
		Boolean,
		{ label: 'ファイルのウィンドウが前に出る' }
	);
	await closeBackWindow(running.pid);
	await waitFor(windowCount, (n) => n === 1, { label: '元のウィンドウが閉じる' });

	await closeFront();
	await waitElement(running.pid, keep);
	assert.notEqual(await sheetImageCount(running.pid), null, 'ページの中でなく、シートで出る');
	await pressKey(running.pid, 'escape');
	await waitFor(
		() => hasElement(running.pid, keep),
		(shown) => !shown,
		{ label: 'Esc でシートが閉じる' }
	);
	assert.equal(await windowCount(), 1, 'Esc ではウィンドウを閉じない');

	await closeFront();
	await press(running.pid, { role: 'AXButton', name: 'キャンセル' });
	await waitFor(
		() => hasElement(running.pid, keep),
		(shown) => !shown,
		{ label: 'キャンセルでシートが閉じる' }
	);
	assert.equal(await windowCount(), 1, 'キャンセルではウィンドウを閉じない');

	await closeFront();
	await press(running.pid, keep);
	await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });
	assert.ok((await weblavPids()).includes(running.pid), '実行を続ける');
});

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

		const opened = async () =>
			(await readLog())
				.split('\n')
				.filter((line) => line.includes('opening in the default browser'));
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
		// 既定のブラウザーが開く先。開いたタブは自分で閉じる (外から開いたタブは、履歴が1つなのでスクリプトで閉じられる)
		const requests = [];
		const server = http.createServer((req, res) => {
			requests.push(req.url);
			res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
			res.end('<!doctype html><title>weblav e2e</title><script>window.close()</script>');
		});
		await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
		ctx.defer(async () => {
			server.closeAllConnections();
			await new Promise((resolve) => server.close(resolve));
		});
		const url = `http://127.0.0.1:${server.address().port}/weblav-e2e-outside`;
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
