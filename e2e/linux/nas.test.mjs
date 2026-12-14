// NAS (SMB の共有) の中のフォルダーを共有にしたとき (docs/folders.md「NAS と外付けのディスク」)。ごみ箱を使えない場所の
// 判定 (src/api/shares/fsops.rs) と、取り外された共有を gio でつなぎ直すこと (src/folder_reach.rs)。
// 共有は、VM の中の samba が guest で出す `e2e` (e2e/vm/user-data-*.yaml)。ファイルの窓の「他の場所」からつなぐのと同じ gvfs で載せる
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	entryNames as names,
	fileExists,
	gvfsSmbPath,
	mountSmb,
	pickAndAddRoot,
	unmountSmb,
	waitFor,
	platform
} from '../lib/linux.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

const HOST = 'localhost';
const SHARE = 'e2e';
const URL = `smb://${HOST}/${SHARE}`;
const MOUNT = () => gvfsSmbPath(HOST, SHARE);

const { scenario } = defineScenarios(platform);
async function nasFolder(ctx) {
	let folder;
	// 載せるのが落ちても、外す後片付けは流す。載ったまま残すと、次のテストが古い共有を見るため
	ctx.deferAfterStop(async () => {
		try {
			if (folder) {
				await mountSmb(URL);
				await fs.rm(folder, { recursive: true, force: true });
			}
		} finally {
			await unmountSmb(URL);
		}
	});
	await mountSmb(URL);
	// 前のテストが外した直後に載せ直すと、gvfs がしばらく入出力のエラーを返すので、書けるまで待つ
	folder = await waitFor(
		() => fs.mkdtemp(path.join(MOUNT(), 'weblav-e2e-')).catch(() => null),
		Boolean,
		{ label: '載せた NAS の共有に書ける', timeout: 30_000, interval: 1000 }
	);
	await fs.writeFile(path.join(folder, 'hello.txt'), 'hello');
	return folder;
}
scenario(
	'NAS の中のフォルダーを窓で選ぶと共有になり、中を見られる。ごみ箱は使えないと伝える',
	async (ctx) => {
		const running = await ctx.launch();
		await running.api.createAdmin();
		const folder = await nasFolder(ctx);
		const share = await pickAndAddRoot(running, folder);
		assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
		const check = await running.api.json('POST', `/shares/${share.id}/delete/check`, {
			json: { paths: ['hello.txt'] }
		});
		assert.equal(check.trash, false, '消すと元に戻せない');
	}
);

scenario('共有を取り外しても、開くとつなぎ直して見られる', async (ctx) => {
	const running = await ctx.launch();
	await running.api.createAdmin();
	const folder = await nasFolder(ctx);
	const share = await running.api.addRoot(folder);
	await unmountSmb(URL);
	assert.equal(await fileExists(folder), false, '取り外されている');
	// つなぎ直しは開いたときに頼む。載るまでの間は、つながっていないと返ることがある
	const browse = await waitFor(() => running.api.browse(share.id).catch(() => null), Boolean, {
		label: 'つなぎ直して見られる',
		timeout: 60_000,
		interval: 2000
	});
	assert.deepEqual(names(browse), ['hello.txt']);
});
