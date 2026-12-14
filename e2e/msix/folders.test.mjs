import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	assertMissing,
	cancelDialog,
	chooseInDialog,
	entryNames,
	closeWindow,
	folderDialog,
	holdFileOpen,
	isOnTop,
	platform,
	recycleBinNames,
	visibleWindows,
	waitFor,
	workDir
} from '../lib/windows.mjs';
import { runPowerShell } from '../lib/powershell.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

// 共有のフォルダーと OS のつながり: フォルダー選択の窓 (src/folder_picker.rs の最前面の持ち主)、OS のごみ箱と、
// 使用中のファイルの扱い (src/api/shares/fsops.rs)

/** エクスプローラーの窓を開いて前面に出す (管理画面を開いているブラウザーの代わり)。開いた窓を返す */
async function openExplorer(folder) {
	const before = new Set((await visibleWindows()).map((w) => w.hwnd));
	await runPowerShell('Start-Process explorer.exe -ArgumentList $args[0]', [folder]);
	return waitFor(
		async () =>
			(await visibleWindows()).find(
				(w) => !before.has(w.hwnd) && w.className === 'CabinetWClass'
			) ?? null,
		Boolean,
		{ label: 'エクスプローラーの窓が開く' }
	);
}

const { scenario } = defineScenarios(platform);

/**
 * 共有にするフォルダー (中に `hello`) を作り、起動して管理者を作る。後片付けで、開いたままのフォルダー選択の窓を閉じる。
 * `share` なら、窓を通さずに API でフォルダーを共有にする (窓は、それを見るテストだけが通る)
 */
async function launchWithFolder(ctx, { share = false } = {}) {
	const folder = await workDir('folders');
	ctx.deferAfterStop(() => fs.rm(folder, { recursive: true, force: true }));
	await fs.writeFile(path.join(folder, 'hello'), 'hello');
	const running = await ctx.launch();
	ctx.defer(() => cancelDialog(running.pid));
	await running.api.createAdmin();
	return { running, folder, share: share ? await running.api.addRoot(folder) : null };
}

scenario('窓を取り消すと、何も選ばれない', async (ctx) => {
	const { running } = await launchWithFolder(ctx);
	const picked = running.api.pick();
	await waitFor(() => folderDialog(running.pid), Boolean, { label: 'フォルダー選択の窓が出る' });
	await cancelDialog(running.pid);
	assert.equal(await picked, null);
});

scenario(
	'共有の追加で、OS の窓がほかのアプリより前に出て、選んだフォルダーが共有になり中を見られる',
	async (ctx) => {
		const { running, folder } = await launchWithFolder(ctx);
		const explorer = await openExplorer(folder);
		ctx.defer(() => closeWindow(explorer.hwnd));
		const picked = running.api.pick();
		const dialog = await waitFor(() => folderDialog(running.pid), Boolean, {
			label: 'フォルダー選択の窓が出る'
		});
		await waitFor(
			() => isOnTop(dialog.hwnd),
			(top) => top,
			{ label: 'フォルダー選択の窓が、エクスプローラーより前に見えている' }
		);
		await chooseInDialog(dialog.hwnd, folder);
		const chosen = await picked;
		assert.equal(chosen?.toLowerCase(), folder.toLowerCase());
		const share = await running.api.addRoot(chosen);
		assert.deepEqual(entryNames(await running.api.browse(share.id)), ['hello']);
	}
);

scenario('共有の中で消すと、ごみ箱に入る', async (ctx) => {
	const { running, folder, share } = await launchWithFolder(ctx, { share: true });
	const name = `weblav-e2e-${Date.now()}`;
	await fs.writeFile(path.join(folder, name), 'trash me');
	const { jobId } = await running.api.json('POST', `/shares/${share.id}/delete`, {
		json: { paths: [name], permanent: false }
	});
	const job = await running.api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	await assertMissing(path.join(folder, name), '消したファイルが残っている');
	assert.ok((await recycleBinNames()).includes(name), 'ごみ箱に入っている');
});

scenario('共有の中で上書きすると、今あったものがごみ箱に入る', async (ctx) => {
	const { running, folder, share } = await launchWithFolder(ctx, { share: true });
	const name = `weblav-e2e-overwritten-${Date.now()}`;
	await fs.writeFile(path.join(folder, name), 'new');
	await fs.mkdir(path.join(folder, 'overwrite'), { recursive: true });
	await fs.writeFile(path.join(folder, 'overwrite', name), 'old');
	const { jobId } = await running.api.json('POST', '/shares/transfer', {
		json: {
			op: 'copy',
			from: { shareId: share.id, paths: [name] },
			to: { shareId: share.id, path: 'overwrite' },
			onConflict: 'overwrite'
		}
	});
	const job = await running.api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	assert.equal(await fs.readFile(path.join(folder, 'overwrite', name), 'utf8'), 'new');
	assert.ok((await recycleBinNames()).includes(name), '上書きで消えたものがごみ箱に入っている');
});

scenario(
	'ほかのアプリが開いているファイルへ移動して上書きすると、使用中と返り、置き先はそのまま残る',
	async (ctx) => {
		const { running, folder, share } = await launchWithFolder(ctx, { share: true });
		const name = `weblav-e2e-in-use-${Date.now()}`;
		await fs.writeFile(path.join(folder, name), 'new');
		await fs.mkdir(path.join(folder, 'in-use'), { recursive: true });
		const target = path.join(folder, 'in-use', name);
		await fs.writeFile(target, 'old');
		const held = await holdFileOpen(target);
		try {
			const { jobId } = await running.api.json('POST', '/shares/transfer', {
				json: {
					op: 'move',
					from: { shareId: share.id, paths: [name] },
					to: { shareId: share.id, path: 'in-use' },
					onConflict: 'overwrite'
				}
			});
			const job = await running.api.waitJob(jobId);
			assert.equal(job.state, 'failed', JSON.stringify(job));
			assert.equal(job.error, 'entry_in_use');
		} finally {
			await held.release();
		}
		assert.equal(await fs.readFile(target, 'utf8'), 'old', '置き先は元のまま');
		assert.equal(await fs.readFile(path.join(folder, name), 'utf8'), 'new', '移動の元も残る');
	}
);
