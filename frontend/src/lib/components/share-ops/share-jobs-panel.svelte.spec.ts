import { afterEach, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import ShareJobsPanel from './share-jobs-panel.svelte';
import { shareJobs } from '#lib/share-jobs.svelte.ts';
import { failure, ok } from '#lib/spec-support.ts';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { POST: post } }));
vi.mock('$app/navigation', () => ({ refreshAll: vi.fn() }));

afterEach(() => post.mockReset());

it('offers permanent deletion for what is left of a job rejected by the trash', async () => {
	post.mockResolvedValueOnce(ok({ trash: true, listed: [] }));
	post.mockResolvedValueOnce(ok({ jobId: 'retry' }));
	await render(ShareJobsPanel, { props: { userId: undefined, bottomOffset: 0 } });
	shareJobs.onfinish?.({
		job: {
			id: 'j1',
			op: 'delete',
			state: 'failed',
			error: 'trash_unavailable',
			doneItems: 1,
			totalItems: 2,
			doneBytes: 0,
			totalBytes: 0,
			skipped: 0
		},
		deleteRetry: {
			shareId: 2,
			targets: [
				{ name: 'もう消えた.txt', path: '教材/もう消えた.txt', isDir: false, listed: false },
				{ name: '英検', path: '教材/英検', isDir: true, listed: false }
			],
			ondone: () => {}
		}
	});
	await expect.element(page.getByText('元に戻せません', { exact: false })).toBeVisible();
	await page.getByRole('button', { name: '削除' }).click();
	await expect.poll(() => post.mock.calls.length).toBe(2);
	expect(post).toHaveBeenLastCalledWith('/api/v1/shares/{id}/delete', {
		params: { path: { id: 2 } },
		body: { paths: ['教材/英検'], permanent: true }
	});
});

it('shows every failure in turn, naming what failed', async () => {
	await render(ShareJobsPanel, { props: { userId: undefined, bottomOffset: 0 } });
	const failed = {
		id: 'j3',
		op: 'copy' as const,
		state: 'failed' as const,
		error: 'insufficient_storage' as const,
		doneItems: 0,
		totalItems: 1,
		doneBytes: 0,
		totalBytes: 0,
		skipped: 0
	};
	shareJobs.onfinish?.({ job: failed, subject: { name: '英検', count: 1 } });
	shareJobs.onfinish?.({
		job: { ...failed, id: 'j4', op: 'move' },
		subject: { name: '数検', count: 1 }
	});
	await expect
		.element(page.getByRole('heading', { name: '「英検」のコピーが途中で止まりました' }))
		.toBeVisible();
	await page.getByRole('button', { name: '閉じる' }).click();
	await expect
		.element(page.getByRole('heading', { name: '「数検」の移動が途中で止まりました' }))
		.toBeVisible();
	await page.getByRole('button', { name: '閉じる' }).click();
	await expect.element(page.getByRole('alertdialog')).not.toBeInTheDocument();
});

it('keeps the error visible when the permanent deletion fails', async () => {
	post.mockResolvedValueOnce(ok({ trash: true, listed: [] }));
	post.mockResolvedValueOnce(failure(404, 'not_found'));
	await render(ShareJobsPanel, { props: { userId: undefined, bottomOffset: 0 } });
	shareJobs.onfinish?.({
		job: {
			id: 'j2',
			op: 'delete',
			state: 'failed',
			error: 'trash_unavailable',
			doneItems: 0,
			totalItems: 1,
			doneBytes: 0,
			totalBytes: 0,
			skipped: 0
		},
		deleteRetry: {
			shareId: 2,
			targets: [{ name: '英検', path: '教材/英検', isDir: true, listed: false }],
			ondone: () => {}
		}
	});
	await page.getByRole('button', { name: '削除' }).click();
	await expect
		.element(page.getByRole('alertdialog').getByText('見つかりません', { exact: false }))
		.toBeVisible();
});
