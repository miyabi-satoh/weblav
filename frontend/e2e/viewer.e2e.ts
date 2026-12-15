// J5 PDF・画像・テキストを一覧の上に重ねて開く。
import { pdfDocument, pngImage } from './files';
import { createContent, expect, test } from './fixtures';

test('フォルダーのテキスト・PDF・画像を一覧の上に重ねて開き、前後へ移り、ブラウザーの戻るで閉じる', async ({
	page,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Handouts', {
		// テキストは拡張子でなく中身で決まるので、.txt でないファイルで確かめる。
		'a-notes.yml': 'title: Week 1 notes',
		'b-handout.pdf': pdfDocument('Handout'),
		'c-photo.png': pngImage(64, 48, [200, 40, 40]),
		'd-photo.png': pngImage(48, 64, [40, 40, 200])
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'Week 1',
		path: share.path,
		visibility: 'public'
	});
	const heading = page.getByRole('heading', { level: 1, name: 'Week 1' });

	await page.goto(`/folders/${folder.id}`);
	await page.getByRole('link', { name: /^a-notes\.yml/ }).click();
	const textViewer = page.getByRole('dialog', { name: 'a-notes.yml' });
	await expect(textViewer.getByText('title: Week 1 notes')).toBeVisible();
	await expect(textViewer.getByText('1 / 4')).toBeVisible();
	await expect(page).toHaveURL(/[?&]preview=a-notes\.yml/);

	// 前後は、一覧に並ぶ順に移る。
	await textViewer.getByRole('button', { name: 'Next file' }).click();
	const pdfViewer = page.getByRole('dialog', { name: 'b-handout.pdf' });
	await expect(pdfViewer.getByText('2 / 4')).toBeVisible();
	await expect(pdfViewer.getByLabel('Page 1')).toBeVisible();
	const zoom = pdfViewer.getByLabel('Zoom', { exact: true });
	const fit = Number((await zoom.textContent())?.replace('%', ''));
	const steps = [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500];
	// この PDF は幅 300pt = 400 CSS px。表示を四捨五入する前の倍率で段を選ぶ。
	const actual =
		(await pdfViewer
			.getByLabel('Page 1')
			.evaluate((element) => element.getBoundingClientRect().width)) / 4;
	const next = steps.find((step) => step > actual + 0.001)!;
	await pdfViewer.getByRole('button', { name: 'Zoom in' }).click();
	await expect(zoom).toHaveText(`${next}%`);
	await pdfViewer.getByRole('button', { name: 'Zoom out' }).click();
	await expect(zoom).toHaveText(`${steps[steps.indexOf(next) - 1]}%`);
	await pdfViewer.getByRole('button', { name: 'Fit to width' }).click();
	await expect(zoom).toHaveText(`${fit}%`);
	// PDF の次は画像。その場で画像のビューアーに替わる。
	await pdfViewer.getByRole('button', { name: 'Next image' }).click();
	await expect(page.getByRole('img', { name: 'c-photo.png' })).toBeVisible();
	await expect(page.getByText(/3 \/ 4/)).toBeVisible();
	// 画像どうしの前後の矢印は、マウスのある端末でだけ出る (PhotoSwipe はタッチの端末ではスワイプで移す)。
	// タッチの端末では、どの端末でも効くキーボードの矢印で移す。
	if (test.info().project.use.hasTouch) await page.keyboard.press('ArrowRight');
	else await page.getByRole('button', { name: 'Next image' }).click();
	await expect(page.getByRole('img', { name: 'd-photo.png' })).toBeVisible();
	await expect(page.getByText(/4 \/ 4/)).toBeVisible();
	await expect(page).toHaveURL(/[?&]preview=d-photo\.png/);

	// 前後の移動は履歴を足さないので、ブラウザーの戻る1回で閉じて一覧に戻る。
	await page.goBack();
	await expect(page.getByRole('dialog')).toHaveCount(0);
	await expect(heading).toBeVisible();
	await expect(page).not.toHaveURL(/preview=/);
});
