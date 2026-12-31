import { describe, expect, it, vi } from 'vitest';
import { fileViewer, type ViewerFile } from './file-viewer.svelte';
import type { ViewerImage } from './image-viewer';
import { viewerBars } from './viewer-bars.svelte';
import { findViewerItem, openViewerItem, viewerItems } from './viewer-items';

const { openImageViewer } = vi.hoisted(() => ({
	openImageViewer: vi.fn<(...args: unknown[]) => Promise<void>>(() => new Promise(() => {}))
}));
vi.mock('#lib/image-viewer.ts', () => ({ openImageViewer, closeImageViewer: vi.fn() }));
// URL への写しは、ブラウザーの中でだけ動く (→ preview-url.svelte.spec.ts)。
vi.mock('#lib/preview-url.svelte.ts', () => ({ previewShown: vi.fn(), previewClosed: vi.fn() }));

type Entry = { name: string; image?: boolean; viewable?: boolean };

const toImage = (entry: Entry): ViewerImage | undefined =>
	entry.image
		? { src: entry.name, thumbnailSrc: entry.name, width: 1, height: 1, title: entry.name }
		: undefined;

const toFile = (entry: Entry): ViewerFile | undefined =>
	entry.viewable
		? { src: entry.name, title: entry.name, fileName: entry.name, kind: 'pdf' }
		: undefined;

describe('viewerItems', () => {
	it('keeps images and files in the list order, skipping rows the viewers do not open', () => {
		const items = viewerItems<Entry>(
			[
				{ name: 'a.jpg', image: true },
				{ name: 'b.pdf', viewable: true },
				{ name: 'c.mp3' },
				{ name: 'd.png', image: true, viewable: true }
			],
			toImage,
			toFile,
			(entry) => entry.name
		);
		expect(
			items.map((item) => [item.type, item.type === 'image' ? item.image.src : item.file.src])
		).toEqual([
			['image', 'a.jpg'],
			['file', 'b.pdf'],
			// 画像としても開ける行は、行の出し分けと同じく画像にする。
			['image', 'd.png']
		]);
	});
});

describe('findViewerItem', () => {
	const items = viewerItems<Entry>(
		[
			{ name: 'a.jpg', image: true },
			{ name: 'b.pdf', viewable: true }
		],
		toImage,
		toFile,
		(entry) => `key-${entry.name}`
	);

	it('finds the item by the key the list gave it, with the whole list for previous and next', () => {
		expect(findViewerItem(items, 'key-b.pdf')).toEqual({ items, index: 1 });
	});

	it('finds nothing for a key the list does not have (the file was deleted or filtered out)', () => {
		expect(findViewerItem(items, 'key-c.pdf')).toBeUndefined();
	});
});

describe('openViewerItem', () => {
	it('drops the image still loading when another row is clicked, so only one viewer opens', () => {
		const items = viewerItems<Entry>(
			[
				{ name: 'a.jpg', image: true },
				{ name: 'b.jpg', image: true }
			],
			toImage,
			() => undefined,
			(entry) => entry.name
		);

		void openViewerItem(items[0], items);
		void openViewerItem(items[1], items);

		const signals = openImageViewer.mock.calls.map((call) => call[2] as AbortSignal);
		expect(signals.map((signal) => signal.aborted)).toEqual([true, false]);
	});
});

it('shows the image in the file viewer when the image viewer cannot be loaded', async () => {
	vi.spyOn(console, 'error').mockImplementation(() => {});
	openImageViewer.mockRejectedValueOnce(
		new TypeError('Failed to fetch dynamically imported module')
	);
	const items = viewerItems<Entry>(
		[
			{ name: 'a.jpg', image: true },
			{ name: 'b.pdf', viewable: true }
		],
		toImage,
		toFile,
		(entry) => entry.name
	);
	await openViewerItem(items[0], items);
	expect(fileViewer.open).toBe(true);
	expect(fileViewer.current).toMatchObject({ src: 'a.jpg', kind: 'image' });
	expect(fileViewer.count).toBe(2);
	fileViewer.open = false;
});

it('shows the viewer bars when opening an item', () => {
	const items = viewerItems<Entry>(
		[{ name: 'a.jpg', image: true }],
		toImage,
		toFile,
		(entry) => entry.name
	);
	viewerBars.hidden = true;
	void openViewerItem(items[0], items);
	expect(viewerBars.hidden).toBe(false);
});
