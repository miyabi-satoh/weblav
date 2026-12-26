import { untrack } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';

/**
 * 一覧の行をいくつか選んで、まとめて操作するための状態 (→ docs/ui.md「共有の中の画面」)。
 * 「選択」を押して始め、「完了」で終える。選んだものは行のパスで持ち、数えたり操作に渡したりするのは、
 * 今見えている行に限る (`pick`)。絞り込みで隠れたものや、一覧を取り直して消えたものを、見えないまま操作しないため。
 */
export class EntrySelection {
	active = $state(false);
	readonly #paths = new SvelteSet<string>();
	#place: string;

	/** `place` は一覧の場所の見分け。変わったら (別の階層へ移ったら) 選ぶのを終える。部品の初期化の中で作ること。 */
	constructor(place: () => string) {
		// 一覧を取り直すたびに組み直されても、場所が同じなら続けるよう、値で比べる derived を挟む。
		this.#place = $derived(place());
		$effect.pre(() => {
			void this.#place;
			untrack(() => this.stop());
		});
	}

	start() {
		this.#paths.clear();
		this.active = true;
	}

	stop() {
		this.#paths.clear();
		this.active = false;
	}

	has(path: string): boolean {
		return this.#paths.has(path);
	}

	set(path: string, selected: boolean) {
		if (selected) this.#paths.add(path);
		else this.#paths.delete(path);
	}

	setAll(rows: readonly { path: string }[], selected: boolean) {
		for (const row of rows) this.set(row.path, selected);
	}

	/** `rows` (見えている行) のうち、選んだもの。 */
	pick<T extends { path: string }>(rows: readonly T[]): T[] {
		return rows.filter((row) => this.has(row.path));
	}
}
