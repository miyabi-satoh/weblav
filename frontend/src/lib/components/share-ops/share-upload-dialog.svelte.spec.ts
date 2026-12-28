import { afterEach, describe, expect, it, vi } from 'vitest';
import { page } from 'vitest/browser';
import { render } from 'vitest-browser-svelte';
import type { beforeNavigate as BeforeNavigateFn } from '$app/navigation';
import ShareUploadDialog from './share-upload-dialog.svelte';

type BeforeNavigate = Parameters<Parameters<typeof BeforeNavigateFn>[0]>[0];

const { beforeNavigate, goto, uploadShareFile } = vi.hoisted(() => ({
	beforeNavigate: vi.fn(),
	goto: vi.fn(),
	uploadShareFile: vi.fn()
}));
vi.mock('$app/navigation', () => ({ beforeNavigate, goto }));
vi.mock('#lib/share-upload.ts', () => ({
	shareUploadUrl: () => '/api/v1/shares/2/upload',
	uploadShareFile
}));

async function renderDialog(initialFiles?: FileList) {
	await render(ShareUploadDialog, {
		props: {
			open: true,
			shareId: 2,
			path: '教材',
			folderName: '教材',
			maxBytes: null,
			initialFiles,
			ondone: () => {}
		}
	});
}

/** ブラウザーが落とすときと同じ形の drop。フォルダーかは `items` の項目が答える。 */
function drop(target: Element, files: { file: File; isDirectory: boolean }[]) {
	const transfer = new DataTransfer();
	for (const { file } of files) transfer.items.add(file);
	const event = new Event('drop', { bubbles: true, cancelable: true });
	Object.defineProperty(event, 'dataTransfer', {
		value: {
			files: transfer.files,
			items: files.map(({ isDirectory }) => ({
				kind: 'file',
				webkitGetAsEntry: () => ({ isDirectory })
			}))
		}
	});
	target.dispatchEvent(event);
}

function dropzone(): Element {
	const zone = document.querySelector('label[for="share-upload-files"]');
	if (!zone) throw new Error('ドロップの場所が無い');
	return zone;
}

describe('ShareUploadDialog', () => {
	afterEach(() => {
		beforeNavigate.mockReset();
		goto.mockReset();
		uploadShareFile.mockReset();
	});

	it('says a dropped folder cannot be uploaded instead of sending it', async () => {
		await renderDialog();
		drop(dropzone(), [
			{ file: new File([], '写真'), isDirectory: true },
			{ file: new File(['x'], 'a.txt'), isDirectory: false }
		]);

		await expect.element(page.getByText('フォルダーはアップロードできません。')).toBeVisible();
		uploadShareFile.mockResolvedValue({
			ok: true,
			file: { name: 'a.txt', renamed: false, extensionFixed: false }
		});
		await page.getByRole('button', { name: 'アップロード' }).click();
		await expect.poll(() => uploadShareFile.mock.calls.length).toBe(1);
		expect(uploadShareFile.mock.calls[0][1].name).toBe('a.txt');
	});

	it('starts with the files dropped on the list already chosen', async () => {
		const transfer = new DataTransfer();
		transfer.items.add(new File(['x'], 'a.txt'));
		await renderDialog(transfer.files);
		await expect.element(page.getByText('a.txt')).toBeVisible();
		await expect.element(page.getByRole('button', { name: 'アップロード' })).toBeEnabled();
		expect(uploadShareFile).not.toHaveBeenCalled();
	});

	it('sends only the failed files again', async () => {
		uploadShareFile.mockImplementation(async (_url: string, file: File) =>
			file.name === 'b.txt'
				? { ok: false, message: '保存先の空きが足りません。', aborted: false }
				: { ok: true, file: { name: file.name, renamed: false, extensionFixed: false } }
		);
		await renderDialog();
		drop(dropzone(), [
			{ file: new File(['x'], 'a.txt'), isDirectory: false },
			{ file: new File(['y'], 'b.txt'), isDirectory: false }
		]);
		await page.getByRole('button', { name: 'アップロード' }).click();
		await expect.element(page.getByText('保存先の空きが足りません。')).toBeVisible();

		uploadShareFile.mockReset();
		uploadShareFile.mockResolvedValue({
			ok: true,
			file: { name: 'b.txt', renamed: false, extensionFixed: false }
		});
		await page.getByRole('button', { name: '再試行' }).click();
		await expect.element(page.getByRole('button', { name: '再試行' })).not.toBeInTheDocument();
		expect(uploadShareFile.mock.calls.map(([, file]) => file.name)).toEqual(['b.txt']);
		await expect.element(page.getByText('保存先の空きが足りません。')).not.toBeInTheDocument();
	});

	it('asks before leaving during an upload and stops the rest when leaving', async () => {
		let signal: AbortSignal | undefined;
		uploadShareFile.mockImplementation(
			(_url: string, _file: File, _progress: unknown, given: AbortSignal) =>
				new Promise((resolve) => {
					signal = given;
					given.addEventListener('abort', () => resolve({ ok: false, message: '', aborted: true }));
				})
		);
		await renderDialog();
		drop(dropzone(), [
			{ file: new File(['x'], 'a.txt'), isDirectory: false },
			{ file: new File(['y'], 'b.txt'), isDirectory: false }
		]);
		await page.getByRole('button', { name: 'アップロード' }).click();
		await expect.poll(() => signal).toBeDefined();

		const guard: (navigation: BeforeNavigate) => void = beforeNavigate.mock.calls[0][0];
		const cancel = vi.fn();
		const to = new URL('http://localhost/shares/2');
		guard({ type: 'link', to: { url: to }, cancel } as unknown as BeforeNavigate);

		expect(cancel).toHaveBeenCalled();
		await page.getByRole('button', { name: '中止して移動' }).click();
		await expect.poll(() => goto.mock.calls.length).toBe(1);
		expect(goto).toHaveBeenCalledWith(to);
		expect(signal?.aborted).toBe(true);
		expect(uploadShareFile).toHaveBeenCalledTimes(1);
	});
});
