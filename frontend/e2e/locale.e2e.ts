// 初回の表示言語はブラウザーの言語設定で決まる (→ docs/ui.md「UI 全般」)。翻訳の無い言語のブラウザーで確かめる。
// 部品のテストのブラウザーは言語が1つに決まっているので、ここで見る。
import { expect, test } from './fixtures';

test.use({ locale: 'de-DE' });

test('翻訳の無い言語のブラウザーでは英語で出し、訳のある言語のブラウザーではその言語で出す', async ({
	page,
	otherBrowser,
	baseURL
}) => {
	await page.goto('/');
	await expect(page.locator('html')).toHaveAttribute('lang', 'en');
	await expect(page.getByRole('link', { name: 'Log in' })).toBeVisible();

	// 英語が既定だから英語になったのではなく、ブラウザーの言語を見ていることを、訳のある言語と比べて確かめる。
	const japanese = await otherBrowser(baseURL!, { locale: 'ja-JP' });
	await japanese.page.goto('/');
	await expect(japanese.page.locator('html')).toHaveAttribute('lang', 'ja');
	await expect(japanese.page.getByRole('link', { name: 'ログイン', exact: true })).toBeVisible();
});
