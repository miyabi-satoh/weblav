import { untrack } from 'svelte';
import { keepLast } from '#lib/keep-last.svelte.ts';

type Checked<T, R> = { target: T; result: R };

/**
 * 対象が入ったらサーバーに確かめ、確かめ終えてから開くダイアログの開閉。確かめられなければ対象を外す
 * (理由は `check` の側が出す)。部品の初期化の中で作る。
 *
 * ```svelte
 * <ConfirmDialog bind:open={dialog.open} ...>{dialog.shown?.result}</ConfirmDialog>
 * ```
 */
export class CheckedDialogState<T, D, R> {
	#checked = $state.raw<Checked<T, R> | null>(null);
	#shown = keepLast(() => this.#checked);
	#target: () => T | null;
	#clearTarget: () => void;

	/**
	 * @param target 確かめる対象。変わるたびに確かめ直す。
	 * @param clearTarget 対象を外す。
	 * @param check サーバーに確かめる。失敗したら `null`。
	 * @param onchecked 確かめ終えて開く直前に呼ぶ。返した値を `result` に持つ。
	 */
	constructor({
		target,
		clearTarget,
		check,
		onchecked
	}: {
		target: () => T | null;
		clearTarget: () => void;
		check: (target: T) => Promise<{ data?: D } | null>;
		onchecked: (data: D) => R;
	}) {
		this.#target = target;
		this.#clearTarget = clearTarget;
		$effect(() => {
			const current = target();
			if (current === null) return;
			let stale = false;
			// 対象だけを追う。`check` が読む共有の番号まで追うと、画面を取り直すたびに確かめ直し、対象が消えていると取り直しと繰り返しになる。
			void untrack(async () => {
				const response = await check(current);
				if (stale) return;
				if (response?.data == null) {
					clearTarget();
					return;
				}
				this.#checked = { target: current, result: onchecked(response.data) };
			});
			return () => {
				stale = true;
				// 外から対象を外された・替えられたときも、次の対象を確かめ終えるまで、前の対象のまま開かない。
				this.#checked = null;
			};
		});
	}

	/** 確かめ終えた対象と結果。開いていなければ `null`。 */
	get checked(): Checked<T, R> | null {
		return this.#checked;
	}

	/** 中身に出す対象と結果。閉じるアニメーションの間も残す。 */
	get shown(): Checked<T, R> | null {
		return this.#shown.value;
	}

	get open(): boolean {
		return this.#checked !== null && this.#target() !== null;
	}

	set open(open: boolean) {
		if (!open) this.close();
	}

	close() {
		this.#clearTarget();
		this.#checked = null;
	}
}
