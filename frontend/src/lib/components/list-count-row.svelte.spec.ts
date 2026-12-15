import { expect, it } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ListCountRow from './list-count-row.svelte';

it('shows the total and the filtered count, including zero', async () => {
	const view = await render(ListCountRow, { total: 12 });
	await expect.element(page.getByText('12 件')).toBeVisible();
	await view.rerender({ total: 12, shown: 0 });
	await expect.element(page.getByText('0 / 12 件')).toBeVisible();
});
