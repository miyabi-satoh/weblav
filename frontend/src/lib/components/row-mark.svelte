<script lang="ts">
	import type { RowMark } from '#lib/row-marks.ts';

	// 行の右端・タイルの2段目の頭・閲覧の画面の見出しに置く、補助色のアイコンと文字 (→ docs/ui.md「UI 全般」)。
	let {
		icon: Icon,
		label,
		compact = true
	}: RowMark & {
		/**
		 * 行の右端と見出しの形。スマートフォンの幅ではアイコンだけにして文字は読み上げに渡す (タイトルに幅を残すため)。
		 * 偽なら、タイルの2段目の形で、まわりの文字の大きさに合わせて文字も出す。
		 */
		compact?: boolean;
	} = $props();
</script>

<span
	class={['inline-flex shrink-0 items-center gap-1 text-muted-foreground', compact && 'text-sm']}
>
	<!-- スマートフォンの幅の行の右端はアイコンだけなので、文字に揃えて上げない。 -->
	<Icon
		class={compact ? 'size-4 sm:icon-ja-align' : 'size-3.5 icon-ja-align'}
		aria-hidden="true"
	/>
	<span class={compact ? 'max-sm:sr-only' : undefined}>{label}</span>
</span>
