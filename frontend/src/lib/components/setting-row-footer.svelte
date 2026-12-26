<script lang="ts">
	import type { Snippet } from 'svelte';
	import ResetButton from '#lib/components/reset-button.svelte';

	/**
	 * サイト設定の短い欄の行 (`settingRowClass`) の下の段。左に説明、右に既定の値へ戻すボタンを出す。
	 * ボタンは変えてある項目にだけ出す。印や既定の値の文を足さず、ボタンが出ていることで変えてあると分かる形にする。
	 * 欄と同じ行に置かないのは、出たときに欄の位置がずれるため。
	 */
	type Props = {
		/** 項目の名前。ボタンの読み上げに使う。 */
		name: string;
		/** 既定の値から変えてあるか (欄を空にしたときも含む)。 */
		changed: boolean;
		/** 入力欄の値だけを戻す。保存は区画の保存ボタンで行う。 */
		onreset: () => void;
		/** 説明。 */
		children?: Snippet;
	};

	let { name, changed, onreset, children }: Props = $props();
</script>

{#if children || changed}
	<div class="flex items-start justify-end gap-4">
		{#if children}
			<div class="flex min-w-0 flex-1 flex-col gap-2">{@render children()}</div>
		{/if}
		{#if changed}
			<ResetButton {name} onclick={onreset} />
		{/if}
	</div>
{/if}
