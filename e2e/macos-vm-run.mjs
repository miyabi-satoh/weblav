// `just macos-check-vm <VM> [--no-build] [--profile] [--shard=<1/2|2/2>] [テスト...]` の入口。macOS の確認 (macos-run.mjs) を VM の中で流す。
// 手元の画面・キーボード・フォーカスは使わない (→ e2e/README.md「macOS の確認」)。
import path from 'node:path';
import { CHECK_BUNDLE, CHECK_BUNDLE_ID } from './lib/check-apps.mjs';
import { missingTests, testFiles } from './lib/common.mjs';
import { guest, GUEST_HOME, runEntry, runOnHost, VMS } from './lib/macos-vm.mjs';
import { runOutDir } from './lib/vm-runner.mjs';

// 共有の名前は macos-vm/prepare.sh、ポートは macos-vm/smb-relay.mjs、番地の全体は macos-vm/connect-nas.js と揃える
const SMB = 'smb://admin@localhost:10445/weblav-e2e';
const RECORDS = `${GUEST_HOME}/weblav-records`;
// サンドボックスの中のアプリは、コンテナの外に書けない
const COVERAGE = `${GUEST_HOME}/Library/Containers/${CHECK_BUNDLE_ID}/Data/cov`;

async function inVm(archive, args) {
	const profile = args.includes('--profile');
	const tests = args.filter((arg) => arg !== '--profile');
	const nas = tests.length === 0 || tests.some((name) => /^nas(\.test\.mjs)?$/.test(name));
	const g = guest();
	try {
		g.vm('prepare', '--japanese', '--no-notifications', '--node');
		await g.unpack(archive, CHECK_BUNDLE);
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

const TESTS = path.join(import.meta.dirname, 'macos');

/**
 * 全部を2つに分けて、別々に流すための分け方 (→ e2e/README.md「ビルドと確認を分ける」)。
 * 増えたファイルがどちらからも漏れないよう、名前の一覧でなく、ウィンドウの中の操作 (`window-*`) かそれ以外かで分ける
 */
const inFirstShard = (file) => !path.basename(file).startsWith('window-');
const SHARDS = {
	'--shard=1/2': inFirstShard,
	'--shard=2/2': (file) => !inFirstShard(file)
};

async function onHost(args) {
	const usage = `使い方: just macos-check-vm <${VMS.join('|')}> [--no-build] [--profile] [${Object.keys(SHARDS).join('|')}] [テスト名...]`;
	const [vm, ...rest] = args;
	const flags = rest.filter((arg) => arg.startsWith('-'));
	const names = rest.filter((arg) => !arg.startsWith('-'));
	const shards = flags.filter((flag) => Object.hasOwn(SHARDS, flag));
	const missing = missingTests(TESTS, names);
	if (
		!VMS.includes(vm) ||
		flags.some((flag) => !['--no-build', '--profile', ...shards].includes(flag)) ||
		shards.length > 1 ||
		(shards.length > 0 && names.length > 0) ||
		missing.length
	) {
		for (const name of missing) console.error(`テストがありません: ${name}`);
		console.error(usage);
		return 2;
	}
	const tests =
		shards.length > 0
			? testFiles(TESTS, [])
					.filter(SHARDS[shards[0]])
					.map((file) => path.basename(file))
			: names;
	const out = await runOutDir(vm, 'macos-check');
	const code = await runOnHost({
		vm,
		build: !flags.includes('--no-build'),
		recipe: 'macos-check-build',
		app: CHECK_BUNDLE,
		minutes: 60,
		out,
		script: import.meta.filename,
		args: [...(flags.includes('--profile') ? ['--profile'] : []), ...tests]
	});
	console.log(`[macos-check-vm] 記録: ${out}`);
	return code;
}

await runEntry('macos-check-vm', { inVm, onHost });
