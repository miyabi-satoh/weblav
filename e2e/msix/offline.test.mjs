import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	entryNames,
	platform,
	quit,
	relaunch,
	setRootPath,
	sleep,
	workDir
} from '../lib/windows.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

// 電源の切れた NAS の共有 (src/folder_reach.rs)。返事をしない宛先の UNC パスは、Windows のファイル操作が長く戻らない。
// その間も、手元のフォルダーの共有は待たされずに見られ、NAS の共有は「つながっていません」になることを見る。
// 返事をしない宛先には、例に使うと決められたアドレス (192.0.2.1。RFC 5737) を使う。登録の口は今つながる
// フォルダーしか受け付けないので、手元のフォルダーで登録してから、止めている間に DB でパスを書き換える

const OFFLINE_PATH = '\\\\192.0.2.1\\share\\weblav-e2e';
// 手元のフォルダーを開くのに掛かってよい時間。開こうとしている NAS を待つ時間 (TARGET_WAIT の20秒) より十分短く、
// ほかの共有を待つ時間 (OTHERS_WAIT の1秒) には余裕がある
const LOCAL_LIMIT_MS = 3000;

async function timed(promise) {
	const started = Date.now();
	const value = await promise;
	return { value, ms: Date.now() - started };
}

const { scenario } = defineScenarios(platform);

/** 手元のフォルダーと、返事をしない NAS を指す共有を作り、起動し直してログインした状態にする */
async function withOfflineShares(ctx) {
	const local = await workDir(ctx, 'local');
	const nas = await workDir(ctx, 'offline');
	await fs.writeFile(path.join(local, 'hello'), 'hello');
	const before = await ctx.launch();
	await before.api.createAdmin();
	const localShare = await before.api.addRoot(local);
	const nasShare = await before.api.addRoot(nas);
	await quit(before);
	await setRootPath(before.pkg, nasShare.id, OFFLINE_PATH);
	return { running: await relaunch(ctx), localShare, nasShare };
}

scenario(
	'NAS の共有を開いて待っている間も、手元のフォルダーの共有は待たされずに見られ、NAS の共有はつながっていないと返る',
	async (ctx) => {
		const { running, localShare, nasShare } = await withOfflineShares(ctx);
		const { api } = running;
		const opening = timed(api.request('GET', `/shares/${nasShare.id}/browse?path=`));
		// 途中で落ちると、アプリを止めたときにこの要求が切れる。そのエラーが、本当の理由を隠さないようにする
		opening.catch(() => {});

		// 手元のフォルダーが遅れたとき、VM ごと遅かったのか、フォルダーの確認が待たされたのかの手がかりに、
		// 開いている間のフォルダーに触らない要求の時間と、続けてもう一度開いた時間も残す
		let opened = false;
		let slowestHealth = 0;
		const [browsed] = await Promise.all([
			timed(api.browse(localShare.id)).finally(() => (opened = true)),
			(async () => {
				while (!opened) {
					const health = await timed(api.json('GET', '/health'));
					slowestHealth = Math.max(slowestHealth, health.ms);
					await sleep(100);
				}
			})()
		]);
		const again = await timed(api.browse(localShare.id));
		const { value: response, ms: nasMs } = await opening;
		const times = `手元のフォルダー ${browsed.ms}ms・もう一度 ${again.ms}ms・フォルダーに触らない要求は最も長くて ${slowestHealth}ms・NAS ${nasMs}ms`;
		ctx.t.diagnostic(times);

		assert.deepEqual(entryNames(browsed.value), ['hello']);
		assert.ok(browsed.ms < LOCAL_LIMIT_MS, `手元のフォルダーが待たされた (${times})`);
		assert.equal(response.status, 503);
		assert.equal((await response.json()).error.code, 'folder_unreachable');
	}
);

scenario(
	'共有の一覧 (管理画面) で、NAS の共有は「つながっていません」、手元のフォルダーは読めると出る',
	async (ctx) => {
		const { running, localShare, nasShare } = await withOfflineShares(ctx);
		const roots = await running.api.json('GET', '/admin/roots');
		const status = Object.fromEntries(roots.map((root) => [root.id, root.status]));
		assert.equal(status[nasShare.id], 'unreachable');
		assert.equal(status[localShare.id], 'ready');
	}
);
