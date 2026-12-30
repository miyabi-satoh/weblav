import { paraglideVitePlugin } from '@inlang/paraglide-js';
import tailwindcss from '@tailwindcss/vite';
import { configDefaults, defineConfig } from 'vitest/config';
import { playwright } from '@vitest/browser-playwright';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { pdfjsAssets } from './scripts/pdfjs-assets.ts';
import { thirdPartyLicenses } from './scripts/third-party-licenses.ts';
import { machineName } from './scripts/machine-name.ts';
import { flakyAnnotations } from './scripts/vitest-flaky-annotations.ts';

/**
 * vitest が同時に開くページの数を、機械ごとに測って決めたもの (→ DEVELOPMENT.md「vitest の並列の数」)。表に無い機械は vitest の既定。
 * ADR: 既定 (論理 CPU の数 - 1) は Nano では多すぎ、全体が遅くなるうえに、混んでいるときはページが数秒止まる。
 * 最初のクリックに10秒を超えてかかることもあり、actionTimeout (10秒) に届いて時々落ちた。
 */
const MEASURED_TEST_WORKERS = new Map([['x1-nano-g1', 2]]);

export default defineConfig({
	plugins: [
		tailwindcss(),
		thirdPartyLicenses(),
		pdfjsAssets(),
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			adapter: adapter({ fallback: 'index.html' })
		}),

		paraglideVitePlugin({
			project: './project.inlang',
			outdir: './src/lib/paraglide',
			emitTsDeclarations: true,
			// 表示言語の決まり方は → docs/ui.md「UI 全般」。
			// `globalVariable` (既定の strategy に入っている) は落とす。cookie が先にあるので
			// 読まれる場面が無く、保存と表示の追随は cookie と `setLocale` のリロードで足りる。
			strategy: ['cookie', 'preferredLanguage', 'baseLocale'],
			cookieName: 'WEBLAV_LOCALE'
		})
	],
	server: {
		// `pnpm run dev` 時、/api への呼び出しは weblav.exe の axum サーバー(固定ポート)へ委譲する。
		proxy: {
			'/api': 'http://127.0.0.1:8370',
			'/sites': 'http://127.0.0.1:8370',
			'/site-files': 'http://127.0.0.1:8370'
		}
	},
	test: {
		// expect.poll と expect.element は、クリックなどの操作 (actionTimeout) と同じ10秒まで待つ。
		// ADR: 既定の1秒では、混んでいるときに時々落ちる。部品の最初の読み込みが1秒を超えることや、
		// 待っている間にページが止まることがある (Nano で7秒の記録がある)。
		expect: { requireAssertions: true, poll: { timeout: 10_000 } },
		// 落ちたテストを2回まで流し直す (e2e の Playwright と同じ回数)。機械が詰まって時々落ちるテストで、CI や手元の検査が止まらないようにする。
		// 流し直して通ったテストは flakyAnnotations が最後に警告で出すので、埋もれずに直す相手として見える。
		retry: 2,
		maxWorkers: MEASURED_TEST_WORKERS.get(machineName()),
		// 場所を出せば、警告から行へ飛べる。
		includeTaskLocation: true,
		// reporters を書くと既定が置き換わるので、既定 (エージェントでは minimal、GitHub Actions では github-actions も) に足す。
		reporters: [...configDefaults.reporters, flakyAnnotations()],
		projects: [
			{
				extends: './vite.config.ts',
				// FIX: 動的 import だけで読む依存は、テストの途中で初めて見つかって最適化し直され、Vite がテストを読み直して
				// 同じ回の別のテストが立ち上がらずに落ちる (vitest の「Vite unexpectedly reloaded a test」)。先に最適化しておく。
				// FIX: 前の回の最適化の結果が残っていると、Vite は起動時にテストの import をたどり直さない。そのあとに足した依存
				// (新しいアイコンなど) はテストの途中で初めて見つかり、上と同じく最適化し直して読み直す。毎回たどり直して先に最適化する
				// (たどり直す分は、測ると1秒に満たない)。
				optimizeDeps: {
					force: true,
					include: ['@silurus/ooxml/docx', '@silurus/ooxml/pptx', '@silurus/ooxml/xlsx']
				},
				test: {
					name: 'client',
					// 操作 (actionTimeout) と expect.poll の10秒より十分に長くする。テストのほうが先に切れると、
					// 何を待っていたか (要素が隠れている・動いているなど) の記録が出ない。
					testTimeout: 30_000,
					browser: {
						enabled: true,
						// 表示言語はブラウザーの言語で決まるので、実行する PC の言語で結果が変わらないよう固定する。
						provider: playwright({
							contextOptions: { locale: 'ja-JP' },
							actionTimeout: 10_000
						}),
						instances: [{ browser: 'chromium', headless: true }]
					},
					// 落ちた回に、ページが止まっていた時間を残す。
					setupFiles: ['./scripts/vitest-page-stalls.ts'],
					include: ['src/**/*.svelte.{test,spec}.{js,ts}'],
					exclude: ['src/lib/server/**']
				}
			},

			{
				extends: './vite.config.ts',
				test: {
					name: 'server',
					environment: 'node',
					include: ['src/**/*.{test,spec}.{js,ts}'],
					exclude: ['src/**/*.svelte.{test,spec}.{js,ts}']
				}
			}
		]
	}
});
