// 共有のフォルダーと OS のつながり: フォルダー選択の窓 (src/folder_picker.rs。rfd が portal の FileChooser で出す) と、
// OS のごみ箱 (src/api/shares/fsops.rs。freedesktop のごみ箱)
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	activeWindow,
	assertMissing,
	cancelDialog,
	chooseInDialog,
	entryNames as names,
	launchOtherWindow,
	sleep,
	startPick,
	trashedPaths,
	waitDialog,
	platform
} from '../lib/linux.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

const { scenario } = defineScenarios(platform);
scenario(
	'共有の追加で、OS の窓がほかのアプリより前に出て、選んだフォルダーが共有になり中を見られる',
	async (ctx) => {
		const running = await ctx.launch();
		await running.api.createAdmin();
		const folder = await ctx.work('folders');
		await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
		// 管理画面を開いているブラウザーの代わりに、ほかのアプリの窓を前面にしておく
		const other = await launchOtherWindow();
		ctx.defer(() => other.close());
		const before = await activeWindow();
		assert.equal(before?.app, other.app, 'ほかのアプリの窓が前面にある');
		const { picked, isOpen } = startPick(running);
		ctx.defer(async () => {
			if (isOpen()) await cancelDialog();
		});
		// 前面がほかのアプリの窓から外れ、打った場所が窓に届いて選ばれることで、窓がキーを受ける前面に出たことを見る
		await waitDialog(before);
		await chooseInDialog(folder, isOpen);
		assert.equal(await picked, folder);
		const share = await running.api.addRoot(folder);
		assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
	}
);

scenario('窓を取り消すと、何も選ばれない', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const before = await activeWindow();
	const { picked, isOpen } = startPick(running);
	ctx.defer(async () => {
		if (isOpen()) await cancelDialog();
	});
	await waitDialog(before);
	await sleep(1000);
	await cancelDialog();
	assert.equal(await picked, null);
});

scenario('共有の中で消すと、OS のごみ箱に入る', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	const share = await running.api.addRoot(folder);
	const name = `weblav-e2e-${Date.now()}.txt`;
	await fs.writeFile(path.join(folder, name), 'trash me');
	const { jobId } = await running.api.json('POST', `/shares/${share.id}/delete`, {
		json: { paths: [name], permanent: false }
	});
	const job = await running.api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	await assertMissing(path.join(folder, name), '消したファイルが残っている');
	assert.ok((await trashedPaths()).includes(path.join(folder, name)), 'ごみ箱に入っている');
});

scenario('共有の中で上書きすると、今あったものが OS のごみ箱に入る', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await ctx.work('folders');
	const share = await running.api.addRoot(folder);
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
	assert.ok(
		(await trashedPaths()).includes(path.join(folder, 'overwrite', name)),
		'上書きで消えたものがごみ箱に入っている'
	);
});
