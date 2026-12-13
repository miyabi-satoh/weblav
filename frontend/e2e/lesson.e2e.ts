// J4 授業で音声を順に流す (→ 要件 4.4「音声はページ内プレイヤーで再生する」)。
import { silentWav } from './files';
import { createContent, expect, test } from './fixtures';

test('一覧の音声をページ内のプレイヤーで鳴らし、シークし、次のトラックへ移る', async ({
	page,
	adminApi,
	makeShare
}) => {
	const share = await makeShare('Listening', {
		'track-1.wav': silentWav(10),
		'track-2.wav': silentWav(10),
		'script.txt': 'script'
	});
	const folder = await createContent(adminApi, {
		type: 'folder',
		title: 'Listening test',
		path: share.path,
		visibility: 'public'
	});

	await page.goto(`/folders/${folder.id}`);
	await page.getByRole('button', { name: /^track-1\.wav/ }).click();
	const player = page.getByRole('region', { name: 'Audio player' });
	await expect(player).toContainText('track-1.wav');
	// 一覧に留まったまま鳴る。
	await expect(page.getByRole('heading', { level: 1, name: 'Listening test' })).toBeVisible();

	// シークバーは、エンジンごとの CSS (`::-webkit-slider-*`・`::-moz-range-*`) で見た目を付けた range で、押した位置から
	// 値を出すのは JavaScript (→ #lib/seek-drag.ts)。どのエンジンでも押した位置へ動くことを見る。
	const seekBar = player.getByRole('slider', { name: 'Playback position' });
	await expect(seekBar).toHaveAttribute('aria-valuetext', /\/ 0:10$/);
	const box = await seekBar.boundingBox();
	if (!box) throw new Error('シークバーが描かれていない');
	// つまみの中心は両端からつまみの半分 (10px) 内側を動くので、その間の真ん中を押す。
	await seekBar.click({ position: { x: 10 + (box.width - 20) / 2, y: box.height / 2 } });
	await expect(seekBar).toHaveAttribute('aria-valuetext', /^0:0[5-6] \/ 0:10$/);

	// 次のトラックは、一覧に並ぶ次の音声。テキストの行は数えない。
	const next = player.getByRole('button', { name: 'Next track' });
	await next.click();
	await expect(player).toContainText('track-2.wav');
	await expect(next).toBeDisabled();
	await player.getByRole('button', { name: 'Previous track' }).click();
	await expect(player).toContainText('track-1.wav');

	await player.getByRole('button', { name: 'Close' }).click();
	await expect(player).toHaveCount(0);
});
