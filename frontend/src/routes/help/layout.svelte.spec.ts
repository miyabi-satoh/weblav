import { createRawSnippet } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import HelpLayout from './+layout.svelte';
import '../layout.css';

const { afterNavigate } = vi.hoisted(() => ({ afterNavigate: vi.fn() }));
vi.mock('$app/navigation', () => ({ afterNavigate }));
vi.mock('$app/state', () => ({ page: { params: { slug: 'setup' } } }));
const children = createRawSnippet(() => ({ render: () => '<p>本文</p>' }));
let originalViewport: { width: number; height: number } | undefined;
afterEach(async () => {
	if (originalViewport) await page.viewport(originalViewport.width, originalViewport.height);
	originalViewport = undefined;
	afterNavigate.mockReset();
});

it('スマートフォン幅では目次をたたみ開いた後は移動で閉じる', async () => {
	originalViewport = { width: window.innerWidth, height: window.innerHeight };
	await page.viewport(390, 844);
	await render(HelpLayout, {
		params: {},
		data: { pages: [{ slug: 'setup', title: '設置する', locale: 'ja' }] } as never,
		children
	});
	const toggle = page.getByRole('button', { name: '目次' });
	await expect.element(toggle).toHaveAttribute('aria-expanded', 'false');
	await expect
		.element(page.elementLocator(document.getElementById('help-toc') as HTMLElement))
		.not.toBeVisible();
	await toggle.click();
	await expect.element(page.getByRole('link', { name: '設置する' })).toBeVisible();
	afterNavigate.mock.calls[0][0]();
	await expect.element(toggle).toHaveAttribute('aria-expanded', 'false');
});
