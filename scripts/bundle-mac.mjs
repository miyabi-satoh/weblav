// macOS 版の .app を組み立て、サンドボックスの権限付きで ad-hoc 署名する。配る版は scripts/release-mac.mjs が作る。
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
execFileSync('codesign', ['--force', '--sign', '-', '--entitlements', ENTITLEMENTS, appDir], {
	stdio: 'inherit'
});
console.log(`wrote ${appDir} (v${version})`);
