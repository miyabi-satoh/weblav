// フォルダー選択・ブックマーク・ごみ箱との連携を確認する。
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	platform,
	activateFinder,
	assertMissing,
	attachRamDisk,
	cancelDialog,
	chooseInDialog,
	detachRamDisk,
	entryNames as names,
	frontState,
	pickAndAddRoot,
	quit,
	trashNames,
	waitDialog,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { closeDialogOnCleanup, windowCount } from './fixtures.mjs';

// 共有のフォルダーと OS のつながり: フォルダー選択の窓 (src/folder_picker.rs)、サンドボックスの外のフォルダーを
// 次の起動でも読むためのブックマーク (src/folder_access.rs)、OS のごみ箱と、別のボリュームへの移動 (src/api/shares/fsops.rs)

const { scenario } = defineScenarios(platform);

scenario('窓を取り消すと、何も選ばれない', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
	closeDialogOnCleanup(ctx);

	const picked = running.api.pick();
	await waitDialog(running);
	await cancelDialog(running.pid);
	assert.equal(await picked, null);
});

scenario(
	'共有の追加で、OS の窓がほかのアプリより前に出て、選んだフォルダーが共有になり中を見られる',
	async (ctx) => {
		const running = await ctx.launch();
		await running.api.createAdmin();
		const folder = await ctx.work('folders');
		await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
		closeDialogOnCleanup(ctx);

		// 管理画面を開いているブラウザーの代わりに、Finder を前面にしておく
		await activateFinder();
		const picked = running.api.pick();
		await waitFor(
			() => frontState(running.pid),
			(state) => state.frontPid === running.pid && state.dialogFocused,
			{ label: 'WebLAV が前面になり、フォルダー選択の窓が前面の窓になる' }
		);
		await chooseInDialog(running.pid, folder);
		assert.equal(await picked, folder);
		const share = await running.api.addRoot(folder);
		assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
	}
);

scenario('起動し直しても、選んだフォルダーを読める', async (ctx) => {
	let running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
	closeDialogOnCleanup(ctx);

	const share = await pickAndAddRoot(running, folder);
	await quit(running);
	running = await ctx.launch({ fresh: false });
	await running.api.login();
	assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
});

scenario(
	'バックアップから戻すと、選んだフォルダーの共有が戻り、起動し直しても読める',
	async (ctx) => {
		let running = await ctx.launch();
		await running.api.createAdmin();
		const folder = await ctx.work('folders');
		await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
		closeDialogOnCleanup(ctx);

		const share = await pickAndAddRoot(running, folder);
		const { api } = running;
		const { ticket } = await api.json('POST', '/admin/backup/ticket');
		const response = await api.request('GET', `/admin/backup?ticket=${encodeURIComponent(ticket)}`);
		assert.equal(response.status, 200);
		const zip = new Blob([await response.arrayBuffer()], { type: 'application/zip' });
		// 戻したことが分かるよう、バックアップを取った後に共有を外しておく
		assert.equal(await api.status('DELETE', `/admin/roots/${share.id}`), 204);
		assert.equal(
			await api.status('GET', `/shares/${share.id}/browse`),
			404,
			'外した共有は見えない'
		);
		const form = new FormData();
		form.append('file', zip, 'backup.zip');
		const staged = await api.json('POST', '/admin/backup/restore/stage', { form });
		assert.equal(
			await api.status('POST', '/admin/backup/restore', { json: { id: staged.id } }),
			204
		);
		// 戻すと全員のセッションが消える。動いている間は選んだときの読む許しがプロセスに残っているので、
		// 戻したブックマークから読めるかは、起動し直して見る
		await quit(running);
		running = await ctx.launch({ fresh: false });
		await running.api.login();
		assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
	}
);

scenario('共有の中で消すと、OS のごみ箱に入る', async (ctx) => {
	// フォルダー選択の窓は、アプリのウィンドウを開いたまま出すのがふつうの使い方なので、ここではその形で選ぶ
	const running = await ctx.launch({ openWindowOnLaunch: true });
	await waitFor(
		() => windowCount(running),
		(count) => count > 0,
		{ label: 'ウィンドウが出る' }
	);
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
	closeDialogOnCleanup(ctx);

	const share = await pickAndAddRoot(running, folder);
	const name = `weblav-e2e-${Date.now()}.txt`;
	await fs.writeFile(path.join(folder, name), 'trash me');
	const { jobId } = await running.api.json('POST', `/shares/${share.id}/delete`, {
		json: { paths: [name], permanent: false }
	});
	const job = await running.api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	await assertMissing(path.join(folder, name), '消したファイルが残っている');
	assert.ok((await trashNames()).includes(name), 'ごみ箱に入っている');
});

scenario('共有の中で上書きすると、今あったものが OS のごみ箱に入る', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
	closeDialogOnCleanup(ctx);

	const share = await pickAndAddRoot(running, folder);
	const name = `weblav-e2e-overwritten-${Date.now()}.txt`;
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
	assert.ok((await trashNames()).includes(name), '上書きで消えたものがごみ箱に入っている');
});

scenario(
	'別のボリュームの共有へフォルダーを上書きで移動すると、置き先が新しいものに替わり、元が消える',
	async (ctx) => {
		const running = await ctx.launch();
		await running.api.createAdmin();
		const folder = await ctx.work('folders');
		await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
		closeDialogOnCleanup(ctx);

		const share = await pickAndAddRoot(running, folder);
		const ramDisk = await attachRamDisk('WeblavE2E');
		// アプリが開いているボリュームなので、止めてから外す
		ctx.deferAfterStop(() => detachRamDisk(ramDisk));
		await fs.mkdir(path.join(folder, 'move-me'));
		await fs.writeFile(path.join(folder, 'move-me', 'new.txt'), 'new');
		await fs.mkdir(path.join(ramDisk.mount, 'move-me'));
		await fs.writeFile(path.join(ramDisk.mount, 'move-me', 'old.txt'), 'old');
		const other = await pickAndAddRoot(running, ramDisk.mount);

		const { jobId } = await running.api.json('POST', '/shares/transfer', {
			json: {
				op: 'move',
				from: { shareId: share.id, paths: ['move-me'] },
				to: { shareId: other.id, path: '' },
				onConflict: 'overwrite'
			}
		});
		const job = await running.api.waitJob(jobId);
		assert.equal(job.state, 'succeeded', JSON.stringify(job));
		assert.deepEqual(await fs.readdir(path.join(ramDisk.mount, 'move-me')), ['new.txt']);
		await assertMissing(path.join(folder, 'move-me'), '移動した元が残っている');
	}
);
