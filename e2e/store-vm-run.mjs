// `just store-check-vm <VM> [<variant>]` の入口。Smart App Control (SAC) がオンの Windows の VM に、Microsoft Store の版を入れて起動し、
// SAC に止められずに待ち受けることを見る (msix-vm/store-guest.ps1。→ e2e/README.md「Store の版の確認」)。
// Store の署名は Store から入れたときにしか付かないので、手元で作った MSIX では見られない。入れるのは公開中の版で、
// 手元のコミットの版ではない。<variant> は vm-checks の variants のうち SAC をオンにした状態の名前で、流し手の -Variant に渡す
// (win11-26h2 は、きれいな状態が SAC オフで、オンは sac だけにある)。記録は target/vm-checks/<VM>/<日時>-store-check/ に持ち帰る。
import { createWriteStream } from 'node:fs';
import fs from 'node:fs/promises';
import path from 'node:path';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { runInVm, runOutDir } from './lib/vm-runner.mjs';

const fail = (message, code = 1) => {
	console.error(`[store-check-vm] ${message}`);
	process.exit(code);
};
if (process.platform !== 'win32') fail('Windows で回してください');
const [vm, variant, ...rest] = process.argv.slice(2);
if (!vm || rest.length > 0) fail('使い方: just store-check-vm <VM> [<variant>]', 2);

// 評価版のイメージの winget (App Installer) は古く、Store の接続先の証明書の固定が今の証明書と合わずに断られる
// (0x8a15005e)。Windows Update では Store のアプリは新しくならないので、winget-cli の最新のリリースの App Installer と
// 依存を VM に写して入れる (Windows Sandbox に winget を入れる Microsoft の手順と同じ形)。落とすのはリリースごとに1回で、
// target/vm-checks/winget/<タグ>/ に置いておく
const WINGET_RELEASES = 'https://github.com/microsoft/winget-cli/releases';
const WINGET_FILES = [
	'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe.msixbundle',
	'DesktopAppInstaller_Dependencies.zip'
];

const wingetCache = path.join(import.meta.dirname, '..', 'target', 'vm-checks', 'winget');

/** 最新のリリースのタグ。引けなければ (ネットワークが無い・断られた)、落としてあるうちの新しいもの */
async function wingetTag() {
	try {
		const latest = await fetch(`${WINGET_RELEASES}/latest`, {
			redirect: 'manual',
			signal: AbortSignal.timeout(30_000)
		});
		const tag = latest.headers.get('location')?.match(/\/tag\/([^/]+)$/)?.[1];
		if (tag) return tag;
		console.log(`[store-check-vm] winget-cli の最新のリリースが分かりません (${latest.status})`);
	} catch (error) {
		console.log(`[store-check-vm] winget-cli の最新のリリースを引けません: ${error.message}`);
	}
	const cached = [];
	for (const tag of await fs.readdir(wingetCache).catch(() => [])) {
		const has = await Promise.all(
			WINGET_FILES.map((name) => fs.stat(path.join(wingetCache, tag, name)).catch(() => null))
		);
		if (has.every(Boolean)) cached.push(tag);
	}
	const tag = cached.sort((a, b) => a.localeCompare(b, 'en', { numeric: true })).at(-1);
	if (!tag) throw new Error('winget-cli のリリースを引けず、落としてあるものもありません');
	return tag;
}

async function wingetFiles() {
	const tag = await wingetTag();
	const dir = path.join(wingetCache, tag);
	await fs.mkdir(dir, { recursive: true });
	const files = [];
	for (const name of WINGET_FILES) {
		const file = path.join(dir, name);
		files.push(file);
		if (await fs.stat(file).catch(() => null)) continue;
		console.log(`[store-check-vm] winget ${tag} の ${name} を落とします`);
		// 200 MB ほど。止まったまま待ち続けないよう、落とし終えるまでの時間に十分に長い上限を置く (切れたら下で書きかけを消す)
		const response = await fetch(`${WINGET_RELEASES}/download/${tag}/${name}`, {
			signal: AbortSignal.timeout(30 * 60_000)
		});
		if (!response.ok) throw new Error(`${name} を落とせません (${response.status})`);
		// 途中で切れたものを、落とし終えたものと取り違えないよう、別の名前で書いてから移す
		try {
			await pipeline(Readable.fromWeb(response.body), createWriteStream(`${file}.part`));
		} catch (error) {
			await fs.rm(`${file}.part`, { force: true });
			throw error;
		}
		await fs.rename(`${file}.part`, file);
	}
	return { tag, files };
}

try {
	const winget = await wingetFiles();
	const out = await runOutDir(vm, 'store-check');
	const code = await runInVm({
		vm,
		guestScript: path.join(import.meta.dirname, 'msix-vm', 'store-guest.ps1'),
		files: winget.files,
		out,
		// Store から落とす時間を含む
		minutes: 30,
		guestArgs: [winget.tag],
		variant
	});
	console.log(`[store-check-vm] 記録: ${out}`);
	process.exit(code);
} catch (error) {
	fail(error.message);
}
