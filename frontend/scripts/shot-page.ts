// 画面を撮るスクリプト (`just flip-videos` の flip-videos.ts・flip-stories.ts と、`just manual-shots` の manual-shots.ts) が
// 共有する、画面の幅と、ページを開いて描き終わるのを待つ手順。

import type { Browser, BrowserContext, BrowserContextOptions, Page } from 'playwright';

export type ViewportName = 'desktop' | 'tablet' | 'mobile';

export const VIEWPORTS: Record<ViewportName, { width: number; height: number }> = {
	desktop: { width: 1280, height: 800 },
	tablet: { width: 768, height: 1024 },
	mobile: { width: 390, height: 844 }
};

/**
 * 共有のアイコンと QR コードを出させる。使い捨ての backend は 127.0.0.1 で待ち受け、そのままではアイコンごと出ない
 * (→ docs/ui.md「ページの共有」) ので、他の端末から開ける設置と同じ答えを返させる。`mdnsHostname` は画面に出る、この PC の名前。
 */
export async function mockConnectionInfo(
	target: Page | BrowserContext,
	mdnsHostname: string
): Promise<void> {
	await target.route('**/api/v1/connection-info', (route) =>
		route.fulfill({
			json: {
				mdnsHostname,
				onAllInterfaces: true,
				port: 8370,
				previousPorts: [],
				lanAddresses: []
			}
		})
	);
}

/**
 * 画面の表示言語を `lang` に固定したブラウザーの状態を作る。日時の書式はブラウザーの言語に従うので、`options.locale` も
 * 合わせて渡す。
 * どちらも渡すのは、実行する PC の言語で写る画面が変わらないようにするため (→ docs/ui.md「UI 全般」)。表示言語は
 * Cookie で決まり (→ vite.config.ts の strategy)、無ければブラウザーの言語になる。
 */
export async function newLocalizedContext(
	browser: Browser,
	lang: string,
	options: BrowserContextOptions & { baseURL: string; locale: string }
): Promise<BrowserContext> {
	const context = await browser.newContext(options);
	await context.addCookies([{ name: 'WEBLAV_LOCALE', value: lang, url: options.baseURL }]);
	return context;
}

/**
 * ナビゲーション直後、他に待つべき要素操作が無いときの「落ち着き待ち」。
 * `waitUntil: 'networkidle'` は不安定なテストの原因になるとして公式に非推奨
 * (playwright-core `types.d.ts` "DISCOURAGED")なので使わない。かわりに、全ページ
 * 共通のヘッダー(既知要素)の描画とフォント読み込み完了を待つ。個々のページの
 * データはSvelteKitの`load()`がコンポーネントの描画前に解決している(→各+page.ts)
 * ため、ヘッダーが描画された時点でページ本体のデータも揃っている。
 */
export async function waitForPageReady(page: Page): Promise<void> {
	await page.getByRole('link', { name: 'WebLAV' }).waitFor({ timeout: 5000 });
	await page.evaluate(() => document.fonts.ready);
}

/** 画面を開き、共通の描画完了まで待つ (→ `waitForPageReady`)。 */
export async function gotoReady(page: Page, url: string): Promise<void> {
	await page.goto(url);
	await waitForPageReady(page);
}

/**
 * 一覧の縮小画像が出そろうのを待つ。
 * `timeout` を渡さなければ、ページの既定の待ち時間に従う (flip-stories.ts は1手の待ちに任せる)。
 */
export async function waitForThumbnails(
	page: Page,
	{ timeout }: { timeout?: number } = {}
): Promise<void> {
	await page.waitForFunction(
		() => {
			const thumbnails = [
				...document.querySelectorAll<HTMLImageElement>('img[data-thumbnail-for]')
			];
			return (
				thumbnails.length > 0 && thumbnails.every((img) => img.complete && img.naturalWidth > 0)
			);
		},
		null,
		{ timeout }
	);
}
