// J5 PDF・画像・テキストを一覧の上に重ねて開く。
import { writeFileSync } from 'node:fs';
import { setTimeout } from 'node:timers/promises';
import type { APIRequestContext, Locator, Page } from '@playwright/test';
import { pdfDocument, pngImage } from './files';
import { createContent, expect, test } from './fixtures';

/**
 * 最初の PDF が出るのを待つ時間。pdf.js の本体・worker・wasm を読み込んでから描くので、CPU が混んでいると既定の5秒を超える。
 */
const FIRST_PDF_TIMEOUT = 15_000;

/** `path` のフォルダーを、「Week 1」として公開する。 */
const publishFolder = (api: APIRequestContext, path: string) =>
	createContent(api, { type: 'folder', title: 'Week 1', path, visibility: 'public' });

/**
 * ダブルタップする。`recordTapEvents` と `page.clock.install()` をしたページで使う。
 * FIX: ダブルタップとみなす間隔 (300ms まで。→ pdf-view.svelte の `DOUBLE_TAP_MS`) は、click の時刻の差で決まる。
 * Firefox の Playwright は click の時刻をページで処理するときに付けるので、2回を続けて送っても、間でページが詰まると別々のタップになる。
 * 2回とも同じ時刻になるよう、ページの時計を止めて送る。
 */
async function doubleTap(page: Page, x: number, y: number): Promise<void> {
	const now = () => page.evaluate(() => Date.now());
	const clicks = () =>
		page.evaluate(() => (window.tapEvents ?? []).filter(({ type }) => type === 'click').length);
	const before = await clicks();
	// 時計は先の時刻でしか止められないので、止めるまでにかかる時間より長く進める。
	const stopAt = (await now()) + 10_000;
	await page.clock.pauseAt(stopAt);
	// Chromium と WebKit では、止まる前や click が届く前に次へ進むことがあるので、どちらも待つ。
	await expect.poll(now).toBe(stopAt);
	await page.touchscreen.tap(x, y);
	await page.touchscreen.tap(x, y);
	await expect.poll(clicks).toBe(before + 2);
	await page.clock.resume();
}

/** ページに届いたタップのイベント1件。`page.clock` が時計を差し替えるので、`timeStamp` は、ページが最初に読んだときの時刻 (ms) になる。 */
type TapEvent = {
	type: string;
	timeStamp: number;
	x: number | undefined;
	y: number | undefined;
	pointerType: string | undefined;
	detail: number;
};

declare global {
	interface Window {
		/** `recordTapEvents` が残す記録。 */
		tapEvents?: TapEvent[];
	}
}

/**
 * ページに届いたタップのイベントを記録する。次に開くページから効く。
 * ダブルタップがまれに1回のタップとして扱われたとき、`click` が1回しか出なかったのか、2回の間が空いたのかを見分けるため。
 * pdf.js が指の pointerdown を捕捉の段階で止めるので、それより先に受ける window の捕捉の段階で見る。
 */
async function recordTapEvents(page: Page): Promise<void> {
	await page.addInitScript(() => {
		const events: TapEvent[] = (window.tapEvents = []);
		for (const type of [
			'touchstart',
			'touchend',
			'touchcancel',
			'pointerdown',
			'pointercancel',
			'click'
		])
			window.addEventListener(
				type,
				(event) => {
					// 位置は、タッチのイベントでは動いた指に、ほかはイベントそのものに付く。
					const touch = (event as TouchEvent).changedTouches?.[0];
					const { clientX, clientY, pointerType } = event as PointerEvent;
					events.push({
						type,
						timeStamp: event.timeStamp,
						x: touch?.clientX ?? clientX,
						y: touch?.clientY ?? clientY,
						pointerType,
						detail: (event as UIEvent).detail
					});
				},
				{ capture: true, passive: true }
			);
	});
}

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
	const folder = await publishFolder(adminApi, share.path);
	const heading = page.getByRole('heading', { level: 1, name: 'Week 1' });
	// 前後の矢印は、マウスのある端末でだけ出る (タッチの端末では払って移る。→ docs/ui.md「ビューアーの操作」)。
	// タッチの端末では、どの端末でも効くキーボードの矢印で移す。
	const touch = test.info().project.use.hasTouch;

	await page.goto(`/folders/${folder.id}`);
	await page.getByRole('link', { name: /^a-notes\.yml/ }).click();
	const textViewer = page.getByRole('dialog', { name: 'a-notes.yml' });
	await expect(textViewer.getByText('title: Week 1 notes')).toBeVisible();
	await expect(textViewer.getByText('1 / 4')).toBeVisible();
	await expect(page).toHaveURL(/[?&]preview=a-notes\.yml/);

	// 前後は、一覧に並ぶ順に移る。
	if (touch) await page.keyboard.press('ArrowRight');
	else await textViewer.getByRole('button', { name: 'Next file' }).click();
	const pdfViewer = page.getByRole('dialog', { name: 'b-handout.pdf' });
	await expect(pdfViewer.getByText('2 / 4')).toBeVisible();
	await expect(pdfViewer.getByLabel('Page 1')).toBeVisible({ timeout: FIRST_PDF_TIMEOUT });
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
	// z は、幅に合わせた大きさの3倍に寄せ、もう一度で戻す (画像のビューアーと同じ)。
	await page.keyboard.press('z');
	await expect(zoom).not.toHaveText(`${fit}%`);
	await page.keyboard.press('z');
	await expect(zoom).toHaveText(`${fit}%`);
	// Ctrl を押しながらのホイールは、ページごとでなく PDF を拡大する (モバイルの WebKit はホイールを送れない)。
	if (!touch) {
		await pdfViewer.getByLabel('Page 1').hover();
		await page.keyboard.down('Control');
		await page.mouse.wheel(0, -200);
		await page.keyboard.up('Control');
		await expect
			.poll(async () => Number((await zoom.textContent())?.replace('%', '')))
			.toBeGreaterThan(fit);
		expect(await page.evaluate(() => window.visualViewport?.scale ?? 1)).toBe(1);
		await pdfViewer.getByRole('button', { name: 'Fit to width' }).click();
		await expect(zoom).toHaveText(`${fit}%`);
	}
	// PDF の次は画像。その場で画像のビューアーに替わる。
	if (touch) await page.keyboard.press('ArrowRight');
	else await pdfViewer.getByRole('button', { name: 'Next image' }).click();
	await expect(page.getByRole('img', { name: 'c-photo.png' })).toBeVisible();
	await expect(page.getByText(/3 \/ 4/)).toBeVisible();
	// 上部のバーの拡大の操作 (PDF と同じ並び)。狭い幅では出さない (下の「スマートフォンの幅」)。
	const imageZoom = page.getByLabel('Zoom', { exact: true });
	// 合わせた大きさで開き終えてから、その倍率を控える。
	await expect(page.getByRole('button', { name: 'Zoom out', exact: true })).toBeDisabled();
	await expect(imageZoom).toHaveText(/^\d+%$/);
	const imageFit = await imageZoom.textContent();
	await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
	await expect(imageZoom).not.toHaveText(imageFit!);
	const zoomedOnce = await imageZoom.textContent();
	await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
	await expect(imageZoom).not.toHaveText(zoomedOnce!);
	await page.getByRole('button', { name: 'Zoom out', exact: true }).click();
	await expect(imageZoom).toHaveText(zoomedOnce!);
	await page.getByRole('button', { name: 'Fit to screen', exact: true }).click();
	await expect(imageZoom).toHaveText(imageFit!);
	if (touch) await page.keyboard.press('ArrowRight');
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

test.describe('スマートフォンの幅', () => {
	test.use({ viewport: { width: 390, height: 844 }, hasTouch: true });

	test.beforeEach(async ({ page }) => {
		await page.clock.install();
		await recordTapEvents(page);
	});

	// 落ちたテストの記録 (test-results/) に、届いたタップのイベントを残す。
	test.afterEach(async ({ page }, testInfo) => {
		if (testInfo.status === testInfo.expectedStatus) return;
		// 記録を取れなくても (ページが閉じているなど)、もとの失敗だけを見せる。
		const events = await page.evaluate(() => window.tapEvents ?? []).catch(String);
		writeFileSync(testInfo.outputPath('tap-events.json'), JSON.stringify(events, null, '\t'));
	});

	// iOS の Safari と同じ WebKit で、1本の指のタップを見る (下の筋は2本指のタッチを送るので Chromium でしか流せない)。
	// WebKit はタップの click の `pointerType` を `mouse` にする (WebKit の bug 282988) ので、click の値では見分けられない。
	test('PDF のダブルタップで寄って戻り、1回のタップで帯を出し入れする', async ({
		page,
		adminApi,
		makeShare
	}) => {
		const share = await makeShare('Handouts', { 'a-handout.pdf': pdfDocument('Handout') });
		const folder = await createContent(adminApi, {
			type: 'folder',
			title: 'Week 1',
			path: share.path,
			visibility: 'public'
		});
		await page.goto(`/folders/${folder.id}?preview=a-handout.pdf`);
		const pdfPage = page.getByRole('dialog', { name: 'a-handout.pdf' }).getByLabel('Page 1');
		await expect(pdfPage).toBeVisible({ timeout: FIRST_PDF_TIMEOUT });
		const width = () => pdfPage.evaluate((element) => element.getBoundingClientRect().width);
		const fitWidth = await width();

		await doubleTap(page, 195, 400);
		await expect.poll(async () => (await width()) / fitWidth).toBeCloseTo(3, 1);
		await doubleTap(page, 195, 400);
		await expect.poll(width).toBeCloseTo(fitWidth, 0);

		const close = page.getByRole('button', { name: 'Close' });
		await page.touchscreen.tap(20, 700);
		await expect(close).toBeHidden();
		await page.touchscreen.tap(20, 700);
		await expect(close).toBeVisible();
	});

	test('PDF と画像を同じ指の操作で拡大縮小し、払って移り、タップで隠したバーは移っても隠したまま', async ({
		page,
		adminApi,
		makeShare,
		browserName
	}) => {
		// 2本指のタッチは CDP (`Input.dispatchTouchEvent`) でしか送れない。
		test.skip(browserName !== 'chromium', '2本指のタッチを送れるのは Chromium だけ');
		// 払い直しの分 (→ `swipeTo`) を見込む。
		test.setTimeout(60_000);
		const share = await makeShare('Handouts', {
			'a-handout.pdf': pdfDocument('Handout'),
			'b-handout.pdf': pdfDocument('Second'),
			'c-photo.png': pngImage(64, 48, [200, 40, 40])
		});
		const folder = await createContent(adminApi, {
			type: 'folder',
			title: 'Week 1',
			path: share.path,
			visibility: 'public'
		});
		await page.goto(`/folders/${folder.id}?preview=a-handout.pdf`);
		const viewer = page.getByRole('dialog', { name: 'a-handout.pdf' });
		const pdfPage = viewer.getByLabel('Page 1');
		await expect(pdfPage).toBeVisible({ timeout: FIRST_PDF_TIMEOUT });
		const width = () => pdfPage.evaluate((element) => element.getBoundingClientRect().width);
		const fitWidth = await width();
		// 狭い幅では、拡大・縮小のボタンと倍率を出さない。
		// タッチの端末で前後の矢印を出さないことは見ない。Chromium のデスクトップでは、タッチを有効にしてもホバーできる
		// (`any-hover: hover`) ので、マウスのある端末として出す (画像のビューアーの PhotoSwipe も同じ)。
		await expect(viewer.getByRole('button', { name: 'Zoom in' })).toBeHidden();
		await expect(viewer.getByLabel('Zoom', { exact: true })).toBeHidden();

		const box = (await pdfPage.boundingBox())!;
		const y = box.y + box.height / 2;
		const center = box.x + box.width / 2;
		const cdp = await page.context().newCDPSession(page);
		const touch = (
			type: 'touchStart' | 'touchMove' | 'touchEnd',
			points: { x: number; y: number }[] = []
		) =>
			cdp.send('Input.dispatchTouchEvent', {
				type,
				touchPoints: points.map((point, id) => ({ ...point, id }))
			});
		const pinch = async (from: number, to: number) => {
			const at = (spread: number) => [
				{ x: center - spread, y },
				{ x: center + spread, y }
			];
			await touch('touchStart', at(from));
			const step = from < to ? 10 : -10;
			for (let spread = from + step; step > 0 ? spread <= to : spread >= to; spread += step)
				await touch('touchMove', at(spread));
			await touch('touchEnd');
		};
		// 1本の指で横に払う。PhotoSwipe は 50ms ごとに指の速さを測るので、間を置いて動かし、動かし終えたらすぐ離す
		// (止まってから離すと速さが 0 になり、移らない。人が払うときと同じ)。
		// FIX: 1歩ごとに応答を待つと、CPU が混んでいるときに払いが遅くなり、移る速さ (0.5px/ms) に届かないので、
		// 応答を待たずに、決まった間隔で送る。
		const swipe = async (dx: number) => {
			const from = 195 - dx / 2;
			const sent = [touch('touchStart', [{ x: from, y: 400 }])];
			for (let i = 1; i <= 10; i++) {
				if (i > 1) await setTimeout(16);
				sent.push(touch('touchMove', [{ x: from + (dx * i) / 10, y: 400 }]));
			}
			sent.push(touch('touchEnd'));
			await Promise.all(sent);
		};
		// `current` を払って `next` へ移る。PhotoSwipe は指の速さを、イベントを処理したときの時刻で測るので、
		// ページが一時止まると移る速さに届かず、`current` に戻る。戻ったら、もう一度払う。
		// 移った後に払うと先のファイルへ行くので、`current` が画面の中央に収まっているのを見てから払う。
		const swipeTo = async (dx: number, current: Locator, next: Locator) => {
			await expect(async () => {
				if (await next.isVisible()) return;
				await expect(async () => {
					const box = await current.boundingBox({ timeout: 1000 });
					expect(Math.abs(box!.x + box!.width / 2 - 195)).toBeLessThan(1);
				}).toPass({ timeout: 3000 });
				await swipe(dx);
				await expect(next).toBeVisible({ timeout: 3000 });
			}).toPass({ timeout: 20_000 });
		};

		// ダブルタップは、幅に合わせた大きさなら3倍に寄せ (画像のビューアーと同じ)、もう一度で戻す。
		await doubleTap(page, 195, 400);
		await expect.poll(async () => (await width()) / fitWidth).toBeCloseTo(3, 1);
		await doubleTap(page, 195, 400);
		await expect.poll(width).toBeCloseTo(fitWidth, 0);

		await pinch(30, 120);
		await expect.poll(width).toBeGreaterThan(fitWidth * 1.5);
		// 拡大しているときのダブルタップは、幅に合わせた大きさに戻す。
		await doubleTap(page, 195, 400);
		await expect.poll(width).toBeCloseTo(fitWidth, 0);

		// タップで帯を隠す。ダブルタップでは隠さない。
		const close = page.getByRole('button', { name: 'Close' });
		await expect(close).toBeVisible();
		await page.touchscreen.tap(20, 700);
		await expect(close).toBeHidden();

		// 左へ払うと次の PDF へ移り、隠した帯は隠したまま。
		const secondPage = page.getByRole('dialog', { name: 'b-handout.pdf' }).getByLabel('Page 1');
		await swipeTo(-340, pdfPage, secondPage);
		await expect(close).toBeHidden();

		// 次は画像。払うと画像のビューアーへ移り、PDF で隠した帯は画像でも隠したまま。タップで出し直す。
		// 画像の連なりの端から右へ払うと PDF へ戻る。
		const photo = page.getByRole('img', { name: 'c-photo.png' });
		await swipeTo(-340, secondPage, photo);
		// PhotoSwipe は帯を透明にして隠す (Playwright は透明な要素も見えているとみなす) ので、帯を出す印のクラスで見る。
		const imageViewer = page.locator('.pswp');
		await expect(imageViewer).not.toHaveClass(/pswp--ui-visible/);
		await page.touchscreen.tap(20, 700);
		await expect(imageViewer).toHaveClass(/pswp--ui-visible/);
		await expect(close).toBeVisible();
		// 画像のビューアーも、狭い幅では拡大・縮小のボタンと倍率を出さない (PDF と同じ)。
		// 帯を出した状態で見る (隠した帯の中のボタンは、出していても見えないため)。
		for (const name of ['Zoom out', 'Zoom in', 'Fit to screen'])
			await expect(page.getByRole('button', { name, exact: true })).toBeHidden();
		await expect(page.getByLabel('Zoom', { exact: true })).toBeHidden();
		await expect(page.getByRole('button', { name: 'Rotate' })).toBeVisible();
		await swipeTo(340, photo, secondPage);

		// 幅に合わせた大きさからすぼめると閉じる (画像のビューアーと同じ)。
		await pinch(120, 30);
		await expect(page.getByRole('dialog')).toHaveCount(0);
		await expect(page).not.toHaveURL(/preview=/);
	});

	test('画像と PDF のバーの題名は、ボタンの手前までの幅を使ってから省略する', async ({
		page,
		adminApi,
		makeShare
	}) => {
		const share = await makeShare('Handouts', {
			'a-mountain-trail-at-sunrise.png': pngImage(64, 48, [200, 40, 40]),
			'b-weekly-handout-for-the-class.pdf': pdfDocument('Handout')
		});
		const folder = await publishFolder(adminApi, share.path);
		/** 題名の右端から、バーの中で次に出ているボタンの左端までの空き (px) と、題名を省略しているか。 */
		const titleRoom = (title: Locator) =>
			title.evaluate((element) => {
				let next = element.nextElementSibling;
				while (next && !(next.matches('button, a') && next.getBoundingClientRect().width > 0))
					next = next.nextElementSibling;
				if (!next) throw new Error('題名の後ろに、出ているボタンがない');
				return {
					// `+ 0` は -0 を 0 にする (toEqual は -0 と 0 を分ける)。
					gap:
						Math.round(next.getBoundingClientRect().left - element.getBoundingClientRect().right) +
						0,
					truncated: element.scrollWidth > element.clientWidth
				};
			});

		// 画像。PhotoSwipe の読み込み中の印は、出していない間は幅を取らない。
		await page.goto(`/folders/${folder.id}?preview=a-mountain-trail-at-sunrise.png`);
		await expect(page.getByRole('img', { name: 'a-mountain-trail-at-sunrise.png' })).toBeVisible();
		const imageTitle = page.locator('.pswp__top-bar').getByText('a-mountain-trail-at-sunrise.png');
		await expect(imageTitle).toBeVisible();
		// 読み込みが 2 秒を超えると印を出し、その間は幅を取ってよいので、読み終えて印を消すまで待って測る。
		await expect
			.poll(() => titleRoom(imageTitle), { timeout: 15_000 })
			.toEqual({ gap: 0, truncated: true });

		await page.goto(`/folders/${folder.id}?preview=b-weekly-handout-for-the-class.pdf`);
		const pdfViewer = page.getByRole('dialog', { name: 'b-weekly-handout-for-the-class.pdf' });
		await expect(pdfViewer.getByLabel('Page 1')).toBeVisible({ timeout: FIRST_PDF_TIMEOUT });
		const pdfTitle = pdfViewer.getByRole('heading', { name: 'b-weekly-handout-for-the-class.pdf' });
		// バーの並びの隙間 (`gap-x-1`) だけ空く。PDF のバーの読み込み中の印は、隣の画像へ移る間だけ置く。
		await expect.poll(() => titleRoom(pdfTitle)).toEqual({ gap: 4, truncated: true });
	});
});
