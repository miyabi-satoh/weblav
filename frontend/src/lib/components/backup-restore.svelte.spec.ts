import { expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import { failure, ok } from '#lib/spec-support.ts';
import BackupRestore from './backup-restore.svelte';

it('ライブラリの読み込み中に断られたら、待てば復元できることを伝える', async () => {
	const onrestored = vi.fn();
	const { container } = await render(BackupRestore, {
		stage: async () => ok({ id: 'a', createdAt: 1_798_000_000, appVersion: '1.1.0' }),
		restore: async () => failure(409, 'conflict'),
		onrestored
	});
	const input = container.querySelector('input[type="file"]') as HTMLInputElement;
	await userEvent.upload(page.elementLocator(input), new File(['zip'], 'backup.zip'));
	await page.getByRole('button', { name: '復元' }).click();
	await expect
		.element(
			page.getByText('ライブラリのファイルを読み込んでいるため、復元できません。', { exact: false })
		)
		.toBeVisible();
	expect(onrestored).not.toHaveBeenCalled();
});
