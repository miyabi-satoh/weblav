// macOS 版の .app を組み立てる (署名は呼ぶ側が付ける)。手元で常用する版 (scripts/bundle-mac.mjs) と
// 配る版 (scripts/release-mac.mjs) で同じ組み立て方にするため、ここに1つだけ置く。
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import sharp from 'sharp';

export const BUNDLE_ID = 'com.amiiby.weblav';
export const APP_NAME = 'WebLAV';
export const INFO_PLIST = 'installer/macos/Info.plist';
const SVG_PATH = 'assets/icon.svg';
// iconutil が求める名前とサイズ (icon_<size>x<size>[@2x].png)。
const ICON_SIZES = [16, 32, 128, 256, 512];
// assets/icon.svg の viewBox は 32×32。scripts/generate-icon.mjs と同じく density で拡大する。
const densityFor = (size) => Math.round(72 * (size / 32));

/** 実行ファイルの名前。Info.plist の CFBundleExecutable と揃える。 */
export const EXECUTABLE = 'weblav';
export const ENTITLEMENTS = 'installer/macos/weblav.entitlements';

/**
 * 手元で常用する版のビルド番号。build.rs が実行ファイルに入れる値 (→ docs/distribution.md「バージョンとビルド番号」) と
 * 同じ数え方 (コミットの数) にし、Info.plist の CFBundleVersion に入れる。
 */
export function readBuildNumber() {
	return execFileSync('git', ['rev-list', '--count', 'HEAD'], { encoding: 'utf8' }).trim();
}

/**
 * 配る版の CFBundleVersion。作成した時刻 (UTC) を `<年月日>.<時分>` にする (2026-12-14 09:05 なら `20261214.905`)。
 * macOS の App Store Connect は、バージョンをまたいでも、前に上げたものより大きいビルド番号しか受け付けない (TN2420)。
 * コミットの数は、タグから切った release/<バージョン> のブランチでは main で上げた数より小さくなりうるので使わない
 * (→ docs/distribution.md「バージョンとビルド番号」)。
 * ADR: 1つの数にすると 32 ビットに収まらないので、Apple が認める「.」区切り (3つまで・18 字まで) で2つに分ける。
 */
export function releaseBuildNumber(now = new Date()) {
	const date = now.getUTCFullYear() * 10000 + (now.getUTCMonth() + 1) * 100 + now.getUTCDate();
	const time = now.getUTCHours() * 100 + now.getUTCMinutes();
	return `${date}.${time}`;
}

async function writeIcns(path, workDir) {
	const iconset = join(workDir, 'weblav.iconset');
	rmSync(iconset, { recursive: true, force: true });
	mkdirSync(iconset, { recursive: true });
	const svg = readFileSync(SVG_PATH);
	for (const size of ICON_SIZES) {
		for (const scale of [1, 2]) {
			const px = size * scale;
			const name = `icon_${size}x${size}${scale === 2 ? '@2x' : ''}.png`;
			await sharp(svg, { density: densityFor(px) })
				.resize(px, px)
				.png()
				.toFile(join(iconset, name));
		}
	}
	execFileSync('iconutil', ['-c', 'icns', iconset, '-o', path]);
	rmSync(iconset, { recursive: true, force: true });
}

/** `binary` を実行ファイルにした `appDir` (…/WebLAV.app) を作り直す。 */
export async function assembleApp({
	binary,
	appDir,
	version,
	build,
	identifier = BUNDLE_ID,
	name = APP_NAME
}) {
	rmSync(appDir, { recursive: true, force: true });
	const macos = join(appDir, 'Contents/MacOS');
	const resources = join(appDir, 'Contents/Resources');
	mkdirSync(macos, { recursive: true });
	mkdirSync(resources, { recursive: true });

	cpSync(binary, join(macos, EXECUTABLE));
	const plist = readFileSync(INFO_PLIST, 'utf8')
		.replaceAll('{{IDENTIFIER}}', identifier)
		.replaceAll('{{NAME}}', name)
		.replaceAll('{{VERSION}}', version)
		.replaceAll('{{BUILD}}', build);
	writeFileSync(join(appDir, 'Contents/Info.plist'), plist);
	await writeIcns(join(resources, 'weblav.icns'), join(appDir, '..'));
}
