import { expect, it } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import LicensesPage from './+page.svelte';

it('ライセンスの行を開くとソースへのリンクと本文を表示する', async () => {
	const rust = {
		packages: [
			{
				name: 'example',
				versions: ['1.0'],
				license: 'MIT',
				repository: 'https://example.com/source',
				texts: [0]
			}
		],
		texts: [{ id: 'MIT', name: 'MIT License', text: 'Example license text' }]
	};
	await render(LicensesPage, { params: {}, data: { rust, npm: null } as never });
	await page.getByText('example', { exact: true }).click();
	await expect
		.element(page.getByRole('link', { name: 'https://example.com/source' }))
		.toHaveAttribute('href', 'https://example.com/source');
	await expect.element(page.getByText('Example license text')).toBeVisible();
});
