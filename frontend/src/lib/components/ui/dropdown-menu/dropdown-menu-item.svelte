<script lang="ts">
	import { DropdownMenu as DropdownMenuPrimitive } from "bits-ui";
	import { cn } from "#lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		inset,
		variant = "default",
		...restProps
	}: DropdownMenuPrimitive.ItemProps & {
		inset?: boolean;
		variant?: "default" | "destructive";
	} = $props();
</script>

<!-- shadcn からの改変: 実際の高さを 44px にし、右の余白を 16px に広げる。項目のアイコンは、色を指定していなければ補助色にする (→ docs/ui.md「UI 全般」)。
     色の指定は `text-` で始まる class で見分ける。Lucide の class (`lucide-text-cursor-input`) に当たらないよう、class の頭・空白の後・修飾 (`dark:`) の後だけを見る。
     文字の大きさ (`text-sm`) も色の指定に見えるが、アイコンの大きさは `size-` で指定するので当たらない。 -->
<DropdownMenuPrimitive.Item
	bind:ref
	data-slot="dropdown-menu-item"
	data-inset={inset}
	data-variant={variant}
	class={cn(
		"min-h-11 gap-1.5 rounded-md py-1 pr-4 pl-1.5 text-sm focus:bg-accent focus:text-accent-foreground not-data-[variant=destructive]:focus:**:text-accent-foreground data-inset:pl-7 data-[variant=destructive]:text-destructive data-[variant=destructive]:focus:bg-destructive/10 data-[variant=destructive]:focus:text-destructive dark:data-[variant=destructive]:focus:bg-destructive/20 [&_svg:not([class*='size-'])]:size-4 not-data-[variant=destructive]:[&_svg:not([class^='text-'],[class*='_text-'],[class*=':text-'])]:text-muted-foreground data-[variant=destructive]:*:[svg]:text-destructive group/dropdown-menu-item relative flex cursor-default items-center outline-hidden select-none data-[inset]:pl-8 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0",
		className
	)}
	{...restProps}
/>
