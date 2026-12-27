/**
 * 空でなかった最後の値。閉じると対象を `null` に戻すダイアログの中身に使う。
 * 戻した値をそのまま出すと、閉じるアニメーションの間だけ、名前の抜けた文や別の場合の文に変わって見えるため。
 */
export function keepLast<T>(current: () => T | null): { readonly value: T | null } {
	let last: T | null = null;
	const value = $derived.by(() => (last = current() ?? last));
	return {
		get value() {
			return value;
		}
	};
}
