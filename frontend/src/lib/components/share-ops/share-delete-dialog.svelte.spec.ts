import { afterEach, describe, expect, it, vi } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareDeleteDialog from './share-delete-dialog.svelte';
import { failure, ok } from '#lib/spec-support.ts';

const { post, track } = vi.hoisted(() => ({ post: vi.fn(), track: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
vi.mock('#lib/share-jobs.svelte.ts', async (original) => ({
	...(await original<typeof import('#lib/share-jobs.svelte.ts')>()),
	shareJobs: { track }
}));

const targets = [{ name: '英検', path: '教材/英検', isDir: true, listed: true }];

describe('ShareDeleteDialog', () => {
	afterEach(() => {
		post.mockReset();
		track.mockReset();
	});

	it('warns that deleting cannot be undone where there is no trash and lists contents that stop opening', async () => {
		post.mockResolvedValueOnce(
			ok({ trash: false, listed: [{ contentId: 7, title: '英検の音声' }] })
		);
		post.mockResolvedValueOnce(ok({ jobId: 'j1' }, 202));
		const ondone = vi.fn();
		await render(ShareDeleteDialog, { props: { targets, shareId: 2, ondone } });

		await expect.element(page.getByText('元に戻せません', { exact: false })).toBeVisible();
		await expect.element(page.getByText('英検の音声')).toBeVisible();

		await userEvent.click(page.getByRole('button', { name: '削除' }));
		await expect.poll(() => track.mock.calls.length).toBe(1);
		expect(post).toHaveBeenLastCalledWith('/api/v1/shares/{id}/delete', {
			params: { path: { id: 2 } },
			body: { paths: ['教材/英検'], permanent: true }
		});
		expect(track.mock.calls[0][0]).toBe('j1');
		expect(track.mock.calls[0][3]).toBe(ondone);
	});

	it('sends to the trash where there is one', async () => {
		post.mockResolvedValueOnce(ok({ trash: true, listed: [] }));
		await render(ShareDeleteDialog, { props: { targets, shareId: 2, ondone: () => {} } });

		await expect.element(page.getByText('ごみ箱へ移します', { exact: false })).toBeVisible();
		await expect
			.element(page.getByText('元に戻せません', { exact: false }))
			.not.toBeInTheDocument();
	});

	it('refreshes the list when the target is already gone', async () => {
		post.mockResolvedValue(failure(404, 'not_found'));
		const ondone = vi.fn();
		await render(ShareDeleteDialog, { props: { targets, shareId: 2, ondone } });

		await expect.element(page.getByText('見つかりませんでした', { exact: false })).toBeVisible();
		await expect.poll(() => ondone.mock.calls.length).toBe(1);
		expect(post).toHaveBeenCalledOnce();
	});

	// 一覧を取り直すと、共有の番号も渡し直される。それで確認し直すと、対象が消えているときに取り直しと繰り返しになる。
	it('does not check again when only the share is passed again', async () => {
		post.mockResolvedValue(ok({ trash: true, listed: [] }));
		const screen = await render(ShareDeleteDialog, {
			props: { targets, shareId: 2, ondone: () => {} }
		});
		await expect.element(page.getByText('ごみ箱へ移します', { exact: false })).toBeVisible();

		await screen.rerender({ shareId: 3 });
		expect(post).toHaveBeenCalledOnce();
	});

	it('retries in the share it deleted from even after moving to another share', async () => {
		const { promise, resolve: answer } = Promise.withResolvers<unknown>();
		post.mockResolvedValueOnce(ok({ trash: true, listed: [] })).mockReturnValueOnce(promise);
		const screen = await render(ShareDeleteDialog, {
			props: { targets, shareId: 2, ondone: () => {} }
		});
		await userEvent.click(page.getByRole('button', { name: '削除' }));
		await expect.poll(() => post.mock.calls.length).toBe(2);
		await screen.rerender({ shareId: 3 });
		answer(ok({ jobId: 'j3' }, 202));

		await expect.poll(() => track.mock.calls.length).toBe(1);
		expect(track.mock.calls[0][4]).toMatchObject({ shareId: 2, targets });
	});

	it('keeps its text while it closes', async () => {
		post.mockResolvedValueOnce(ok({ trash: true, listed: [] }));
		await render(ShareDeleteDialog, { props: { targets, shareId: 2, ondone: () => {} } });
		await expect.element(page.getByText('ごみ箱へ移します', { exact: false })).toBeVisible();

		const texts: string[] = [];
		const observer = new MutationObserver(() => {
			const dialog = document.querySelector('[role="alertdialog"]');
			if (dialog !== null) texts.push(dialog.textContent);
		});
		observer.observe(document.body, { childList: true, subtree: true, characterData: true });
		await userEvent.click(page.getByRole('button', { name: 'キャンセル' }));
		await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
		observer.disconnect();
		expect(texts.filter((text) => text.includes('元に戻せません'))).toEqual([]);
	});

	it('deletes several entries at once', async () => {
		post.mockResolvedValueOnce(ok({ trash: true, listed: [] }));
		post.mockResolvedValueOnce(ok({ jobId: 'j2' }, 202));
		const onstarted = vi.fn();
		const memo = { name: 'memo.txt', path: '教材/memo.txt', isDir: false, listed: false };
		await render(ShareDeleteDialog, {
			props: { targets: [...targets, memo], shareId: 2, onstarted, ondone: () => {} }
		});

		await expect.element(page.getByText('2 件を削除しますか？')).toBeVisible();
		expect(onstarted).not.toHaveBeenCalled();
		await userEvent.click(page.getByRole('button', { name: '削除' }));
		await expect.poll(() => onstarted.mock.calls.length).toBe(1);
		expect(post).toHaveBeenLastCalledWith('/api/v1/shares/{id}/delete', {
			params: { path: { id: 2 } },
			body: { paths: ['教材/英検', '教材/memo.txt'], permanent: false }
		});
		expect(track.mock.calls[0][2]).toEqual({ name: '英検', count: 2 });
	});
});
