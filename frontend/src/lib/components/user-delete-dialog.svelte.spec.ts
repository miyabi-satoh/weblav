import { expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import UserDeleteDialog from './user-delete-dialog.svelte';

it('削除後に非表示で残る作成者のみの件数を知らせる', async () => {
	await render(UserDeleteDialog, {
		user: { id: 2, username: 'alice', privateContentCount: 3 } as never,
		ondeleted: vi.fn()
	});
	await expect.element(page.getByRole('alertdialog')).toBeVisible();
	expect(page.getByRole('alertdialog').element().textContent).toMatch(
		/作成者のみ.*3\s*件.*非表示/s
	);
});
