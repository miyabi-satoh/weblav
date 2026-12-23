import os from 'node:os';
import path from 'node:path';
import { defineConfig, devices } from '@playwright/test';

// e2e は SvelteKit の SPA のビルド単体ではなく、backend (/api/v1) 込みの weblav に当てる。
// backend はテスト1本ごとに e2e/fixtures.ts が起動する (`target/debug/weblav-service` を `just e2e-local` が作る)。

/**
 * 機械と対象ごとに測って決めたワーカーの数。機械のキーは CI なら `ci`、それ以外はホスト名 (最初の `.` より前を小文字にしたもの。
 * macOS ではネットワークによって `.local` などが付くため)。
 * ADR: 機械の大きさから数を出す式は、1台で測った係数がほかの機械に合わない (4 vCPU の CI で 1 になった) ので、
 * 測った数だけを書く。ランナーの既定 (論理 CPU の半分) はメモリを見ず、ほかのセッションも動く機械ではメモリが尽きて、
 * まとめて時間切れで落ちることがあるため。
 * 測った表と決め方は DEVELOPMENT.md「e2e の並列の数」。表に無い機械は、測ったどの機械でも崩れなかった 2 で流し、
 * そこで初めて流すときか、時間切れ・flaky・遅くなるのが出たときに測って足す。
 * 対象は手元 (`local`) だけ。e2e はどれもテストごとに起動する使い捨ての backend に当て、デプロイ先は無い。
 */
const MEASURED_WORKERS = new Map<string, { local?: number }>([
	['aero-13be', { local: 4 }],
	['x1-nano-g1', { local: 2 }],
	['ci', { local: 2 }]
]);

/** 表に無い機械の数。ADR: ランナーの既定 (論理 CPU の半分) は、Aero では使えるメモリが尽きかけた 8 になるので使わない。 */
const UNMEASURED_WORKERS = 2;

/** その回だけ変えるときは `E2E_WORKERS=<数>` (測るときなど)。 */
function e2eWorkers(): number {
	const override = process.env.E2E_WORKERS;
	if (override !== undefined && override !== '') {
		if (!/^[1-9]\d*$/.test(override)) {
			throw new Error(`E2E_WORKERS は 1 以上の整数で指定する: ${override}`);
		}
		return Number(override);
	}
	const machine = process.env.CI ? 'ci' : os.hostname().split('.')[0].toLowerCase();
	return MEASURED_WORKERS.get(machine)?.local ?? UNMEASURED_WORKERS;
}

/**
 * FIX: macOS 27 は、ターミナルから起動した Firefox に `~/Library/Application Support/Firefox` を読ませず、
 * Playwright の Firefox が「Could not find profile folder.」で起動しない (Playwright 1.66.1 でも同じ。
 * https://github.com/microsoft/playwright/issues/42768)。アプリのデータの置き場を一時フォルダーに変える。
 */
function firefoxEnv(): Record<string, string | undefined> | undefined {
	if (process.platform !== 'darwin') return undefined;
	const dir = path.join(os.tmpdir(), 'weblav-e2e-firefox');
	return {
		...process.env,
		MOZ_APP_DATA: path.join(dir, 'app-data'),
		MOZ_LOCAL_APP_DATA: path.join(dir, 'local-app-data')
	};
}

export default defineConfig({
	testDir: 'e2e',
	testMatch: '**/*.e2e.ts',
	workers: e2eWorkers(),
	// テストごとに backend を起動するので、同じファイルのテストも並べて流してよい。
	fullyParallel: true,
	// 手元で絞るのに使った test.only を、残したまま CI で流さない。
	forbidOnly: !!process.env.CI,
	// cookie が無ければ表示言語がブラウザーの言語で決まり (→ docs/ui.md「UI 全般」)、日時の書式も
	// それに従うため、実行する PC の言語で結果が変わらないよう固定する。日本語を見るテストは、テストの側で変える。
	// 落ちたときだけ trace を残す。CI で落ちた様子を、手元で再現できなくても後から見られるように。
	// 流し直して通ったテストの落ちた回の trace も残る。
	use: { locale: 'en-US', trace: 'retain-on-failure' },
	// 落ちたテストを、手元でも CI でも2回まで流し直す (Playwright の雛形が CI で使う回数)。機械が詰まって時々落ちるテストで検査を止めない。
	// 流し直して通ったテストは、最後の集計に `N flaky` と出る。
	retries: 2,
	// GitHub Actions では注記にも出す (注記は PR のチェックと `gh run view` に出る)。github の reporter は、
	// 流し直して通ったテストの落ちた回をエラーの注記にし、集計の注記に flaky の数を出す。
	reporter: process.env.GITHUB_ACTIONS ? [['dot'], ['github']] : 'list',
	projects: [
		{ name: 'e2e', use: { ...devices['Desktop Chrome'] } },
		// 見る側の iPhone・iPad の Safari と同じ WebKit で、タッチのある端末として通す。
		// ADR: iPhone の幅にしないのは、管理画面の筋がデスクトップの幅の列やボタンを前提にしていて、
		// 幅の違いは WebKit によらないため。
		{
			name: 'webkit',
			use: {
				...devices['iPad Pro 11'],
				// FIX: Windows では trace の画面の連写 (screenshots) だけを外す。画素が縦横2倍の端末なので、Windows の WebKit では
				// 1コマごとの取り込みが重く、画面を2つ開くテストのクリックや待ちが数秒ずつ延びて、時間切れになるため。
				// 操作ごとの DOM のスナップショットは残る。重いと測ったのは Windows だけなので、CI (Linux) などでは連写を残す。
				...(process.platform === 'win32'
					? { trace: { mode: 'retain-on-failure', screenshots: false } }
					: {})
			}
		},
		// 見る側のパソコンと Android の Firefox と同じ Gecko で通す。Firefox のときだけ当たる CSS (`::-moz-range-*`) もここで通る。
		{
			name: 'firefox',
			// Playwright の Firefox は同じテストに Chromium の2倍ほどかかり、管理画面を通る筋が既定の 30 秒に届くため。
			timeout: 60_000,
			use: {
				...devices['Desktop Firefox'],
				// FIX: Playwright の Firefox には clipboard-read の許可が無いので、クリップボードのテストが写った中身を
				// `navigator.clipboard.readText()` で読めるよう、Firefox の設定で許す (→ e2e/clipboard.e2e.ts)。
				launchOptions: {
					env: firefoxEnv(),
					firefoxUserPrefs: {
						'dom.events.asyncClipboard.readText': true,
						'dom.events.testing.asyncClipboard': true
					}
				}
			}
		}
	]
});
