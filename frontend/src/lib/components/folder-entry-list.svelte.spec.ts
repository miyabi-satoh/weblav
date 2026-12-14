import { expect, it } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import FolderEntryList from './folder-entry-list.svelte';

it('ビューアーのないファイルの行は新しいタブで開く', async () => {
	await render(FolderEntryList, {
		rows: [
			{
				source: { kind: 'content', id: 1 },
				path: 'old.doc',
				entry: {
					name: 'old.doc',
					isDir: false,
					isText: false,
					size: 1,
					modifiedAt: null,
					image: null,
					thumbnail: false
				}
			}
		] as never,
		dirHref: () => '',
		linksHref: () => undefined
	});
	await expect
		.element(page.getByRole('link', { name: /old.doc/ }))
		.toHaveAttribute('target', '_blank');
});
