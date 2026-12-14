// macOS の SMB マウントと共有の連携を確認する。
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
	platform,
	createAdmin,
	entryNames as names,
	mountSmb,
	pickAndAddRoot,
	quit,
	smbMountPoint,
	unmount,
	waitFor
} from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { closeDialogOnCleanup } from './fixtures.mjs';

// NAS (SMB の共有) の中のフォルダーを共有にしたとき (docs/folders.md「NAS と外付けのディスク」)。ごみ箱を使えない場所の
// 判定 (src/api/shares/fsops.rs) と、取り出された共有をブックマークからつなぎ直すこと (src/folder_reach.rs・src/folder_access.rs)。
// 手元の NAS を環境変数 WEBLAV_E2E_SMB (`smb://<ユーザー>@<ホスト>/<共有>`) で指したときだけ回す。共有の直下に
// 確かめ用のフォルダーを作って消す。途中で共有を取り出すので、ほかで使っている最中には回さない

const SMB = process.env.WEBLAV_E2E_SMB;

const { scenario } = defineScenarios(platform);

scenario(
	'NAS の中のフォルダーを窓で選ぶと共有になり、中を見られる。ごみ箱は使えないと伝える',
	{ skip: !SMB && 'WEBLAV_E2E_SMB が無い' },
	async (ctx) => {
		const running = await ctx.launch();
		await createAdmin(running);
		const wasMounted = (await smbMountPoint(SMB)) !== null;
		// アプリが共有を開いているので、止めてから外す
		ctx.deferAfterStop(async () => {
			const mount = !wasMounted && (await smbMountPoint(SMB));
			if (mount) await unmount(mount);
		});
		const mount = await mountSmb(SMB);
		const folderName = path.basename(await fs.mkdtemp(path.join(mount, 'weblav-e2e-')));
		ctx.deferAfterStop(async () => {
			const current = await mountSmb(SMB);
			await fs.rm(path.join(current, folderName), { recursive: true, force: true });
		});
		closeDialogOnCleanup(ctx);
		await fs.writeFile(path.join(mount, folderName, 'hello.txt'), 'hello');

		const share = await pickAndAddRoot(running, path.join(await smbMountPoint(SMB), folderName));
		assert.deepEqual(names(await running.api.browse(share.id)), ['hello.txt']);
		const check = await running.api.json('POST', `/shares/${share.id}/delete/check`, {
			json: { paths: ['hello.txt'] }
		});
		assert.equal(check.trash, false, '消すと元に戻せない');
	}
);

scenario(
	'共有を取り出しても、開くとつなぎ直して見られる',
	{ skip: !SMB && 'WEBLAV_E2E_SMB が無い' },
	async (ctx) => {
		const running = await ctx.launch();
		await createAdmin(running);
		const wasMounted = (await smbMountPoint(SMB)) !== null;
		// アプリが共有を開いているので、止めてから外す
		ctx.deferAfterStop(async () => {
			const mount = !wasMounted && (await smbMountPoint(SMB));
			if (mount) await unmount(mount);
		});
		const mount = await mountSmb(SMB);
		const folderName = path.basename(await fs.mkdtemp(path.join(mount, 'weblav-e2e-')));
		ctx.deferAfterStop(async () => {
			const current = await mountSmb(SMB);
			await fs.rm(path.join(current, folderName), { recursive: true, force: true });
		});
		closeDialogOnCleanup(ctx);
		await fs.writeFile(path.join(mount, folderName, 'hello.txt'), 'hello');

		const share = await pickAndAddRoot(running, path.join(mount, folderName));
		await unmount(await smbMountPoint(SMB));
		assert.equal(await smbMountPoint(SMB), null, '取り出されている');
		// つなぎ直しは開いたときに頼む。載るまでの間は、つながっていないと返ることがある
		const browse = await waitFor(() => running.api.browse(share.id).catch(() => null), Boolean, {
			label: 'つなぎ直して見られる',
			timeout: 60_000,
			interval: 2000
		});
		assert.deepEqual(names(browse), ['hello.txt']);
		assert.ok(await smbMountPoint(SMB), 'OS が共有を載せ直している');
	}
);

scenario(
	'起動の時に取り出されていた共有も、後からほかのアプリが載せると開ける',
	{ skip: !SMB && 'WEBLAV_E2E_SMB が無い' },
	async (ctx) => {
		let running = await ctx.launch();
		await createAdmin(running);
		const wasMounted = (await smbMountPoint(SMB)) !== null;
		// アプリが共有を開いているので、止めてから外す
		ctx.deferAfterStop(async () => {
			const mount = !wasMounted && (await smbMountPoint(SMB));
			if (mount) await unmount(mount);
		});
		const mount = await mountSmb(SMB);
		const folderName = path.basename(await fs.mkdtemp(path.join(mount, 'weblav-e2e-')));
		ctx.deferAfterStop(async () => {
			const current = await mountSmb(SMB);
			await fs.rm(path.join(current, folderName), { recursive: true, force: true });
		});
		closeDialogOnCleanup(ctx);
		await fs.writeFile(path.join(mount, folderName, 'hello.txt'), 'hello');

		const share = await pickAndAddRoot(running, path.join(mount, folderName));
		await quit(running);
		running = null;
		await unmount(await smbMountPoint(SMB));
		running = await ctx.launch({ fresh: false });
		await running.api.login();
		// ログインの後に NAS をつなぐ Finder の代わりに、このテストが載せる
		await mountSmb(SMB);
		const browse = await waitFor(() => running.api.browse(share.id).catch(() => null), Boolean, {
			label: '後から載った共有を見られる',
			timeout: 30_000,
			interval: 2000
		});
		assert.deepEqual(names(browse), ['hello.txt']);
	}
);
