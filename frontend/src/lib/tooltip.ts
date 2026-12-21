/**
 * 画面のツールチップに共通の出し方 (→ docs/ui.md「ツールチップ」)。`with-tooltip.svelte` の Provider に渡す。
 *
 * - 合わせてから出すまで 500ms 待つ。一覧の行の⋮のように同じボタンが並ぶ所で、ポインターが通るたびに出ないようにするため (GNOME・Windows の既定も 0.5 秒前後)。
 * - キーボードで移ったフォーカスにだけ出す。メニューやダイアログを閉じてフォーカスが戻ったときに、押した直後のボタンに出ないようにするため。
 */
export const tooltipProviderProps = { delayDuration: 500, ignoreNonKeyboardFocus: true } as const;

/** ツールチップの文言。ショートカットは名前の後に半角の括弧で添える (「閉じる (Esc)」)。 */
export function tooltipText(label: string, shortcut?: string): string {
	return shortcut ? `${label} (${shortcut})` : label;
}

/**
 * 黒い地のビューアー (PDF・動画・テキスト) の中で出すツールチップの色。shadcn の既定 (地が本文の色) は、ライトのテーマでは黒い地に溶けるため。
 * テーマによらず白い地に黒い文字にする。
 */
export const onDarkTooltipClasses = {
	content: 'bg-white text-black',
	arrow: 'bg-white fill-white'
} as const;
