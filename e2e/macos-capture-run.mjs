// `just macos-capture-vm <VM> [--no-build] [場面...]` の入口。macOS のウィンドウを、解像度・倍率・テーマを固定した
// 撮影用の VM の中で撮る (→ e2e/README.md「ウィンドウを撮る」)。場面は macos-vm/scenes.mjs。
import { guest, GUEST_HOME, runOnHost, VMS } from './lib/macos-vm.mjs';
import { runOutDir } from './lib/vm-runner.mjs';

// 常用のものと同じ名前で写す
const APP = 'target/release/bundle/WebLAV.app';
const SCENES = ['window', 'share', 'folder-dialog', 'menu-bar'];

async function inVm(archive, scenes) {
	const g = guest();
	try {
		g.vm('prepare', '--node');
		await g.unpack(archive, APP);
		g.sh('cp -R "$1" /Applications/', APP);
	} catch (error) {
		g.screenshot();
		throw error;
	}
	const code = await g.shLogged(
		'output.txt',
		'PATH="$PATH:/usr/sbin:/sbin" WEBLAV_E2E_APP=/Applications/WebLAV.app exec ~/bin/node e2e/macos-vm/scenes.mjs "$@"',
		...scenes
	);
	try {
		await g.fetch(`${GUEST_HOME}/weblav-records`);
	} catch (error) {
		console.error(`[macos-capture-vm] 画像を持ち帰れませんでした: ${error.message}`);
		return code || 1;
	}
	return code;
}

async function onHost(args) {
	const [vm, ...rest] = args;
	const scenes = rest.filter((arg) => arg !== '--no-build');
	if (!VMS.includes(vm) || scenes.some((scene) => !SCENES.includes(scene))) {
		console.error(
			`使い方: just macos-capture-vm <${VMS.join('|')}> [--no-build] [${SCENES.join('|')} ...]`
		);
		return 2;
	}
	const out = await runOutDir(vm, 'macos', 'vm-captures');
	const code = await runOnHost({
		vm,
		build: !rest.includes('--no-build'),
		bundleArgs: [],
		app: APP,
		staging: true,
		minutes: 30,
		out,
		script: import.meta.filename,
		args: scenes.length ? scenes : SCENES
	});
	console.log(`[macos-capture-vm] 画像: ${out}/shots`);
	return code;
}

const [first, ...others] = process.argv.slice(2);
try {
	process.exitCode =
		first === '--in-vm'
			? await inVm(others[0], others.slice(1))
			: await onHost(process.argv.slice(2));
} catch (error) {
	console.error(`[macos-capture-vm] ${error.message}`);
	process.exitCode = 1;
}
