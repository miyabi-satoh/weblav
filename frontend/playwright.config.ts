import os from 'node:os';
import { defineConfig, devices } from '@playwright/test';
import { ADMIN_STORAGE_STATE } from './e2e/auth';

// e2eはSvelteKitのSPAビルド単体ではなく、backend(/api/v1)込みのweblavに対して行う。
// backendの起動方法は複数ある(release exe・`just dev-backend`・CIでの一時起動など)ため
// ここでは決め打てず、webServerでの自動起動はしない。呼び出し側が起動済みのURLを渡す。
const baseURL = process.env.E2E_BASE_URL;
if (!baseURL) {
	throw new Error(
		'E2E_BASE_URL が未設定です。backendを起動してからそのURLを設定して実行する: ' +
			'E2E_BASE_URL=http://127.0.0.1:8370 E2E_ADMIN_PASSWORD=... pnpm run test:e2e'
	);
}

/**
 * ワーカーの数。メモリ 2400 MiB に1つと、論理 CPU の数の4分の1の、少ないほう。
 * ADR: ランナーの既定 (論理 CPU の半分) はメモリを見ず、同じ機械でほかのセッションも動くとメモリが尽きて、
 * まとめて時間切れで落ちるため、測って決めた。backend も同じ機械で動くので、CPU で先に頭打ちになる。
 * 測った表と決め方は DEVELOPMENT.md「e2e の並列の数」。また詰まりで落ちる・遅くなるようになったら測り直す。
 * その回だけ変えるときは `--workers=<数>` (`node scripts/run-e2e.ts --workers=<数>` でも渡せる)。
 */
const WORKERS = Math.max(
	1,
	Math.min(Math.floor(os.totalmem() / 2 ** 20 / 2400), Math.floor(os.availableParallelism() / 4))
);

export default defineConfig({
	workers: WORKERS,
	// cookie が無ければ表示言語がブラウザーの言語で決まり (→ docs/ui.md「UI 全般」)、日時の書式も
	// それに従うため、実行する PC の言語で結果が変わらないよう固定する。
	// 落ちたときだけ trace を残す。CI で落ちた様子を、手元で再現できなくても後から見られるように。
	// 流し直して通ったテストの落ちた回の trace も残る。
	use: { baseURL, locale: 'en-US', trace: 'retain-on-failure' },
	// 落ちたテストを、手元でも CI でも2回まで流し直す (Playwright の雛形が CI で使う回数)。機械が詰まって時々落ちるテストで検査を止めない。
	// 流し直して通ったテストは、最後の集計に `N flaky` と出る。
	retries: 2,
	// GitHub Actions では注記にも出す (注記は PR のチェックと `gh run view` に出る)。github の reporter は、
	// 流し直して通ったテストの落ちた回をエラーの注記にし、集計の注記に flaky の数を出す。
	reporter: process.env.GITHUB_ACTIONS ? [['dot'], ['github']] : 'list',
	// 管理者ログインをテストごとにUI操作からやり直さない
	// (公式ベストプラクティス、認証状態の使い回し: https://playwright.dev/docs/auth)。
	// setupプロジェクトが一度だけログインしてstorageStateを保存し、e2eプロジェクトはそれを使い回す
	// (未ログイン状態が要るテストはファイル側でstorageStateを空に上書きする、→ anonymous.e2e.ts)。
	projects: [
		{ name: 'setup', testMatch: '**/*.setup.ts' },
		{
			name: 'e2e',
			testMatch: '**/*.e2e.{ts,js}',
			use: { ...devices['Desktop Chrome'], storageState: ADMIN_STORAGE_STATE },
			dependencies: ['setup']
		},
		// 見る側の iPhone・iPad の Safari と同じ WebKit で、タッチのある端末として通す。
		// ADR: iPhone の幅にしないのは、管理画面の多くのテストがデスクトップの幅の列やボタンを前提にしていて、
		// 幅の違いは WebKit によらないため。
		// 最初の管理者を作る・バックアップから戻すテストは backend のデータを丸ごと変えるので、1回だけ (上の e2e で) 流す。
		// 上の e2e が終わってから流す (`scripts/run-e2e.ts` が別々に呼ぶ)。同じ backend のサイト設定などを書き換えるテストが、
		// 複数のブラウザーで同時に走ると取り合うため。dependencies で e2e を待たせないのは、ファイルや --grep で絞っても
		// e2e が全部流れ、e2e が落ちると webkit が流れなくなるため。起動済みのサーバーに直接当てるときも
		// `--project=e2e`・`--project=webkit`・`--project=firefox` を分けて流す (`pnpm run test:e2e` は、前が落ちると後を流さない)。
		{
			name: 'webkit',
			testMatch: '**/*.e2e.{ts,js}',
			testIgnore: ['**/setup.e2e.ts', '**/backup.e2e.ts'],
			use: { ...devices['iPad Pro 11'], storageState: ADMIN_STORAGE_STATE },
			dependencies: ['setup']
		},
		// 見る側のパソコンと Android の Firefox と同じ Gecko で通す。Firefox のときだけ当たる CSS (`::-moz-range-*`) もここで通る。
		// 流し方は上の webkit と同じ (データを丸ごと変えるテストは外し、e2e・webkit の後に別に流す)。
		{
			name: 'firefox',
			testMatch: '**/*.e2e.{ts,js}',
			// Playwright の Firefox は同じテストに Chromium の2倍ほどかかり、管理画面で作って消すテストが既定の 30 秒に届くため。
			timeout: 60_000,
			testIgnore: ['**/setup.e2e.ts', '**/backup.e2e.ts'],
			use: {
				...devices['Desktop Firefox'],
				storageState: ADMIN_STORAGE_STATE,
				// FIX: Playwright の Firefox には clipboard-read の許可が無いので、クリップボードのテストが写った中身を
				// `navigator.clipboard.readText()` で読めるよう、Firefox の設定で許す (→ e2e/clipboard.e2e.ts)。
				launchOptions: {
					firefoxUserPrefs: {
						'dom.events.asyncClipboard.readText': true,
						'dom.events.testing.asyncClipboard': true
					}
				}
			},
			dependencies: ['setup']
		}
	]
});
