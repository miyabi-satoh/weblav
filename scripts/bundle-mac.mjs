// macOS 版の .app を組み立て、サンドボックスの権限と hardened runtime を付けて署名する。配る版は scripts/release-mac.mjs が作る。
// ADR: キーチェーンに Apple Development の証明書があればそれで、なければ ad-hoc で署名する (→ docs/distribution.md「ビルド・配布の方法」)。
// --check はコンテナ・ログイン項目・LaunchServices の識別を常用の WebLAV と分ける。
// macOS がコンテナを保護する TestFlight 版を常用していても、確かめがそのデータに触れないようにする。
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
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
const appDir = options.check
	? 'target/release/bundle-check/WebLAV Check.app'
	: 'target/release/bundle/WebLAV.app';
const version = readVersion();
await assembleApp({
	binary: options.binary ?? join('target/release', EXECUTABLE),
	appDir,
	version,
	build: readBuildNumber(),
	identifier: options.check ? `${BUNDLE_ID}.macos-check` : BUNDLE_ID,
	name: options.check ? 'WebLAV Check' : APP_NAME
});
const identities = execFileSync('security', ['find-identity', '-v', '-p', 'codesigning'], {
	encoding: 'utf8'
});
const identity = /"(Apple Development: [^"]+)"/.exec(identities)?.[1] ?? '-';
execFileSync(
	'codesign',
	['--force', '--options', 'runtime', '--sign', identity, '--entitlements', ENTITLEMENTS, appDir],
	{ stdio: 'inherit' }
);
console.log(`signed with ${identity === '-' ? 'ad-hoc' : identity}`);
console.log(`wrote ${appDir} (v${version})`);
