import { createRawSnippet } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import type { ShareDir } from '#lib/share-ops.ts';
import ShareDropArea from './share-drop-area.svelte';

const open = vi.fn();
const children = createRawSnippet(() => ({ render: () => '<p>一覧</p>' }));
const NOTE = 'ドロップして「書類」にアップロード';

async function renderArea(access: ShareDir['access']) {
	const dir: ShareDir = {
		shareId: 2,
		shareName: '書類',
		path: '',
		access,
		trash: true,
		uploadMaxBytes: null
	};
	await render(ShareDropArea, { ops: { open } as never, dir, children });
}

/** ファイルを運ぶドラッグの出来事を、一覧の上で起こす。 */
function drag(
	type: 'dragenter' | 'dragover' | 'dragleave' | 'drop',
	target: Element = page.getByText('一覧').element()
) {
	const transfer = new DataTransfer();
	transfer.items.add(new File(['x'], 'a.txt'));
	const event = new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: transfer });
	target.dispatchEvent(event);
	return event;
}

describe('ShareDropArea', () => {
	afterEach(() => {
		open.mockReset();
		document.querySelectorAll('[data-test-dialog]').forEach((element) => element.remove());
	});

	it('marks the list while files are over it and opens the upload with them when dropped', async () => {
		await renderArea('add');
		drag('dragenter');
		await expect.element(page.getByText(NOTE)).toBeVisible();
		drag('dragleave');
		await expect.element(page.getByText(NOTE)).not.toBeInTheDocument();

		drag('dragenter');
		expect(drag('dragover').defaultPrevented).toBe(true);
		expect(drag('drop').defaultPrevented).toBe(true);
		await expect.element(page.getByText(NOTE)).not.toBeInTheDocument();
		expect(open).toHaveBeenCalledOnce();
		expect(open.mock.calls[0][0].kind).toBe('upload');
		expect(open.mock.calls[0][0].files[0].name).toBe('a.txt');
	});

	it('clears the mark after a row under the pointer went away during the drag', async () => {
		await renderArea('add');
		const row = document.createElement('p');
		page.getByText('一覧').element().parentElement?.append(row);
		drag('dragenter', row);
		row.remove();
		drag('dragleave', row);
		drag('dragenter');
		await expect.element(page.getByText(NOTE)).toBeVisible();
		drag('dragleave');
		await expect.element(page.getByText(NOTE)).not.toBeInTheDocument();
	});

	it.each(['read-only share', 'open dialog', 'item of this page'])(
		'does not take the files (%s)',
		async (reason) => {
			await renderArea(reason === 'read-only share' ? 'read' : 'all');
			if (reason === 'open dialog') {
				const dialog = document.createElement('div');
				dialog.setAttribute('role', 'dialog');
				dialog.dataset.testDialog = '';
				document.body.append(dialog);
			}
			if (reason === 'item of this page') {
				page
					.getByText('一覧')
					.element()
					.dispatchEvent(new DragEvent('dragstart', { bubbles: true }));
			}
			drag('dragenter');
			drag('drop');
			await expect.element(page.getByText('一覧')).toBeVisible();
			await expect.element(page.getByText(NOTE)).not.toBeInTheDocument();
			expect(open).not.toHaveBeenCalled();
		}
	);
});
