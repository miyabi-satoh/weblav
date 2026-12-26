import { nowPlaying } from '#lib/now-playing.svelte.ts';

/**
 * 画面の下に固定する帯の高さ (px)。下から、再生のプレイヤー・選んだものの操作の順に積む。
 * 帯が重ならず、本文の最後も隠れないように、ルートのレイアウトと帯の部品が互いの高さを見る。
 * 高さは幅や文字で変わるので、描いた帯を測って入れる。
 */
class BottomBars {
	playerHeight = $state(0);
	/** 選んだものの操作の帯。出していない間は 0。 */
	selection = $state(0);

	get player(): number {
		return nowPlaying.current === null ? 0 : this.playerHeight;
	}

	get total(): number {
		return this.player + this.selection;
	}
}

export const bottomBars = new BottomBars();
