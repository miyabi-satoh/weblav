// 初回の表示言語はブラウザーの言語設定で決まる (→ docs/ui.md「UI 全般」)。翻訳の無い言語のブラウザーで確かめる。
// 部品のテストのブラウザーは言語が1つに決まっているので、ここで見る。
import { expect, test } from './fixtures';

test.use({ locale: 'de-DE' });

test('翻訳の無い言語のブラウザーでは、英語で出す', async ({ page }) => {
	await page.goto('/');
	await expect(page.locator('html')).toHaveAttribute('lang', 'en');
	await expect(page.getByRole('link', { name: 'Log in' })).toBeVisible();
});
