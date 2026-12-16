import { afterEach, describe, expect, it } from 'vitest';
import { page, userEvent } from 'vitest/browser';
import { closeImageViewer, openImageViewer } from './image-viewer.ts';

/** 横長 (200×100) の画像。回したら縦長に置き直されるかを、大きさで見る。 */
async function landscapeImage(): Promise<string> {
	const canvas = document.createElement('canvas');
	canvas.width = 200;
	canvas.height = 100;
	const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve));
	return URL.createObjectURL(blob!);
}

function shownImage(): HTMLImageElement {
	const image = document.querySelector<HTMLImageElement>(
		'.pswp__item:not([aria-hidden="true"]) img.pswp__img'
	);
	if (!image) throw new Error('the viewer shows no image');
	return image;
}

describe('openImageViewer', () => {
	afterEach(() => {
		closeImageViewer();
		document.querySelector('.pswp')?.remove();
	});

	it('zoom buttons step from fit, z zooms to three times fit, and a click on the image does not zoom', async () => {
		const src = await landscapeImage();
		await openImageViewer(
			[{ type: 'image', image: { src, thumbnailSrc: src, width: 200, height: 100, title: 'a' } }],
			0,
			new AbortController().signal,
			{ animate: false, onLeave: () => {} }
		);
		const output = page.getByLabelText(/^(倍率|Zoom)$/);
		await expect.element(output).toHaveTextContent('100%');
		await userEvent.click(shownImage());
		await expect.element(output).toHaveTextContent('100%');
		await userEvent.click(page.getByRole('button', { name: /^(拡大|Zoom in)$/ }));
		await expect.poll(() => output.element().textContent).toBe('110%');
		await userEvent.click(page.getByRole('button', { name: /^(縮小|Zoom out)$/ }));
		await expect.poll(() => output.element().textContent).toBe('100%');
		await expect.element(page.getByRole('button', { name: /^(縮小|Zoom out)$/ })).toBeDisabled();

		// z (ダブルタップと同じ) は、元の画素より小さくない画像でも、画面に収まる大きさの3倍に寄せる。
		await userEvent.keyboard('z');
		await expect.poll(() => output.element().textContent).toBe('300%');
		// 拡大している間の左右キーは、表示を横に動かす。
		const left = () => shownImage().getBoundingClientRect().left;
		const before = left();
		await userEvent.keyboard('{ArrowRight}');
		await expect.poll(left).toBeLessThan(before);
		await userEvent.keyboard('z');
		await expect.poll(() => output.element().textContent).toBe('100%');
	});

	it('rotate button turns the image 90 degrees per press, keeping it centered', async () => {
		const src = await landscapeImage();
		await openImageViewer(
			[{ type: 'image', image: { src, thumbnailSrc: src, width: 200, height: 100, title: 'a' } }],
			0,
			new AbortController().signal,
			{ animate: false, onLeave: () => {} }
		);
		await expect.poll(() => shownImage().getBoundingClientRect().width).toBe(200);
		const center = (box: DOMRect) => [box.x + box.width / 2, box.y + box.height / 2];
		const start = center(shownImage().getBoundingClientRect());
		const button = page.getByRole('button', { name: /^(回転|Rotate)$/ });

		for (const [rotation, size] of [
			[90, [100, 200]],
			[180, [200, 100]],
			[270, [100, 200]]
		] as const) {
			await userEvent.click(button);
			await expect.poll(() => shownImage().style.transform).toContain(`rotate(${rotation}deg)`);
			const box = shownImage().getBoundingClientRect();
			expect([box.width, box.height]).toEqual(size);
			// 回した後も、PhotoSwipe が置いた枠 (中央) に収まっている。
			const [x, y] = center(box);
			expect(x).toBeCloseTo(start[0]);
			expect(y).toBeCloseTo(start[1]);
		}

		await userEvent.click(button);
		await expect.poll(() => shownImage().style.transform).toBe('');
	});
});
