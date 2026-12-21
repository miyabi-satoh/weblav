<script lang="ts">
	import { Dialog as DialogPrimitive } from "bits-ui";
	import XIcon from '@lucide/svelte/icons/x';
	import { Button } from "#lib/components/ui/button/index.js";
	import { cn, type WithoutChildrenOrChild } from "#lib/utils.js";
	import * as Dialog from "./index.js";
	import WithTooltip from "#lib/components/with-tooltip.svelte";
	import * as m from "#lib/paraglide/messages.js";
	import DialogPortal from "./dialog-portal.svelte";
	import type { Snippet } from "svelte";
	import type { ComponentProps } from "svelte";

	let {
		ref = $bindable(null),
		class: className,
		portalProps,
		children,
		showCloseButton = true,
		...restProps
	}: WithoutChildrenOrChild<DialogPrimitive.ContentProps> & {
		portalProps?: WithoutChildrenOrChild<ComponentProps<typeof DialogPortal>>;
		children: Snippet;
		showCloseButton?: boolean;
	} = $props();
</script>

<DialogPortal {...portalProps}>
	<Dialog.Overlay />
	<!-- shadcn からの改変: 画面より高いダイアログ (入力欄が 44px で項目の多いフォーム) の上下が切れて
	     届かなくならないよう、高さを画面に収める。スクロールさせるのは Dialog.Body だけにして、
	     見出しと足を見せたままにする (→ docs/ui.md「UI 全般」)。そのため grid でなく縦の flex にし、
	     縮められる (min-h-0) Body が余りを吸う。overflow-y-auto は、Body を使わない中身のための残り。
	     段 (見出し・本体・ボタン) の間は gap-4 から gap-6 にする。余白の決めごとの「組と組」に揃えるため (→ 同上)。 -->
	<DialogPrimitive.Content
		bind:ref
		data-slot="dialog-content"
		class={cn(
			"flex flex-col max-h-[calc(100dvh-2rem)] max-w-[calc(100%-2rem)] overflow-y-auto gap-6 rounded-xl bg-popover p-4 text-sm text-popover-foreground ring-1 ring-foreground/10 duration-100 sm:max-w-sm data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95 fixed top-1/2 left-1/2 z-50 w-full -translate-x-1/2 -translate-y-1/2 outline-none",
			className
		)}
		{...restProps}
	>
		{@render children?.()}
		{#if showCloseButton}
			<!-- shadcn からの改変: 閉じるボタンの名前を表示言語に合わせ (shadcn は英語の固定)、アイコンだけのボタンなのでツールチップを付ける (→ docs/ui.md「ツールチップ」)。 -->
			<WithTooltip label={m.action_close()} shortcut="Esc">
				{#snippet child({ props: tooltipProps })}
					<DialogPrimitive.Close data-slot="dialog-close" {...tooltipProps}>
						{#snippet child({ props })}
							<Button variant="ghost" class="absolute top-2 right-2" size="icon-sm" {...props}>
								<XIcon  />
								<span class="sr-only">{m.action_close()}</span>
							</Button>
						{/snippet}
					</DialogPrimitive.Close>
				{/snippet}
			</WithTooltip>
		{/if}
	</DialogPrimitive.Content>
</DialogPortal>
