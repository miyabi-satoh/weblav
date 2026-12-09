import { buttonVariants } from '#lib/components/ui/button/index.ts';
import { cn } from '#lib/utils.ts';

/**
 * ヘッダーの操作で共有する class。枠を付けず補助色で置く (→ docs/ui.md「UI 全般」)。
 */

/** アイコンだけの操作 (言語・テーマの切り替え)。 */
export const headerIconActionClass = cn(
	buttonVariants({ variant: 'ghost', size: 'icon' }),
	'text-muted-foreground'
);

/**
 * 文字の操作 (ユーザーメニュー・ログイン)。高さは `headerIconActionClass` に揃える。
 * ヘッダーの右端に置くので、右の padding を打ち消して文字の端を余白の線に揃える。
 * BIZ UDPGothic の字面は行の箱の中央より 1.5px 上に寄り、箱の中央に置いたアイコンが下にずれて見えるので、
 * 文字を下げてアイコンの中心に寄せる。1.5px は標準の段階に無いので 1px に丸める (→ docs/ui.md「UI 全般」)。
 * アイコンを上げないのは、スマートフォン幅で文字を読み上げにだけ渡したとき (ログイン) に、
 * アイコンを隣のアイコンの操作と同じ高さに保つため。
 */
export const headerTextActionClass = cn(
	buttonVariants({ variant: 'ghost', size: 'sm' }),
	'-mr-2.5 h-8 text-muted-foreground [&>span]:translate-y-px'
);
