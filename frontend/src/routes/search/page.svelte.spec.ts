import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import SearchPage from './+page.svelte';

const { goto } = vi.hoisted(() => ({ goto: vi.fn() }));
vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/search?within=3') } }));

it('閲覧ページから開くとその中を選び全体へ切り替えられる', async () => {
	await render(SearchPage, {
		params: {},
		data: {
			q: '',
			scope: { within: '3' },
			scopeTitle: '教材',
			all: false,
			result: null,
			failed: false
		} as never
	});
	await expect.element(page.getByRole('radio', { name: /「\s*教材\s*」内/ })).toBeChecked();
	await page.getByRole('radio', { name: 'すべての場所' }).click();
	await expect.poll(() => goto.mock.calls.length).toBe(1);
	expect(new URL(goto.mock.calls[0][0], 'http://localhost').searchParams.get('all')).toBe('1');
});
