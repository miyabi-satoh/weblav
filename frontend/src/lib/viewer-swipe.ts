/**
 * ファイルのビューアーで、1本の指で左右に払って前後へ移る (→ docs/ui.md「ビューアーの操作」)。
 * 画像のビューアー (PhotoSwipe) と同じく、中身が指に付いて動き、同じ基準で移るかを決める。
 */

import type { Attachment } from 'svelte/attachments';
import { fullscreenElement } from '#lib/fullscreen.ts';

/** `-1` は前、`1` は次。 */
type SwipeDirection = -1 | 1;

export type ViewerSwipeOptions = {
	/** その向きに移れるか。移れない向きは、指に重く付いて動き、離すと戻る。 */
	canMove: (direction: SwipeDirection) => boolean;
	move: (direction: SwipeDirection) => void;
};

/** 横に払ったと決めるまでの動き (px)。PhotoSwipe の `AXIS_SWIPE_HYSTERISIS` と同じ。 */
const AXIS_THRESHOLD = 10;
/** 移れない向きに払ったときの付いて動く割合。PhotoSwipe の `MAIN_SCROLL_END_FRICTION` と同じ。 */
const END_FRICTION = 0.35;
/** 移ると決める速さ (px/ms)。PhotoSwipe の `MIN_NEXT_SLIDE_SPEED` と同じ。 */
const MIN_SPEED = 0.5;
/** 速さを測る間隔 (ms)。PhotoSwipe の `_updateVelocity` と同じ。 */
const VELOCITY_INTERVAL = 50;
/** 戻るときの動き。PhotoSwipe の既定の `zoomAnimationDuration`・`easing` と同じ。 */
const RETURN_TRANSITION = 'transform 333ms cubic-bezier(.4,0,.22,1)';

/** 拡大しているとみなす倍率。等倍でも、端数で 1 をわずかに超えることがあるため。 */
const BROWSER_ZOOM_THRESHOLD = 1.01;

/** ブラウザーのピンチで画面ごと拡大しているか。 */
function browserZoomed(): boolean {
	return (window.visualViewport?.scale ?? 1) > BROWSER_ZOOM_THRESHOLD;
}

/**
 * 指を離したときに、`direction` の向きへ移るか。PhotoSwipe (5.4.4) の `_finishPanGestureForAxis` と同じく、
 * 同じ向きに速く払ったか、速さがほぼなく幅の半分を越えて動かしたら移る。
 * `velocity` は横の速さ (px/ms)、`ratio` は動かした量を幅で割ったもの。どちらも右へが正。
 * 画像のビューアー (`image-viewer.ts`) が、連なりの端から隣のファイルへ移るかを決めるのにも使う。
 */
export function swipeMoves(direction: SwipeDirection, velocity: number, ratio: number): boolean {
	return direction === 1
		? (velocity < -MIN_SPEED && ratio < 0) || (velocity < 0.1 && ratio < -0.5)
		: (velocity > MIN_SPEED && ratio > 0) || (velocity > -0.1 && ratio > 0.5);
}

/** 指を置いた所から外側へ、`direction` の向きの次のものを見せる側にまだスクロールできる要素があるか。 */
function canScrollToward(target: Element, root: Element, direction: SwipeDirection): boolean {
	for (let element: Element | null = target; element && element !== root;) {
		const overflow = getComputedStyle(element).overflowX;
		if (
			(overflow === 'auto' || overflow === 'scroll') &&
			element.scrollWidth > element.clientWidth + 1 &&
			(direction === 1
				? element.scrollLeft < element.scrollWidth - element.clientWidth - 1
				: element.scrollLeft > 0)
		)
			return true;
		element = element.parentElement;
	}
	return false;
}

/**
 * 中身を包む要素に付ける。
 * ADR: pointer でなく touch のイベントで受ける。PDF の枠は縦横のスクロールをブラウザーに任せる (`touch-action`) ので、
 * ブラウザーがスクロールを始めると pointer は取り消されるが、touch は届き続けるため。
 */
export function viewerSwipe({ canMove, move }: ViewerSwipeOptions): Attachment<HTMLElement> {
	return (node) => {
		let start: { x: number; y: number; target: Element } | undefined;
		let dx = 0;
		let swiping = false;
		let velocity = 0;
		let sample = { x: 0, time: 0 };

		const settle = () => {
			node.style.transition = matchMedia('(prefers-reduced-motion: reduce)').matches
				? ''
				: RETURN_TRANSITION;
			node.style.transform = '';
		};
		const cancel = () => {
			if (swiping) settle();
			start = undefined;
			swiping = false;
		};

		const onStart = (event: TouchEvent) => {
			// 2本目の指はピンチなので、払う操作を取りやめる。
			if (event.touches.length !== 1 || !(event.target instanceof Element)) {
				cancel();
				return;
			}
			// シークバーなどの入力の部品と、埋め込んだ動画サイトのプレイヤーは、そちらの操作を先にする。
			if (event.target.closest('input, select, textarea, iframe')) return;
			// 動画を全画面で見ている間は移らない。移ると全画面が解けるため。
			if (fullscreenElement() !== null) return;
			const touch = event.touches[0];
			start = { x: touch.clientX, y: touch.clientY, target: event.target };
			dx = 0;
			velocity = 0;
			sample = { x: touch.clientX, time: event.timeStamp };
			node.style.transition = '';
		};

		const onMove = (event: TouchEvent) => {
			if (!start) return;
			if (event.touches.length !== 1) {
				cancel();
				return;
			}
			const touch = event.touches[0];
			const x = touch.clientX - start.x;
			if (!swiping) {
				const y = touch.clientY - start.y;
				if (Math.hypot(x, y) < AXIS_THRESHOLD) return;
				const direction: SwipeDirection = x < 0 ? 1 : -1;
				// 画面ごと拡大しているときの1本の指は、拡大した画面を動かす操作なので、ブラウザーに任せる。
				// 縦に動かした・横にスクロールできる所 (拡大した PDF・横に長い表) で動かした・文字を選んでいるときは、
				// そちらに任せる。拡大した PDF は、端までスクロールしてから払うと移る (PhotoSwipe の `allowPanToNext` と同じ)。
				if (
					browserZoomed() ||
					Math.abs(x) <= Math.abs(touch.clientY - start.y) ||
					canScrollToward(start.target, node, direction) ||
					window.getSelection()?.toString()
				) {
					start = undefined;
					return;
				}
				swiping = true;
			}
			event.preventDefault();
			dx = x;
			// 速さは直近の動きで測る。初めの間隔に届く前に離した (素早く払った) ときも測れるよう、毎回求め直す。
			const elapsed = event.timeStamp - sample.time;
			if (elapsed > 0) velocity = (touch.clientX - sample.x) / elapsed;
			if (elapsed >= VELOCITY_INTERVAL) sample = { x: touch.clientX, time: event.timeStamp };
			const direction: SwipeDirection = dx < 0 ? 1 : -1;
			node.style.transform = `translateX(${dx * (canMove(direction) ? 1 : END_FRICTION)}px)`;
		};

		const onEnd = () => {
			if (!start || !swiping) {
				start = undefined;
				return;
			}
			const direction: SwipeDirection = dx < 0 ? 1 : -1;
			const go = swipeMoves(direction, velocity, dx / node.clientWidth);
			start = undefined;
			swiping = false;
			if (go && canMove(direction)) {
				node.style.transition = '';
				node.style.transform = '';
				move(direction);
			} else {
				settle();
			}
		};

		node.addEventListener('touchstart', onStart, { passive: true });
		// 横に払っている間はスクロールさせないので、`preventDefault` できるようにする。
		node.addEventListener('touchmove', onMove, { passive: false });
		node.addEventListener('touchend', onEnd);
		node.addEventListener('touchcancel', cancel);
		return () => {
			node.removeEventListener('touchstart', onStart);
			node.removeEventListener('touchmove', onMove);
			node.removeEventListener('touchend', onEnd);
			node.removeEventListener('touchcancel', cancel);
		};
	};
}
