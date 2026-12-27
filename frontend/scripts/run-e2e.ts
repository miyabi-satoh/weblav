// `just e2e-local` (→ `just ci`・CI) から呼ばれる。Playwright の E2E を3つのブラウザーで流す。
//
// backend はテスト1本ごとに e2e/fixtures.ts が使い捨てで起動するので (一時 WEBLAV_HOME・空きポート)、開発用 DB は使わない。
// ここでは、その backend の実行ファイル (`target/debug/weblav-service`、`just e2e-local` が作る) があるかを先に確かめる。
// 無いまま流すと、どのテストも起動の失敗で落ち、原因が分かりにくいため。
// `pnpm run test:e2e` を使わないのは、あちらが毎回 `playwright install` (全ブラウザー) を走らせるため。
// ブラウザーは前もって入れておく (手元では `just install`、CI では workflow の手順で chromium・webkit・firefox だけを入れる)。
//
// このスクリプトに渡した引数は、`playwright test` にそのまま渡す (`--grep` やファイルで絞る・`--project` で選ぶなど。
// ワーカーの数は `E2E_WORKERS` で変える)。Windows では shell を通すので、空白や記号を含む引数は渡せない。

import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import os from 'node:os';
import { webkit } from '@playwright/test';
import { BIN_PATH } from './backend-process.ts';

const IS_WINDOWS = process.platform === 'win32';

if (!existsSync(BIN_PATH)) {
	console.error(`${BIN_PATH} がありません。先に \`cargo build --bin weblav-service\` で作る。`);
	process.exit(1);
}

/**
 * WebKit を、このマシンに無いライブラリのせいで起動できないか。Playwright の WebKit は Ubuntu などのライブラリを求め、
 * Arch Linux では起動しない。ほかの理由 (ブラウザーを入れていないなど) で起動できないときは、外さずにテストを落とす。
 */
async function webkitLacksLibraries(): Promise<boolean> {
	if (process.platform !== 'linux') return false;
	try {
		await (await webkit.launch()).close();
		return false;
	} catch (error) {
		return /Host system is missing dependencies|error while loading shared libraries/.test(
			String(error)
		);
	}
}

const userArgs = process.argv.slice(2);
// ADR: CI では外さない。どのブラウザーも通るかを最後に見る所なので、起動できなければ落とす。
// `--project` で選んだときも、選んだとおりに流す。
const skipsWebkit =
	!process.env.CI &&
	!userArgs.some((arg) => /^--project(=|$)/.test(arg)) &&
	(await webkitLacksLibraries());
const projects = skipsWebkit ? ['--project=e2e', '--project=firefox'] : [];

const args = ['exec', 'playwright', 'test', ...projects, ...userArgs];
// Windows の pnpm は pnpm.cmd なので、shell を通さないと解決できない。shell を通すときに
// 引数を配列で渡すと Node が DEP0190 で警告するので、1本のコマンドにする。
const child = IS_WINDOWS
	? spawn(`pnpm ${args.join(' ')}`, { stdio: 'inherit', shell: true })
	: spawn('pnpm', args, { stdio: 'inherit' });

// 端末の Ctrl-C は、同じプロセスグループの Playwright にも届く。Playwright が backend を止めて片付けるのを待ってから終わる。
process.on('SIGINT', () => {});
// SIGTERM (CI の取り消しなど) はこのプロセスにだけ届くことがあるので、Playwright へ渡してから、その終わりを待つ。
process.on('SIGTERM', () => {
	child.kill('SIGTERM');
});
child.on('error', (err) => {
	console.error(err);
	process.exitCode = 1;
});
child.on('exit', (code, signal) => {
	if (signal) console.error(`playwright が ${signal} で終わりました`);
	if (skipsWebkit)
		console.warn(
			'⚠ WebKit は流していない (このマシンに、Playwright の WebKit が求めるライブラリが無い)。PR の CI で見る。'
		);
	process.exitCode = code ?? 128 + (os.constants.signals[signal as NodeJS.Signals] ?? 0);
});
