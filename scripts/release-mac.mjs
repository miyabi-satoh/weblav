// Mac 版の配る版を作る (→ docs/distribution.md「Mac の配るバージョン」)。
// `just release-mas`: ユニバーサル版を Mac App Store 向けに署名して pkg にし、App Store Connect に上げる。
// `just release-mac`: ユニバーサル版を Developer ID で署名・公証し、DMG を target/release-mac/<版>/ に置く。
//   Mac App Store の審査が通らないときだけ使う。
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, symlinkSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline/promises';
import { parseArgs } from 'node:util';
import { readVersion } from './cargo-version.mjs';
import {
	BUNDLE_ID,
	ENTITLEMENTS,
	EXECUTABLE,
	INFO_PLIST,
	assembleApp,
	releaseBuildNumber
} from './mac-app.mjs';
import { checkVersionTag } from './release-tag.mjs';

// 証明書とプロファイルの Team ID (developer.apple.com/account の Membership details)
const TEAM_ID = 'V6W6CVP93A';
// アプリ用パスワードはどのアプリでも使えるので、項目をアプリ間で共有する
const APPLE_PASSWORD_SERVICE = 'com.amiiby.apple-app-password';
const RUST_TARGETS = ['aarch64-apple-darwin', 'x86_64-apple-darwin'];
// Store の版と Store の外の版を、同じ版でも互いに消さないよう分けて置く
const APP_STORE_OUT_ROOT = 'target/release-mas';
const DEVELOPER_ID_OUT_ROOT = 'target/release-mac';

function run(command, args, options = {}) {
	execFileSync(command, args, { stdio: 'inherit', ...options });
}

function read(command, args, options = {}) {
	return execFileSync(command, args, { encoding: 'utf8', ...options }).trim();
}

function fail(message) {
	console.error(message);
	process.exit(1);
}

// 登録してある Apple Account (同じ service の項目のアカウント)。dump-keychain は値を出さず、属性だけを読む
function appleAccounts() {
	let dump;
	try {
		// 項目の多いキーチェーンでは、出力が既定の上限 (1 MB) を超える
		dump = read('security', ['dump-keychain'], {
			stdio: ['ignore', 'pipe', 'pipe'],
			maxBuffer: 64 * 1024 * 1024
		});
	} catch (error) {
		fail(`キーチェーンを読めません: ${String(error.stderr ?? '').trim() || error.message}`);
	}
	return dump
		.split(/^keychain: /m)
		.filter(
			(block) =>
				/^class: "genp"/m.test(block) && block.includes(`"svce"<blob>="${APPLE_PASSWORD_SERVICE}"`)
		)
		.map((block) => /^\s*"acct"<blob>="([^"]*)"/m.exec(block)?.[1])
		.filter(Boolean);
}

async function storeCredentials() {
	if (!process.stdin.isTTY) fail('認証情報の登録は端末から実行してください');
	const prompt = createInterface({
		input: process.stdin,
		output: process.stdout
	});
	let appleId;
	try {
		appleId = (await prompt.question('Apple Account のメールアドレス: ')).trim();
	} finally {
		prompt.close();
	}
	if (!appleId) fail('Apple Account のメールアドレスを入力してください');
	// 新しい項目を入れてから古い項目を消す。パスワードの入力を取りやめても、前の登録が残るように
	run('security', [
		'add-generic-password',
		'-U',
		'-s',
		APPLE_PASSWORD_SERVICE,
		'-a',
		appleId,
		'-w'
	]);
	for (const account of appleAccounts().filter((account) => account !== appleId)) {
		run('security', ['delete-generic-password', '-s', APPLE_PASSWORD_SERVICE, '-a', account]);
	}
}

function readCredentials() {
	const accounts = appleAccounts();
	if (accounts.length !== 1) {
		fail(
			accounts.length === 0
				? 'Apple Account の認証情報がキーチェーンにありません。just mac-credentials を実行してください'
				: 'Apple Account の認証情報がキーチェーンに複数あります。just mac-credentials で登録し直してください'
		);
	}
	const [appleId] = accounts;
	try {
		const password = read(
			'security',
			['find-generic-password', '-s', APPLE_PASSWORD_SERVICE, '-a', appleId, '-w'],
			{ stdio: ['ignore', 'pipe', 'pipe'] }
		);
		return { appleId, password };
	} catch (error) {
		// キーチェーンがロックされている・読むのを断ったときも、理由が分かるよう security の出力を添える
		fail(
			`アプリ用パスワードをキーチェーンから読めません: ${String(error.stderr ?? '').trim() || 'security が失敗しました'}`
		);
	}
}

// キーチェーンにある証明書の名前。インストーラーの証明書はコード署名の用途に出ないので、policy で分ける
function identity(prefixes, policy) {
	const identities = read('security', ['find-identity', '-v', ...(policy ? ['-p', policy] : [])]);
	for (const prefix of prefixes) {
		const match = new RegExp(`"(${prefix}: [^"]+\\(${TEAM_ID}\\))"`).exec(identities);
		if (match) {
			return match[1];
		}
	}
	fail(
		`キーチェーンに ${prefixes[0]} の証明書がありません。要るものと作り方は docs/distribution.md「Mac の配るバージョン」にあります`
	);
}

// 手元の変更が入っていたり履歴が浅かったりすると、どのコミットの版か分からなくなる (画面に出すビルド番号はコミットの数)。
// 配る版は CI を通った main か release/<バージョン> のブランチから作り、そのバージョンのタグが有ればタグのコミットから作る
// (→ docs/distribution.md「Mac の配るバージョン」・「バージョンとタグ」)
function checkSource({ requireReleaseBranch, version }) {
	if (read('git', ['status', '--porcelain']) !== '') {
		fail('コミットしていない変更があります。配る版はコミットした状態から作ります');
	}
	if (read('git', ['rev-parse', '--is-shallow-repository']) === 'true') {
		fail(
			'履歴が浅い clone です。ビルド番号を数えられないので、git fetch --unshallow してから流してください'
		);
	}
	if (!requireReleaseBranch) {
		return;
	}
	const branch = read('git', ['branch', '--show-current']);
	if (branch !== 'main' && branch !== `release/${version}`) {
		fail(
			`main でも release/${version} でもない (${branch || 'ブランチの外'}) ので止めました。上げずに試すときは --no-upload を付けます`
		);
	}
	// 手元のブランチが GitHub と違うと、CI を通っていないコミットや、遅れた版から作ることになる
	run('git', ['fetch', '--quiet', 'origin', branch]);
	if (read('git', ['rev-parse', 'HEAD']) !== read('git', ['rev-parse', `origin/${branch}`])) {
		fail(
			`手元の ${branch} が GitHub の ${branch} と違います。遅れていれば git pull --ff-only、push していないコミットがあれば PR で入れてから流してください`
		);
	}
	try {
		checkVersionTag(version);
	} catch (error) {
		fail(error.message);
	}
}

// plist の1つの値を読む。-extract は鍵の名前の「.」を階層の区切りと読むので、名前の中の「.」は `\.` と逃がす
function plistValue(xml, keyPath) {
	return read('plutil', ['-extract', keyPath, 'raw', '-o', '-', '-'], {
		input: xml
	});
}

function freshOutDir(root, version) {
	const outDir = join(root, version);
	rmSync(outDir, { recursive: true, force: true });
	mkdirSync(outDir, { recursive: true });
	return outDir;
}

// 画面は1回だけ作り、両方の CPU 向けの実行ファイルに埋め込む (→ docs/distribution.md「バージョン・アイコンの埋め込み」)
function buildUniversalBinary(outDir) {
	const installed = read('rustup', ['target', 'list', '--installed']).split('\n');
	const missing = RUST_TARGETS.filter((target) => !installed.includes(target));
	if (missing.length > 0) {
		run('rustup', ['target', 'add', ...missing]);
	}
	// 動かせる最も古い macOS を Info.plist の LSMinimumSystemVersion と揃える (C で書かれた依存のビルドにも効く)。
	// 時間のかかるビルドの前に読み、読めなければすぐ止める
	const minimum = plistValue(readFileSync(INFO_PLIST), 'LSMinimumSystemVersion');
	run('just', ['frontend-build']);
	const env = { ...process.env, MACOSX_DEPLOYMENT_TARGET: minimum };
	for (const target of RUST_TARGETS) {
		run('cargo', ['build', '--release', '--bin', EXECUTABLE, '--target', target], { env });
	}
	const universal = join(outDir, EXECUTABLE);
	run('lipo', [
		'-create',
		...RUST_TARGETS.map((target) => join('target', target, 'release', EXECUTABLE)),
		'-output',
		universal
	]);
	const archs = read('lipo', ['-archs', universal]).split(' ');
	if (!archs.includes('x86_64') || !archs.includes('arm64')) {
		fail(`ユニバーサル版になっていません (${archs.join(' ')})`);
	}
	return universal;
}

// 別の App ID・チーム・OS のプロファイルだと、上げた後に断られるので、ビルドの前に確かめる。
// developer.apple.com では iPhone 用の「App Store Connect」と Mac 用の「Mac App Store Connect」が並び、取り違えやすい
function checkProfile(profile) {
	const plist = execFileSync('security', ['cms', '-D', '-i', profile]);
	const value = (keyPath) => plistValue(plist, keyPath);
	const platform = value('Platform.0');
	if (platform !== 'OSX') {
		fail(
			`プロビジョニングプロファイルが ${platform} 用です (Mac App Store Connect のものが要ります)`
		);
	}
	// 期限が切れたプロファイルは上げた後に断られる。作り直し方は docs/distribution.md「Mac の配るバージョン」
	const expires = new Date(value('ExpirationDate'));
	if (!(expires > new Date())) {
		fail(`プロビジョニングプロファイルの期限が切れています (${value('ExpirationDate')})`);
	}
	const appId = value('Entitlements.com\\.apple\\.application-identifier');
	if (appId !== `${TEAM_ID}.${BUNDLE_ID}`) {
		fail(
			`プロビジョニングプロファイルの App ID が ${appId} です (${TEAM_ID}.${BUNDLE_ID} のものが要ります)`
		);
	}
}

// upload: false は上げずに pkg までを作る (作り方を変えたときに試す)
async function buildAppStore({ upload }) {
	const credentials = upload ? readCredentials() : undefined;
	const version = readVersion();
	const build = releaseBuildNumber();
	const signing = identity(['Apple Distribution'], 'codesigning');
	// Mac Installer Distribution は、キーチェーンでは古い名前で出ることがある
	const installer = identity(['Mac Installer Distribution', '3rd Party Mac Developer Installer']);
	const profile = process.env.APPLE_PROVISIONING_PROFILE;
	if (!profile || !existsSync(profile)) {
		fail(
			'APPLE_PROVISIONING_PROFILE に、Mac App Store Connect のプロビジョニングプロファイルのパスを入れてください'
		);
	}
	checkProfile(profile);
	checkSource({ requireReleaseBranch: upload, version });
	const outDir = freshOutDir(APP_STORE_OUT_ROOT, version);
	const app = join(outDir, 'WebLAV.app');
	await assembleApp({
		binary: buildUniversalBinary(outDir),
		appDir: app,
		version,
		build
	});

	// プロファイルと結ぶ権限は、プロファイルを埋め込まない版 (just bundle-mac・Developer ID) に付けると起動できないので、
	// Store の版のときだけ、ほかの版と同じ権限に足して使う
	const entitlements = resolve(outDir, 'Entitlements.plist');
	copyFileSync(ENTITLEMENTS, entitlements);
	// 鍵の名前に「.」を含むので、「:」で階層を区切る PlistBuddy で足す
	run('/usr/libexec/PlistBuddy', [
		'-c',
		`Add :com.apple.application-identifier string ${TEAM_ID}.${BUNDLE_ID}`,
		'-c',
		`Add :com.apple.developer.team-identifier string ${TEAM_ID}`,
		entitlements
	]);
	copyFileSync(profile, join(app, 'Contents/embedded.provisionprofile'));
	run('codesign', ['--force', '--sign', signing, '--entitlements', entitlements, app]);
	rmSync(entitlements);
	rmSync(join(outDir, EXECUTABLE));

	// 署名に入った権限を、鍵の有無だけでなく値まで見る。サンドボックスが外れた版は App Store Connect に断られる
	const signed = read('codesign', ['-d', '--entitlements', '-', '--xml', app]);
	const entitlement = (key) => plistValue(signed, key.replaceAll('.', '\\.'));
	const expected = {
		'com.apple.security.app-sandbox': 'true',
		'com.apple.application-identifier': `${TEAM_ID}.${BUNDLE_ID}`,
		'com.apple.developer.team-identifier': TEAM_ID
	};
	for (const [key, value] of Object.entries(expected)) {
		let actual;
		try {
			actual = entitlement(key);
		} catch {
			actual = '(無い)';
		}
		if (actual !== value) {
			fail(`App Store 向けの権限で署名されていません (${key} が ${actual})`);
		}
	}
	run('codesign', ['--verify', '--strict', '--deep', app]);

	const pkg = join(outDir, `WebLAV_${version}_${build}_universal.pkg`);
	run('xcrun', ['productbuild', '--sign', installer, '--component', app, '/Applications', pkg]);
	// FIX: /usr/sbin が PATH に無い端末でも実行できるようにする
	run('/usr/sbin/pkgutil', ['--check-signature', pkg]);
	if (!credentials) {
		console.log(`\n${pkg} に置きました (上げていません)。`);
		return;
	}

	run(
		'xcrun',
		[
			'altool',
			'--upload-app',
			'-f',
			pkg,
			'-t',
			'macos',
			'-u',
			credentials.appleId,
			'-p',
			'@env:APPLE_PASSWORD'
		],
		{ env: { ...process.env, APPLE_PASSWORD: credentials.password } }
	);
	console.log(
		`\n${pkg} (版 ${version}・ビルド ${build}) を App Store Connect に上げました。処理が済むと TestFlight に出ます。`
	);
}

async function buildDeveloperId() {
	const { appleId, password } = readCredentials();
	const version = readVersion();
	const build = releaseBuildNumber();
	const signing = identity(['Developer ID Application'], 'codesigning');
	checkSource({ requireReleaseBranch: true, version });
	const outDir = freshOutDir(DEVELOPER_ID_OUT_ROOT, version);
	const app = join(outDir, 'WebLAV.app');
	await assembleApp({
		binary: buildUniversalBinary(outDir),
		appDir: app,
		version,
		build
	});

	// 公証は hardened runtime と時刻の印を求める
	run('codesign', [
		'--force',
		'--options',
		'runtime',
		'--timestamp',
		'--sign',
		signing,
		'--entitlements',
		ENTITLEMENTS,
		app
	]);
	// 開いた DMG の中で、アプリを「アプリケーション」へ引いて入れられるようにする (DMG で配るときの一般的な形)
	const staging = join(outDir, 'dmg');
	mkdirSync(staging);
	run('ditto', [app, join(staging, 'WebLAV.app')]);
	symlinkSync('/Applications', join(staging, 'Applications'));
	const dmg = join(outDir, `WebLAV_${version}_universal.dmg`);
	run('hdiutil', [
		'create',
		'-volname',
		'WebLAV',
		'-srcfolder',
		staging,
		'-ov',
		'-format',
		'UDZO',
		dmg
	]);
	run('codesign', ['--force', '--timestamp', '--sign', signing, dmg]);
	run(
		'xcrun',
		[
			'notarytool',
			'submit',
			dmg,
			'--apple-id',
			appleId,
			'--team-id',
			TEAM_ID,
			'--password',
			password,
			'--wait'
		],
		{ stdio: 'inherit' }
	);
	run('xcrun', ['stapler', 'staple', dmg]);
	// 公証の結果が綴じてあり、Gatekeeper が通すことを確かめる
	run('xcrun', ['stapler', 'validate', dmg]);
	// FIX: pkgutil と同じく /usr/sbin が PATH に無い端末でも実行できるようにする
	run('/usr/sbin/spctl', [
		'--assess',
		'--type',
		'open',
		'--context',
		'context:primary-signature',
		'--verbose=2',
		dmg
	]);
	for (const path of [app, staging, join(outDir, EXECUTABLE)]) {
		rmSync(path, { recursive: true, force: true });
	}
	console.log(`\n${dmg} に置きました。`);
}

// 打ち間違えた引数を黙って捨てると、試すつもりで上げてしまうので止める
let options;
try {
	({ values: options } = parseArgs({
		options: {
			'app-store': { type: 'boolean' },
			'no-upload': { type: 'boolean' },
			'store-credentials': { type: 'boolean' }
		},
		strict: true
	}));
} catch (error) {
	fail(error.message);
}
if (options['store-credentials'] && (options['app-store'] || options['no-upload'])) {
	fail('--store-credentials はほかのオプションと一緒に使えません');
}
if (options['no-upload'] && !options['app-store']) {
	fail('--no-upload は --app-store と一緒に使います');
}
if (options['store-credentials']) {
	await storeCredentials();
} else if (options['app-store']) {
	await buildAppStore({ upload: !options['no-upload'] });
} else {
	await buildDeveloperId();
}
