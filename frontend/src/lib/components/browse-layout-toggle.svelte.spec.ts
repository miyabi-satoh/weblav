import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import BrowseLayoutToggle from './browse-layout-toggle.svelte';
import { browseLayout } from '#lib/browse-layout.svelte.ts';

afterEach(() => {
	browseLayout.value = 'list';
	localStorage.removeItem('weblav:browse-layout');
});

it('押すたびにリストとタイルを入れ替え、ボタンの名前は押した先の並べ方になる', async () => {
	await render(BrowseLayoutToggle);
	const toTile = page.getByRole('button', { name: 'タイルで表示' });
	await expect.element(toTile).not.toHaveAttribute('aria-pressed');
	await toTile.click();
	expect(browseLayout.tile).toBe(true);
	await page.getByRole('button', { name: 'リストで表示' }).click();
	expect(browseLayout.tile).toBe(false);
	await expect.element(toTile).toBeVisible();
});

it('タイルにすると別の一覧に反映し再読み込み後も復元する', async () => {
	await render(BrowseLayoutToggle);
	await page.getByRole('button', { name: 'タイルで表示' }).click();
	expect(browseLayout.tile).toBe(true);
	await render(BrowseLayoutToggle);
	await expect.element(page.getByRole('button', { name: 'リストで表示' }).nth(1)).toBeVisible();
	expect(localStorage.getItem('weblav:browse-layout')).toBe('tile');
	vi.resetModules();
	const restored = await import('#lib/browse-layout.svelte.ts');
	expect(restored.browseLayout.tile).toBe(true);
});
