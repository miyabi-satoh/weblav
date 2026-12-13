import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import BrowseLayoutToggle from './browse-layout-toggle.svelte';
import { browseLayout } from '#lib/browse-layout.svelte.ts';

afterEach(() => {
	browseLayout.value = 'list';
	localStorage.removeItem('weblav:browse-layout');
});

it('タイルを選ぶと別の一覧に反映し再読み込み後も復元する', async () => {
	await render(BrowseLayoutToggle);
	await page.getByRole('radio', { name: 'タイル' }).click();
	expect(browseLayout.tile).toBe(true);
	await render(BrowseLayoutToggle);
	await expect.element(page.getByRole('radio', { name: 'タイル' }).nth(1)).toBeChecked();
	expect(localStorage.getItem('weblav:browse-layout')).toBe('tile');
	vi.resetModules();
	const restored = await import('#lib/browse-layout.svelte.ts');
	expect(restored.browseLayout.tile).toBe(true);
});
