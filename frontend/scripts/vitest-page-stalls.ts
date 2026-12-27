import { beforeEach } from 'vitest';

// テストが時計を偽物に替えても測れるよう、元のものを取っておく。
const now = performance.now.bind(performance);
const startInterval = setInterval.bind(globalThis);
const stopInterval = clearInterval.bind(globalThis);
const requestFrame = requestAnimationFrame.bind(globalThis);
const cancelFrame = cancelAnimationFrame.bind(globalThis);

/** これより短い空きは、ふつうの描画や処理でも起きるので残さない。 */
const STALL_MS = 300;

/** 続けて呼ばれるものの、長く空いた所と、空き始めた時刻 (テストの始めから) を集める。 */
function watchStalls() {
	const start = now();
	let last = start;
	const stalls: string[] = [];
	return {
		tick() {
			const current = now();
			if (current - last >= STALL_MS) {
				stalls.push(`${Math.round(current - last)} ms at +${Math.round(last - start)} ms`);
			}
			last = current;
		},
		describe: () => stalls.join(', ') || 'none'
	};
}

// 落ちた回のエラーに、ページが止まっていた時間を書き添える。クリックなどが時間切れになったとき、
// ページが止まっていたのか、ページは動いていてブラウザーの側が応えなかったのかを決めるため。
// 落ちたときの画面を撮る間の分も入るので、始まりの時刻で見分ける。
// afterEach を使わないのは、テストの側の後始末が落ちると、残りの afterEach が呼ばれないため。
// trace は使わない。並べて動かすと trace の保存が失敗し、通るはずのテストが落ちる (Playwright 1.65)。
beforeEach(({ onTestFinished, onTestFailed }) => {
	const timers = watchStalls();
	const frames = watchStalls();
	const timer = startInterval(timers.tick, 50);
	let frame = requestFrame(function tick() {
		frames.tick();
		frame = requestFrame(tick);
	});
	const stop = () => {
		stopInterval(timer);
		cancelFrame(frame);
		timers.tick();
		frames.tick();
	};
	onTestFinished(stop);
	onTestFailed(({ task }) => {
		stop();
		const error = task.result?.errors?.at(-1);
		if (!error) return;
		error.message += `\nStalls: timer ${timers.describe()}; frame ${frames.describe()} (${document.visibilityState})`;
	});
});
