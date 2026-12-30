// macOS 版の .app を組み立て、サンドボックスの権限と hardened runtime を付けて署名する。配る版は scripts/release-mac.mjs が作る。
// ADR: キーチェーンに Apple Development の証明書があればそれで、なければ ad-hoc で署名する (→ docs/distribution.md「ビルド・配布の方法」)。
// --check はコンテナ・ログイン項目・LaunchServices の識別を常用の WebLAV と分ける。
// macOS がコンテナを保護する TestFlight 版を常用していても、確かめがそのデータに触れないようにする。
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { CHECK_BUNDLE, CHECK_BUNDLE_ID, CHECK_BUNDLE_NAME } from '../e2e/lib/check-apps.mjs';
import { readVersion } from './cargo-version.mjs';
import {
	APP_NAME,
	BUNDLE_ID,
	ENTITLEMENTS,
	EXECUTABLE,
	assembleApp,
	readBuildNumber
} from './mac-app.mjs';

let options;
try {
	({ values: options } = parseArgs({
		options: { check: { type: 'boolean' }, binary: { type: 'string' } },
		strict: true
	}));
} catch {
	console.error('使い方: node scripts/bundle-mac.mjs [--check] [--binary <path>]');
	process.exit(2);
}
const appDir = options.check ? CHECK_BUNDLE : 'target/release/bundle/WebLAV.app';
const version = readVersion();
await assembleApp({
	binary: options.binary ?? join('target/release', EXECUTABLE),
	appDir,
	version,
	build: readBuildNumber(),
	identifier: options.check ? CHECK_BUNDLE_ID : BUNDLE_ID,
	name: options.check ? CHECK_BUNDLE_NAME : APP_NAME
});
// 名前でなくハッシュで指す。更新した証明書と古いものが同じ名前で並ぶと、名前では codesign が曖昧で断るため
let identities = '';
try {
	identities = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], {
		encoding: 'utf8'
	});
} catch (error) {
	console.warn(`キーチェーンの証明書を読めないので ad-hoc で署名します: ${error.message}`);
}
const match = /^\s*\d+\)\s+([0-9A-F]{40})\s+"(Apple Development: [^"]+)"/m.exec(identities);
const identity = match ? { sign: match[1], name: match[2] } : { sign: '-', name: 'ad-hoc' };
execFileSync(
	'codesign',
	[
		'--force',
		'--options',
		'runtime',
		'--sign',
		identity.sign,
		'--entitlements',
		ENTITLEMENTS,
		appDir
	],
	{ stdio: 'inherit' }
);
execFileSync('codesign', ['--verify', '--strict', appDir], { stdio: 'inherit' });
console.log(`signed with ${identity.name}`);
console.log(`wrote ${appDir} (v${version})`);
