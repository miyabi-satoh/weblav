// ウィンドウ内のログインの再取得を確認する。
import assert from 'node:assert/strict';
import { hasElement, pressAppMenuItem, waitElement } from '../lib/macos-web.mjs';
import {
	logCount,
	platform,
	preferredLanguage,
	pressMenuItem,
	runSql,
	sleep,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { labelsFor } from '../lib/tray-labels.mjs';
import { withShareWindow, windowActions } from './fixtures.mjs';

/** 鍵でのログインが効かなかったとみなす間 (src/tray/app_window/mod.rs の LOGIN_RETRY_INTERVAL) */
const LOGIN_RETRY_INTERVAL = 10_000;

const { scenario } = defineScenarios(platform);

const LOGIN_BUTTON = { role: 'AXButton', name: 'ログイン' };
const shareHeading = (shareName) => ({ role: 'AXHeading', name: shareName });
const reload = (running) => pressAppMenuItem(running.pid, '表示', 'ページを再読み込み');
/** このコンピューターのユーザーのログインを切る */
const expireOwnerSessions = () =>
	runSql('UPDATE users SET session_generation = session_generation + 1 WHERE is_owner = 1');

scenario('ログインが切れると、ウィンドウの中で入り直し、開いていたページに戻る', async (ctx) => {
	const running = await ctx.launch({ openWindowOnLaunch: true });
	const { shareName } = await withShareWindow(ctx);
	await expireOwnerSessions();
	await reload(running);
	await waitElement(running.pid, shareHeading(shareName), {
		label: '入り直して共有のページに戻る'
	});
	assert.equal(await hasElement(running.pid, LOGIN_BUTTON), false, 'ログインの画面は出ない');
});

scenario(
	'入り直してもすぐ切れるときは、繰り返さずにログインの画面を出し、間をおけばまた入り直す',
	async (ctx) => {
		const running = await ctx.launch({ openWindowOnLaunch: true });
		const { shareName } = await withShareWindow(ctx);
		const { windowCount, closeFront, openShare } = windowActions(running, shareName);
		ctx.defer(() => runSql('DROP TRIGGER IF EXISTS e2e_drop_new_sessions'));
		const tray = labelsFor(await preferredLanguage());
		const stuck = 'window login did not stick';
		// 入り直しの間隔はウィンドウごとに持つので、開き直したウィンドウで、初めに開いたときの入り直しの影響を受けずに見る
		await closeFront();
		await waitFor(windowCount, (n) => n === 0, { label: 'ウィンドウが閉じる' });
		await pressMenuItem(running.pid, tray.appOpen);
		await waitFor(windowCount, (n) => n === 1, { label: 'ウィンドウが開く' });
		await openShare();
		const before = await logCount(stuck);
		// Cookie を残せないときと同じく、入り直して作ったセッションをすぐ消す
		await runSql(
			'CREATE TRIGGER e2e_drop_new_sessions AFTER INSERT ON tower_sessions BEGIN DELETE FROM tower_sessions WHERE id = NEW.id; END'
		);
		await expireOwnerSessions();
		await reload(running);
		await waitElement(running.pid, LOGIN_BUTTON, { label: 'ログインの画面が出る' });
		const shownAt = Date.now();
		// 記録はファイルに遅れて書かれることがあるので、出るまで待つ
		await waitFor(
			() => logCount(stuck),
			(n) => n >= before + 1,
			{ label: '入り直しが効かなかったと記録する' }
		);
		// 繰り返したかは、ここで見る。入り直しを繰り返していれば、ログインの画面から離れ、記録も増える
		await sleep(3000);
		assert.ok(await hasElement(running.pid, LOGIN_BUTTON), 'ログインの画面のまま');
		assert.equal(await logCount(stuck), before + 1, '入り直しを繰り返さない');

		await runSql('DROP TRIGGER e2e_drop_new_sessions');
		await sleep(Math.max(0, shownAt + LOGIN_RETRY_INTERVAL + 500 - Date.now()));
		await reload(running);
		await waitElement(running.pid, shareHeading(shareName), {
			label: '間をおくと、また入り直して共有のページに戻る'
		});
	}
);
