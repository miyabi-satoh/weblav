// `just macos-check-vm <VM> [--no-build] [--profile] [テスト...]` の入口。macOS の確認 (macos-run.mjs) を VM の中で流す。
// 手元の画面・キーボード・フォーカスは使わない (→ e2e/README.md「macOS の確認」)。
import { existsSync } from 'node:fs';
import path from 'node:path';
import { testFiles } from './lib/common.mjs';
import { guest, GUEST_HOME, runOnHost, VMS } from './lib/macos-vm.mjs';
import { runOutDir } from './lib/vm-runner.mjs';

const APP = 'target/release/bundle-check/WebLAV Check.app';
// 共有とポートは macos-vm/prepare.sh と揃える
const SMB = 'smb://admin@localhost:10445/weblav-e2e';
const RECORDS = `${GUEST_HOME}/weblav-records`;
// サンドボックスの中のアプリは、コンテナの外に書けない
const COVERAGE = `${GUEST_HOME}/Library/Containers/com.amiiby.weblav.macos-check/Data/cov`;

async function inVm(archive, args) {
	const profile = args.includes('--profile');
	const tests = args.filter((arg) => arg !== '--profile');
	const nas = tests.length === 0 || tests.some((name) => /^nas(\.test\.mjs)?$/.test(name));
	const g = guest();
	try {
		g.vm('prepare', '--japanese', '--no-notifications', '--node');
		await g.unpack(archive, APP);
		g.sh('bash e2e/macos-vm/prepare.sh "$@"', ...(nas ? ['--nas'] : []));
	} catch (error) {
		g.screenshot();
		throw error;
	}
	const env = [
		`WEBLAV_E2E_STDERR=${RECORDS}/app-stderr.log`,
		...(nas ? [`WEBLAV_E2E_SMB=${SMB}`] : []),
		...(profile ? [`WEBLAV_E2E_PROFILE_FILE=${COVERAGE}/weblav-%p-%8m.profraw`] : [])
	];
	const code = await g.shLogged(
		'output.txt',
		`mkdir -p ${RECORDS}; cd e2e; PATH="$PATH:/usr/sbin:/sbin" exec env ${env.join(' ')} ~/bin/node macos-run.mjs "$@"`,
		...tests
	);
	if (code !== 0) {
		// 速さの絞り (macos-vm/prepare.sh) が WebLAV のポートを通さず、API が応えないことがまれにある
		try {
			g.sh(
				`echo admin | sudo -S -p '' bash -c 'dnctl show; pfctl -s info; pfctl -s rules -v; netstat -anv -p tcp | grep 18370' >${RECORDS}/network.txt 2>&1 || true`
			);
		} catch (error) {
			console.error(`[macos-check-vm] 通信の状態を残せませんでした: ${error.message}`);
		}
	}
	try {
		g.sh(
			`if [ -d e2e/failures/macos ]; then cp -R e2e/failures/macos ${RECORDS}/failures; fi; if [ -d ${COVERAGE} ]; then cp -R ${COVERAGE} ${RECORDS}/cov; fi`
		);
		await g.fetch(RECORDS);
	} catch (error) {
		console.error(`[macos-check-vm] 記録を持ち帰れませんでした: ${error.message}`);
		return code || 1;
	}
	return code;
}

async function onHost(args) {
	const usage = `使い方: just macos-check-vm <${VMS.join('|')}> [--no-build] [--profile] [テスト名...]`;
	const [vm, ...rest] = args;
	const flags = rest.filter((arg) => arg.startsWith('-'));
	const tests = rest.filter((arg) => !arg.startsWith('-'));
	const missing = testFiles(path.join(import.meta.dirname, 'macos'), tests).filter(
		(file) => !existsSync(file)
	);
	if (
		!VMS.includes(vm) ||
		flags.some((flag) => !['--no-build', '--profile'].includes(flag)) ||
		missing.length
	) {
		for (const file of missing) console.error(`テストがありません: ${path.basename(file)}`);
		console.error(usage);
		return 2;
	}
	const out = await runOutDir(vm, 'macos-check');
	const code = await runOnHost({
		vm,
		build: !flags.includes('--no-build'),
		bundleArgs: ['--check'],
		app: APP,
		minutes: 60,
		out,
		script: import.meta.filename,
		args: [...(flags.includes('--profile') ? ['--profile'] : []), ...tests]
	});
	console.log(`[macos-check-vm] 記録: ${out}`);
	return code;
}

const [first, ...others] = process.argv.slice(2);
try {
	process.exitCode =
		first === '--in-vm'
			? await inVm(others[0], others.slice(1))
			: await onHost(process.argv.slice(2));
} catch (error) {
	console.error(`[macos-check-vm] ${error.message}`);
	process.exitCode = 1;
}
